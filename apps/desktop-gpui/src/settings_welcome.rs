//! The native Welcome/import surface's model: the `agentSessions` scan and import payloads,
//! the per-project candidate type, and the call-token range. No web assets are touched.

use serde_json::{Value, json};

/// Call tokens, above every other range.
pub const TOKEN_BASE: u64 = 1 << 33;
pub const TOKEN_LIMIT: u64 = 1 << 34;

pub fn next_token() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Whether `token` is ours.
pub fn owns(token: u64) -> bool {
    token >= TOKEN_BASE && token < TOKEN_LIMIT
}

/// One project's import candidate from the server scan (`AgentSessionProjectCandidate`).
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub path: String,
    pub title: String,
    pub project_id: Option<String>,
    pub thread_count: u64,
    pub already_imported: bool,
}

/// `AgentSessionScanInput` is an empty struct; the payload is just `{}`.
pub fn scan_payload() -> Value {
    json!({})
}

/// Decode `AgentSessionScanResult`; `scannedAt` and `truncated` are ignored.
pub fn decode_scan(value: &Value) -> Result<Vec<Candidate>, String> {
    let array = value
        .get("candidates")
        .and_then(|candidates| candidates.as_array())
        .ok_or_else(|| "The scan result is missing its candidate list.".to_owned())?;
    let mut candidates = Vec::new();
    for entry in array {
        let path = entry
            .get("path")
            .and_then(|path| path.as_str())
            .filter(|path| !path.trim().is_empty())
            .ok_or_else(|| "One candidate is missing a path.".to_owned())?;
        let title = entry
            .get("title")
            .and_then(|title| title.as_str())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(path);
        let thread_count = entry
            .get("threadCount")
            .and_then(|count| count.as_u64())
            .ok_or_else(|| "One candidate is missing a thread count.".to_owned())?;
        candidates.push(Candidate {
            path: path.trim().to_owned(),
            title: title.trim().to_owned(),
            project_id: entry
                .get("projectId")
                .and_then(|id| id.as_str())
                .map(|id| id.trim().to_owned())
                .filter(|id| !id.is_empty()),
            thread_count,
            already_imported: entry
                .get("alreadyImported")
                .and_then(|imported| imported.as_bool())
                .unwrap_or(false),
        });
    }
    Ok(candidates)
}

/// `project.create` for a candidate with no matching project, as the web sends it:
/// never create the folder, never pick a model.
pub fn create_project_payload(
    project_id: &str,
    command_id: &str,
    title: &str,
    workspace_root: &str,
) -> Value {
    json!({
        "type": "project.create",
        "commandId": command_id,
        "projectId": project_id,
        "title": title,
        "workspaceRoot": workspace_root,
        "createWorkspaceRootIfMissing": false,
        "defaultModelSelection": null,
    })
}

/// `agentSessions.import` for one candidate's project.
pub fn import_payload(project_id: &str, expected_workspace_root: &str) -> Value {
    json!({
        "projectId": project_id,
        "expectedWorkspaceRoot": expected_workspace_root,
    })
}

/// Decode `AgentSessionImportResult`'s counts.
pub fn decode_import(value: &Value) -> Result<(u64, u64), String> {
    let imported = value
        .get("importedCount")
        .and_then(|count| count.as_u64())
        .ok_or_else(|| "The import result is missing its imported count.".to_owned())?;
    let skipped = value
        .get("skippedCount")
        .and_then(|count| count.as_u64())
        .unwrap_or(0);
    Ok((imported, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_payload_is_empty_object() {
        assert_eq!(scan_payload(), json!({}));
    }

    #[test]
    fn decode_scan_reads_candidates() {
        let candidates = decode_scan(&json!({
            "candidates": [
                {
                    "path": "/work/repo",
                    "title": "Repo",
                    "projectId": "p-1",
                    "threadCount": 4,
                    "alreadyImported": false
                },
                {
                    "path": "/work/other",
                    "title": "",
                    "threadCount": 2,
                    "alreadyImported": true
                }
            ],
            "scannedAt": "2026-01-01T00:00:00Z"
        }))
        .expect("decode");
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].project_id.as_deref(), Some("p-1"));
        assert!(!candidates[0].already_imported);
        assert_eq!(candidates[1].title, "/work/other");
        assert!(candidates[1].already_imported);
    }

    #[test]
    fn decode_scan_rejects_missing_candidates() {
        assert!(decode_scan(&json!({})).is_err());
        assert!(decode_scan(&json!({"candidates": [{"path": ""}]})).is_err());
    }

    #[test]
    fn decode_import_reads_counts() {
        assert_eq!(
            decode_import(&json!({"importedCount": 3, "skippedCount": 1})).expect("decode"),
            (3, 1)
        );
        assert_eq!(
            decode_import(&json!({"importedCount": 2})).expect("decode"),
            (2, 0)
        );
        assert!(decode_import(&json!({})).is_err());
    }

    #[test]
    fn create_project_payload_never_creates_the_folder() {
        let payload = create_project_payload("p-1", "cmd-1", "Repo", "/work/repo");
        assert_eq!(payload["type"], "project.create");
        assert_eq!(payload["commandId"], "cmd-1");
        assert_eq!(payload["projectId"], "p-1");
        assert_eq!(payload["title"], "Repo");
        assert_eq!(payload["workspaceRoot"], "/work/repo");
        assert_eq!(payload["createWorkspaceRootIfMissing"], false);
        assert!(payload["defaultModelSelection"].is_null());
    }

    #[test]
    fn import_payload_carries_the_expected_root() {
        let payload = import_payload("p-1", "/work/repo");
        assert_eq!(payload["projectId"], "p-1");
        assert_eq!(payload["expectedWorkspaceRoot"], "/work/repo");
    }

    #[test]
    fn tokens_are_inside_the_range() {
        assert!(owns(TOKEN_BASE));
        assert!(!owns(TOKEN_LIMIT));
        assert!(next_token() >= TOKEN_BASE);
    }
}
