//! The thread list read model: a plain reduction of `orchestration.subscribeShell` items.

use crate::search::{Opens, PullRequest, Subject, Use};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

mod inbox;
pub(crate) mod open;
pub(crate) mod open_thread;
mod state;
pub use inbox::{Delegations, Section, partition};
pub(crate) use state::at;
pub use state::search_pull_requests;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThreadRow {
    pub running: bool,
    pub id: String,
    pub title: String,
    pub project_id: String,
    pub project: String,
    pub writable: bool,
    pub status: String,
    pub updated_ms: Option<i64>,
    pub visit_ms: Option<i64>,
    pub last_visited_ms: Option<i64>,
    pub tracks_visits: bool,
    pub completed_ms: Option<i64>,
    pub working_since_ms: Option<i64>,
    pub working_until_ms: Option<i64>,
    pub snoozed_until_ms: Option<i64>,
    pub snoozable: bool,
    /// When a message was sent that no run has picked up yet.
    pub queued_ms: Option<i64>,
    pub settled_ms: Option<i64>,
    pub provider: String,
    /// The provider instance and model slug the next run uses.
    pub model: Option<(String, String)>,
    pub model_options: Vec<Value>,
    /// Nothing has run or been asked yet, so any provider can take the thread.
    pub fresh: bool,
    pub worktree: Option<String>,
    /// No run holds the thread's folder, so it can move or be put away.
    pub at_rest: bool,
    /// No move to another machine is under way or done.
    pub stays: bool,
    pub subagent: bool,
    pub side_chat: bool,
    pub runtime: String,
    pub provider_history: Vec<String>,
    pub branch: Option<String>,
    pub is_worktree: bool,
    /// The subagents of this thread that work in another place than it does.
    pub elsewhere: Vec<Elsewhere>,
    pub pull_request: Option<PullRequestBadge>,
    pub issues: usize,
    pub first_issue: Option<String>,
    pub error: Option<String>,
    pub pinned: bool,
    pub state: Option<&'static str>,
    pub(crate) placement: inbox::Placement,
    pub(crate) search: Arc<SearchData>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Place {
    Project(String),
    Branch(String),
    Worktree(String),
    Workspace(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Elsewhere {
    pub agent: String,
    pub places: Vec<Place>,
}

/// What thread search reads beyond the visible row.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct SearchData {
    scratch: bool,
    pull_requests: Vec<PullRequest>,
    /// The same links as the composer offers them.
    pub(crate) linked: Vec<crate::composer_pull_requests::PullRequest>,
    /// The thread's own checkout, when it does not run in the project's folder.
    pub(crate) folder: Option<String>,
    pub(crate) ran: bool,
    activity_ms: Option<i64>,
    opens: Option<Opens>,
    untouched_automated: bool,
}

impl ThreadRow {
    /// A thread that needs an answer or is about to run stays in view.
    pub(crate) fn can_snooze(&self, now: i64) -> bool {
        self.snoozable
            && self
                .queued_ms
                .is_none_or(|sent| (now - sent).abs() >= 120_000)
    }

    pub(crate) fn usage(&self) -> Use {
        Use {
            activity_ms: self.search.activity_ms,
            opens: self.search.opens,
            untouched_automated: self.search.untouched_automated,
            settled: self.placement.settled,
            pinned: self.pinned,
        }
    }

    pub(crate) fn subject<'a>(&'a self, environment: Option<&'a str>) -> Subject<'a> {
        Subject {
            id: &self.id,
            title: &self.title,
            branch: self.branch.as_deref(),
            // "No project" names no work, so it never matches.
            project: (!self.search.scratch).then_some(self.project.as_str()),
            environment,
            pull_requests: &self.search.pull_requests,
            usage: self.usage(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PullRequestState {
    #[default]
    Unknown,
    Draft,
    Open,
    Merged,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestBadge {
    pub label: String,
    pub state: PullRequestState,
    pub stack: bool,
}

impl PullRequestBadge {
    fn read(thread: &Value) -> Option<Self> {
        use PullRequestState::*;
        // An explicit empty array unlinks the legacy single PR.
        let Some(links) = thread["pullRequests"].as_array() else {
            let number = thread["linkedPullRequest"]["number"]
                .as_u64()
                .or_else(|| thread["branchPullRequest"]["number"].as_u64())?;
            return Some(Self {
                label: number.to_string(),
                state: Unknown,
                stack: false,
            });
        };
        let mut visible = links
            .iter()
            .filter(|link| link["source"] != "stack-dismissed");
        let first = visible.next()?;
        let status = |link: &Value| {
            let snapshot = &link["snapshot"];
            match snapshot["state"].as_str() {
                Some("open") if snapshot["isDraft"] == true => Draft,
                Some("open") => Open,
                Some("merged") => Merged,
                Some("closed") => Closed,
                _ => Unknown,
            }
        };
        let mut state = status(first);
        let mut count = 1;
        let mut same_stack = first["stack"]["id"].is_string();
        for link in visible {
            count += 1;
            same_stack &= link["stack"]["id"] == first["stack"]["id"]
                && link["host"] == first["host"]
                && link["repository"] == first["repository"];
            state = match (state, status(link)) {
                (Draft, Draft) => Draft,
                (Merged, Merged) => Merged,
                (Closed | Merged, Closed | Merged) => Closed,
                _ => Open,
            };
        }
        let stack = count > 1 && same_stack;
        let label = if count == 1 {
            first["number"].as_u64()?.to_string()
        } else if stack {
            count.to_string()
        } else {
            format!("+{count}")
        };
        Some(Self {
            label,
            state,
            stack,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub scratch: bool,
    pub default_worktree: Option<bool>,
    pub tracks_folders: bool,
    pub tracked_folders: usize,
    pub auto_selectable: bool,
    pub id: String,
    pub title: String,
    pub root: String,
    pub repository: Option<Repository>,
    pub default_model: Option<(String, String)>,
    pub favicon_path: Option<String>,
    pub project_icon: Option<Value>,
    pub scripts: Vec<crate::terminal_session::Script>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    pub key: String,
    pub name: Option<String>,
    pub relative: Option<String>,
    pub home: Option<crate::pull_request_link::Home>,
}

impl Repository {
    fn read(identity: &Value, workspace: &str) -> Option<Self> {
        let key = text(&identity["origin"], "canonicalKey")
            .or_else(|| text(identity, "canonicalKey"))?
            .trim();
        if key.is_empty() {
            return None;
        }
        let relative = text(identity, "rootPath")
            .filter(|path| !path.is_empty() && !workspace.is_empty())
            .and_then(|root| {
                let root = root.replace('\\', "/");
                let workspace = workspace.replace('\\', "/");
                let path = std::path::Path::new(&workspace).strip_prefix(root).ok()?;
                Some(path.to_str()?.to_owned())
            });
        Some(Self {
            key: key.into(),
            name: text(identity, "displayName").map(str::to_owned),
            relative,
            home: crate::pull_request_link::Home::read(identity),
        })
    }
}

impl Project {
    fn read(project: &Value) -> Option<Self> {
        let model = &project["defaultModelSelection"];
        let root = text(project, "workspaceRoot").unwrap_or_default();
        Some(Self {
            auto_selectable: listed(project) && project["isScratch"] != true,
            scratch: project["isScratch"] == true,
            default_worktree: text(project, "defaultThreadEnvMode").map(|mode| mode == "worktree"),
            tracks_folders: project["trackedFolders"]
                .as_array()
                .is_some_and(|v| !v.is_empty()),
            tracked_folders: project["trackedFolders"].as_array().map_or(0, Vec::len),
            id: text(project, "id")?.into(),
            title: text(project, "title")?.into(),
            root: root.into(),
            favicon_path: text(project, "faviconPath").map(str::to_owned),
            project_icon: project
                .get("projectIcon")
                .filter(|icon| icon.is_object())
                .cloned(),
            scripts: crate::terminal_session::Script::list(&project["scripts"]),
            repository: Repository::read(&project["repositoryIdentity"], root),
            default_model: text(model, "instanceId")
                .zip(text(model, "model"))
                .map(|(instance, slug)| (instance.into(), slug.into())),
        })
    }
}

fn present(thread: &Value, key: &str) -> bool {
    thread.get(key).is_some_and(|v| !v.is_null())
}

#[derive(Default)]
pub struct Shell {
    projects: HashMap<String, Project>,
    threads: HashMap<String, Value>,
    sequence: i64,
    environment_id: Option<Arc<str>>,
    hidden_tags: HashSet<String>,
    groups_enabled: bool,
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn listed(thread: &Value) -> bool {
    ["archivedAt", "deletedAt"]
        .iter()
        .all(|key| thread.get(key).is_none_or(Value::is_null))
}

pub fn hidden_tags(settings: &Value) -> impl Iterator<Item = &str> {
    settings["hiddenThreadTags"]
        .as_array()
        .filter(|_| settings["hideTaggedThreads"] == true)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
}

impl Shell {
    pub fn set_inbox_settings(&mut self, settings: &Value) -> bool {
        let groups_enabled = settings["threadGroupsEnabled"] == true;
        let hidden_tags = hidden_tags(settings).map(str::to_owned).collect();
        if self.groups_enabled == groups_enabled && self.hidden_tags == hidden_tags {
            return false;
        }
        self.groups_enabled = groups_enabled;
        self.hidden_tags = hidden_tags;
        !self.threads.is_empty()
    }

    fn hidden(&self, thread: &Value) -> bool {
        !self.hidden_tags.is_empty()
            && thread["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|tag| self.hidden_tags.contains(tag))
    }

    pub fn environment_id(&self) -> Option<&str> {
        self.environment_id.as_deref()
    }

    pub fn set_environment_id(&mut self, id: String) -> bool {
        if id.is_empty() || self.environment_id.as_deref() == Some(&id) {
            return false;
        }
        self.environment_id = Some(id.into());
        !self.threads.is_empty()
    }

    pub fn projects(&self) -> Vec<Project> {
        let mut projects: Vec<_> = self.projects.values().cloned().collect();
        projects.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.id.cmp(&b.id)));
        projects
    }

    pub fn draft_project_root(&self, id: &str) -> Option<&str> {
        self.projects
            .get(id)
            .filter(|p| p.auto_selectable && !p.root.trim().is_empty())
            .map(|p| p.root.as_str())
    }
    pub fn has_project(&self, id: &str) -> bool {
        self.projects.contains_key(id)
    }

    pub fn project_of(&self, thread: &str) -> Option<&str> {
        text(self.threads.get(thread)?, "projectId")
    }

    pub fn has_live_thread(&self, id: &str) -> bool {
        self.threads.get(id).is_some_and(listed)
    }

    pub fn archive_visible(&self, thread: &Value) -> bool {
        !self.hidden(thread)
            && !present(thread, "deletedAt")
            && text(thread, "id").is_some_and(|id| !self.has_live_thread(id))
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
            Some("cursor") => {
                self.advance(item);
                false
            }
            Some(
                kind @ ("project.updated" | "project.removed" | "thread.updated" | "thread.patched"
                | "thread.removed"),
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
                    "thread.patched" if item["location"] == "active" => {
                        let Some(row) = text(item, "threadId")
                            .and_then(|id| self.threads.get_mut(id))
                            .and_then(Value::as_object_mut)
                        else {
                            return false;
                        };
                        let Some(patch) = item["patch"].as_object() else {
                            return false;
                        };
                        for (key, value) in patch {
                            if key != "id" {
                                row.insert(key.clone(), value.clone());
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

    /// Sort by activity for callers such as the project picker. Chats partitions across servers.
    pub fn rows(&self) -> Vec<ThreadRow> {
        let requests = state::child_requests(&self.threads);
        let mut elsewhere = state::elsewhere(self);
        let mut rows: Vec<ThreadRow> = self
            .threads
            .values()
            .filter(|thread| state::visible(thread, self))
            .map(|thread| {
                let id = text(thread, "id").unwrap_or_default();
                ThreadRow {
                    elsewhere: elsewhere.remove(id).unwrap_or_default(),
                    ..state::row(self, thread, requests.get(id).copied())
                }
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
        0..=59 => "<1m".to_owned(),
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
    fn compact_shell_restores_row_metadata_and_hides_dismissed_pull_requests() {
        let mut shell = Shell::default();
        shell.apply(
            &serde_json::json!({"kind":"snapshot","snapshot":{"threads":[
                {"id":"a","title":"Review","modelSelection":{"instanceId":"codex"},
                 "settledAt":"2026-06-20T00:00:00Z","pullRequests":[
                    {"number":1,"source":"stack-dismissed"},
                    {"number":2,"snapshot":{"state":"merged"}},
                    {"number":3,"snapshot":{"state":"merged"}}
                 ]},
                {"id":"b","title":"Unlinked","pullRequests":[],"linkedPullRequest":{"number":4}}
            ]}}),
        );
        let rows = shell.rows();
        assert_eq!(rows[0].provider, "codex");
        assert_eq!(rows[0].updated_ms, timestamp_ms("2026-06-20T00:00:00Z"));
        assert_eq!(
            rows[0].pull_request,
            Some(PullRequestBadge {
                label: "+2".into(),
                state: PullRequestState::Merged,
                stack: false,
            })
        );
        assert_eq!(rows[1].pull_request, None);
    }

    #[test]
    fn shell_visits_and_run_updates_keep_unread_separate_from_row_time() {
        let mut shell = Shell::default();
        let done = "2026-06-20T12:00:00Z";
        let edited = "2026-06-21T12:00:00Z";
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{"threads":[
            {"id":"a","status":"completed","latestRunId":"r","latestRunCompletedAt":done,
             "updatedAt":edited,"lastVisitedAt":"2026-06-20T11:59:00Z","providerInstanceId":"current",
             "providerInstanceHistory":["first","second","current","third"]},
            {"id":"b","status":"interrupted","latestRunId":"r","latestRunCompletedAt":done,
             "lastVisitedAt":"2026-06-20T11:59:00Z"},
            {"id":"c","status":"completed","latestRunId":"r","latestRunCompletedAt":done,
             "lastVisitedAt":null}
        ]}}));
        let mut rows = shell.rows();
        assert_eq!(
            rows.iter().map(|r| r.state).collect::<Vec<_>>(),
            [Some("Done"), None, None]
        );
        assert_eq!(rows[0].updated_ms, timestamp_ms(done));
        assert_eq!(rows[0].visit_ms, timestamp_ms(edited));
        assert_eq!(rows[0].provider_history, ["second", "third", "current"]);
        rows[0].mark_visited(timestamp_ms(done).unwrap());
        assert_eq!(rows[0].state, None);
        let patch = |seq, patch| {
            serde_json::json!({"kind":"thread.patched","sequence":seq,
            "location":"active","threadId":"a","patch":patch})
        };
        assert!(shell.apply(&patch(1, serde_json::json!({"lastVisitedAt":done}))));
        assert_eq!(shell.rows()[0].state, None);
        assert!(shell.apply(&patch(
            2,
            serde_json::json!({"status":"running","latestRunCompletedAt":null})
        )));
        assert_eq!(
            shell.rows().iter().find(|r| r.id == "a").unwrap().state,
            Some("Working")
        );
        assert!(shell.apply(&patch(
            3,
            serde_json::json!({"pendingRuntimeRequest":{"kind":"user_input"}})
        )));
        assert!(!shell.apply(&patch(2, serde_json::json!({"pendingRuntimeRequest":null}))));
        assert_eq!(
            shell.rows().iter().find(|r| r.id == "a").unwrap().state,
            Some("Input")
        );
    }

    #[test]
    fn pins_sort_across_environments_after_snooze_settlement_and_lineage() {
        use Section::*;
        let at = "2026-06-20T12:00:00Z";
        let later = "2026-06-22T12:00:00Z";
        let mut one = Shell::default();
        one.set_environment_id("one".into());
        one.apply(&serde_json::json!({"kind":"snapshot","snapshot":{"threads":[
            {"id":"a","pinnedAt":at,"pinOrderKey":"m","createdAt":later},
            {"id":"b","pinnedAt":at,"pinOrderKey":"b","settledOverride":"settled","settledAt":at},
            {"id":"child","pinnedAt":at,"lineage":{"relationshipToParent":"subagent","parentThreadId":"a"},
             "activityRunStatus":"running","pendingRuntimeRequest":{"kind":"approval"}},
            {"id":"side","lineage":{"parentThreadId":"a","sideChat":true}},
            {"id":"step","lineage":{"workflowStep":true}},
            {"id":"old","createdAt":at,"updatedAt":"2026-07-12T12:00:00Z"},
            {"id":"new","createdAt":later},
            {"id":"departed","handoff":{"state":"departed","environmentId":"two","threadId":"a"}}
        ]}}));
        let mut two = Shell::default();
        two.apply(&serde_json::json!({"kind":"snapshot","snapshot":{"threads":[
            {"id":"a","pinnedAt":at,"pinOrderKey":"g","createdAt":at},
            {"id":"waiting","snoozedUntil":later,"snoozedAt":at,"pinnedAt":at,"lastVisitedAt":at},
            {"id":"task","delegatedFrom":{"environmentId":"one","threadId":"a"}}
        ]}}));
        assert!(two.set_environment_id("two".into()));
        let (a, b) = (one.rows(), two.rows());
        let linked = Delegations::new(a.iter().chain(&b), false);
        let rows = || {
            a.iter()
                .map(|r| (1, r))
                .chain(b.iter().map(|r| (2, r)))
                .filter_map(|(owner, row)| Some((owner, linked.listed(row)?)))
        };
        let visible = partition(rows(), timestamp_ms(at).unwrap(), false);
        assert_eq!(
            visible
                .iter()
                .map(|(s, o, r)| (*s, *o, r.id.as_str()))
                .collect::<Vec<_>>(),
            [
                (Pinned, 2, "a"),
                (Pinned, 1, "a"),
                (Active, 1, "new"),
                (Active, 1, "old"),
                (Snoozed, 2, "waiting"),
                (Settled, 1, "b")
            ]
        );
        assert_eq!(visible[1].2.state, Some("Approval"));
        let wake = timestamp_ms(later).unwrap();
        assert!(visible[4].2.shows_woke(wake));
        assert_eq!(partition(rows(), wake, false)[2].2.id, "waiting");
        assert!(
            partition(a.iter().map(|r| (1, r)), wake, false)
                .iter()
                .any(|(_, _, r)| r.id == "departed")
        );
    }

    #[test]
    fn working_grace_holds_placement_without_suppressing_input() {
        let mut shell = Shell::default();
        shell.set_inbox_settings(&serde_json::json!({"threadGroupsEnabled":true}));
        let at = "2026-06-20T12:00:00Z";
        let now = timestamp_ms(at).unwrap();
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{"threads":[
            {"id":"a","latestRunId":"r","status":"running","createdAt":at},
            {"id":"b","group":{"id":"group"},"createdAt":at},
            {"id":"c","group":{"id":"group"},"createdAt":"2026-06-20T12:00:05Z","status":"running"},
            {"id":"d","createdAt":"2026-06-20T12:00:03Z"}
        ]}}));
        let rows = shell.rows();
        let placed = partition(rows.iter().map(|r| (1, r)), now, true);
        assert_eq!(
            placed
                .iter()
                .map(|(_, _, r)| r.id.as_str())
                .collect::<Vec<_>>(),
            ["d", "b", "c", "a"]
        );
        let mut resumed = placed[1].2.clone();
        resumed.placement.requested_ms = Some(now + 10_000);
        resumed.observe(placed[1].2, now + 10_000);
        let regrouped = partition(
            [(1, &resumed), (1, placed[0].2), (1, placed[2].2)],
            now + 10_000,
            true,
        );
        assert_eq!(
            regrouped[0].2.id, "d",
            "a later run moved the group above a newer thread"
        );
        let running = placed[3].2;
        assert!(shell.apply(&serde_json::json!({"kind":"thread.patched","sequence":1,
            "location":"active","threadId":"a","patch":{"status":"completed","latestRunCompletedAt":at}})));
        let mut done = shell.rows().into_iter().find(|r| r.id == "a").unwrap();
        done.observe(running, now);
        assert_eq!(partition([(1, &done)], now, true)[0].0, Section::Working);
        assert_eq!(
            partition([(1, &done)], now + 2000, true)[0].0,
            Section::Active
        );
        assert!(shell.apply(&serde_json::json!({"kind":"thread.patched","sequence":2,
            "location":"active","threadId":"a","patch":{"pendingRuntimeRequest":{"kind":"user_input"}}})));
        let mut ask = shell.rows().into_iter().find(|r| r.id == "a").unwrap();
        ask.observe(&done, now + 100);
        assert_eq!(
            partition([(1, &ask)], now + 100, true)[0].0,
            Section::Active
        );
    }

    #[test]
    fn server_settings_filter_tags_and_gate_grouping_without_discarding_rows() {
        let mut shell = Shell::default();
        let at = "2026-06-20T12:00:00Z";
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{"threads":[
            {"id":"a","tags":["hidden"],"group":{"id":"g"}},
            {"id":"b","tags":["shown"],"group":{"id":"g"},"worktreePath":"work",
             "status":"failed","latestRunCompletedAt":at,"lastVisitedAt":at,"lastError":"Failed to start"},
            {"id":"c","delegatedFrom":{"environmentId":"other","threadId":"missing"}}
        ]}}));
        assert!(shell.rows().iter().all(|r| r.placement.group.is_none()));
        let settings = serde_json::json!({"threadGroupsEnabled":true,"hideTaggedThreads":true,
            "hiddenThreadTags":[" hidden ", ""]});
        assert!(shell.set_inbox_settings(&settings));
        assert!(!shell.set_inbox_settings(&settings));
        let rows = shell.rows();
        let linked = Delegations::new(rows.iter(), true);
        let listed = partition(
            rows.iter().filter_map(|r| Some((1, linked.listed(r)?))),
            timestamp_ms(at).unwrap(),
            false,
        );
        assert_eq!(listed.len(), 1);
        let row = listed[0].2;
        assert_eq!(row.id, "b");
        assert_eq!(row.placement.group.as_deref(), Some("g"));
        assert!(row.is_worktree);
        assert_eq!(row.state, None);
        assert_eq!(row.error.as_deref(), Some("Failed to start"));
        assert!(shell.set_inbox_settings(&serde_json::json!({})));
        assert_eq!(shell.rows().len(), 3);
    }

    #[test]
    fn delegated_work_and_approvals_follow_the_parent_even_under_a_machine_filter() {
        let mut parent = Shell::default();
        parent.set_environment_id("first".into());
        parent
            .apply(&serde_json::json!({"kind":"snapshot","snapshot":{"threads":[{"id":"same"}]}}));
        let mut remote = Shell::default();
        remote.set_environment_id("second".into());
        remote.apply(&serde_json::json!({"kind":"snapshot","snapshot":{"threads":[
            {"id":"same","status":"running","delegatedFrom":{"environmentId":"first","threadId":"same"}}
        ]}}));
        let a = parent.rows();
        let b = remote.rows();
        let linked = Delegations::new(a.iter().chain(&b), false);
        assert_eq!(linked.listed(&a[0]).unwrap().state, Some("Working"));
        assert!(linked.listed(&b[0]).is_none());
        assert!(Delegations::new(b.iter(), false).listed(&b[0]).is_some());
        assert!(Delegations::new(b.iter(), true).listed(&b[0]).is_none());
        remote.apply(
            &serde_json::json!({"kind":"thread.patched","location":"active","threadId":"same",
            "sequence":1,"patch":{"pendingRuntimeRequest":{"kind":"approval"}}}),
        );
        let b = remote.rows();
        let linked = Delegations::new(a.iter().chain(&b), false);
        assert_eq!(linked.listed(&a[0]).unwrap().state, Some("Approval"));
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
