//! The web's issue reads (`packages/contracts/src/issue.ts`): the payloads the Issues page sends
//! and the list and detail shapes it renders. Writes stay out of this client.

use serde::Deserialize;
use serde_json::{Value, json};

/// One page of the first read; the web pages further with the server's cursors.
pub const LIST_LIMIT: u32 = 100;

/// `IssueRef`: the project whose credentials serve the read, the tracker, its scope and the
/// issue's native key. The project need not own the issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub project_id: String,
    pub tracker: String,
    pub host: Option<String>,
    pub scope: String,
    pub key: String,
}

impl Reference {
    pub fn payload(&self) -> Value {
        let mut payload = json!({
            "projectId": self.project_id,
            "tracker": self.tracker,
            "scope": self.scope,
            "key": self.key,
        });
        if let Some(host) = self.host.as_ref().filter(|host| !host.is_empty()) {
            payload["host"] = json!(host);
        }
        payload
    }
}

/// `IssueListInput` for the page's first read of one state.
pub fn list_payload(state: &str, limit: u32) -> Value {
    json!({ "state": state, "limit": limit })
}

/// `IssueActor`, the fields a row shows.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Actor {
    pub login: String,
    #[serde(default)]
    pub name: Option<String>,
}

/// `IssueLabel`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StateCategory {
    Open,
    Closed,
}

/// `IssueState`: the tracker's own state name plus the category every tracker has.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub category: StateCategory,
    pub name: String,
    #[serde(default)]
    pub close_reason: Option<String>,
}

impl State {
    /// Closed with no reason reads as completed, as `issueStatePresentation` does.
    pub fn completed(&self) -> bool {
        self.category == StateCategory::Closed
            && self
                .close_reason
                .as_deref()
                .is_none_or(|reason| reason == "completed")
    }
}

/// `IssueListEntry`, the fields a row shows.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ListEntry {
    pub tracker: String,
    pub host: String,
    pub scope: String,
    pub key: String,
    pub display_key: String,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub author: Option<Actor>,
    pub state: State,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub closed_at: Option<String>,
    #[serde(default)]
    pub assignees: Vec<Actor>,
    #[serde(default)]
    pub labels: Vec<Label>,
    #[serde(default)]
    pub comment_count: u64,
    pub project_id: String,
    pub project_title: String,
}

impl ListEntry {
    pub fn reference(&self) -> Reference {
        Reference {
            project_id: self.project_id.clone(),
            tracker: self.tracker.clone(),
            host: Some(self.host.clone()).filter(|host| !host.is_empty()),
            scope: self.scope.clone(),
            key: self.key.clone(),
        }
    }
}

/// `IssueTrackerSummary`: one tracker account the workspace has projects on.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Tracker {
    pub tracker: String,
    pub host: String,
    #[serde(default)]
    pub project_count: u64,
    #[serde(default)]
    pub capabilities: Option<Value>,
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub detail: Option<String>,
}

/// `IssueListProjectError`: one project whose scope could not be read.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ListError {
    pub project_id: String,
    pub project_title: String,
    pub message: String,
}

/// `IssueScopeRef`: a scope the listing covers, even when no issue matched it. A tracker bound in
/// Settings names a scope that is no repository's, so this is how a linked team stays visible.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    pub project_id: String,
    pub tracker: String,
    #[serde(default)]
    pub host: Option<String>,
    pub scope: String,
}

/// `IssueListResult`: entries, the trackers read, the scopes covered and per-project errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    pub entries: Vec<ListEntry>,
    pub errors: Vec<ListError>,
    pub trackers: Vec<Tracker>,
    pub scopes: Vec<Scope>,
    pub next_cursors: Vec<(String, String)>,
}

impl List {
    /// Entries that do not decode are dropped, so one odd row cannot hide the rest.
    pub fn decode(value: &Value) -> Option<Self> {
        let items = |key: &str| value.get(key).and_then(Value::as_array);
        let mut entries: Vec<ListEntry> = items("entries")?
            .iter()
            .filter_map(|entry| ListEntry::deserialize(entry).ok())
            .collect();
        entries.sort_by_key(|entry| {
            std::cmp::Reverse(crate::shell::timestamp_ms(&entry.updated_at).unwrap_or(0))
        });
        let decode_all =
            |key: &str| -> Vec<Value> { items(key).into_iter().flatten().cloned().collect() };
        let errors = decode_all("errors")
            .iter()
            .filter_map(|item| ListError::deserialize(item).ok())
            .collect();
        let trackers = decode_all("trackers")
            .iter()
            .filter_map(|item| Tracker::deserialize(item).ok())
            .collect();
        let scopes = decode_all("scopes")
            .iter()
            .filter_map(|item| Scope::deserialize(item).ok())
            .collect();
        let next_cursors = value
            .get("nextCursors")
            .and_then(Value::as_object)
            .map(|cursors| {
                cursors
                    .iter()
                    .filter_map(|(key, cursor)| {
                        cursor
                            .as_str()
                            .map(|cursor| (key.clone(), cursor.to_owned()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            entries,
            errors,
            trackers,
            scopes,
            next_cursors,
        })
    }
}

/// One comment of an issue detail.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: String,
    #[serde(default)]
    pub author: Option<Actor>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub internal: bool,
}

/// `IssueDetail`, the read-only part of the detail panel.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    #[serde(flatten)]
    pub entry: ListEntry,
    #[serde(default)]
    pub writable: bool,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub comments: Vec<Comment>,
}

impl Detail {
    pub fn decode(value: &Value) -> Option<Self> {
        Self::deserialize(value).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_decodes_trackers_scopes_and_drops_bad_rows() {
        let list = List::decode(&json!({
            "viewers": {},
            "trackers": [{
                "tracker": "linear", "host": "linear.app", "projectCount": 1,
                "capabilities": null, "configured": true, "detail": null
            }],
            "entries": [
                {
                    "tracker": "linear", "host": "linear.app", "scope": "ENG", "key": "ENG-1",
                    "displayKey": "ENG-1", "title": "Ship the native list",
                    "url": "https://linear.app/trogon/issue/ENG-1",
                    "author": {"login": "yordis", "name": null, "avatarUrl": null},
                    "state": {"category": "open", "name": "In Progress"},
                    "createdAt": "2026-12-14T10:00:00.000Z",
                    "updatedAt": "2026-12-14T11:00:00.000Z", "closedAt": null,
                    "assignees": [], "labels": [], "commentCount": 2,
                    "projectId": "project-1", "projectTitle": "Native"
                },
                {"tracker": "linear", "title": "missing fields"}
            ],
            "errors": [{"projectId": "p2", "projectTitle": "Other", "message": "no token"}],
            "nextCursors": {"linear.app ENG": "cursor"},
            "scopes": [{"projectId": "project-1", "tracker": "linear", "scope": "ENG"}]
        }))
        .expect("decodes");
        assert_eq!(list.entries.len(), 1);
        assert_eq!(
            list.entries[0].reference(),
            Reference {
                project_id: "project-1".to_owned(),
                tracker: "linear".to_owned(),
                host: Some("linear.app".to_owned()),
                scope: "ENG".to_owned(),
                key: "ENG-1".to_owned(),
            }
        );
        assert_eq!(list.trackers[0].project_count, 1);
        assert_eq!(list.scopes[0].scope, "ENG");
        assert_eq!(list.errors[0].message, "no token");
        assert_eq!(
            list.next_cursors,
            vec![("linear.app ENG".to_owned(), "cursor".to_owned())]
        );
    }

    #[test]
    fn closed_states_distinguish_completed_from_stopped() {
        let state = |category, close_reason| State {
            category,
            name: "Done".to_owned(),
            close_reason,
        };
        assert!(state(StateCategory::Closed, None).completed());
        assert!(state(StateCategory::Closed, Some("completed".to_owned())).completed());
        assert!(!state(StateCategory::Closed, Some("not_planned".to_owned())).completed());
        assert!(!state(StateCategory::Open, None).completed());
    }

    #[test]
    fn detail_reads_the_owning_reference_and_conversation() {
        let detail = Detail::decode(&json!({
            "tracker": "github", "host": "github.com", "scope": "owner/repo", "key": "42",
            "displayKey": "#42", "title": "A bug", "url": "https://github.com/owner/repo/issues/42",
            "author": null, "state": {"category": "closed", "name": "Closed", "closeReason": "completed"},
            "createdAt": "2026-12-14T10:00:00.000Z", "updatedAt": "2026-12-14T11:00:00.000Z",
            "closedAt": "2026-12-14T11:00:00.000Z", "assignees": [], "labels": [],
            "commentCount": 1, "projectId": "project-1", "projectTitle": "Native",
            "writable": false, "capabilities": {"create": false}, "viewerPermissions": {},
            "states": [], "viewer": null, "body": "Details", "comments": [{
                "id": "c1", "author": {"login": "octocat"}, "body": "On it",
                "createdAt": "2026-12-14T11:30:00.000Z", "url": null
            }], "events": [], "linkedPullRequests": []
        }))
        .expect("decodes");
        assert_eq!(detail.entry.project_id, "project-1");
        assert_eq!(
            detail.entry.reference().payload(),
            json!({
                "projectId": "project-1", "tracker": "github", "host": "github.com",
                "scope": "owner/repo", "key": "42"
            })
        );
        assert!(detail.entry.state.completed());
        assert_eq!(detail.comments[0].author.as_ref().unwrap().login, "octocat");
    }
}
