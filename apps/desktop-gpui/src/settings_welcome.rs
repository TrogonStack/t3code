//! The native Welcome surface's model: the `agentSessions` scan and import payloads, the
//! per-project candidate type, the web's project selection defaults, and the call-token range.
//! No web assets are touched.

use serde_json::{Value, json};
use std::path::PathBuf;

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
    pub last_active_at: Option<String>,
    pub git: Option<Git>,
}

/// The scan's `git` facts. `git: null` means the folder is not a repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Git {
    pub remote_key: Option<String>,
    pub repository: Option<String>,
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
        let last_active_at = entry
            .get("lastActiveAt")
            .and_then(|at| at.as_str())
            .map(str::to_owned);
        let git = entry.get("git").and_then(|git| {
            (!git.is_null()).then(|| Git {
                remote_key: git
                    .get("remoteKey")
                    .and_then(|key| key.as_str())
                    .map(str::to_owned),
                repository: git
                    .get("repository")
                    .and_then(|repository| repository.as_str())
                    .map(str::to_owned),
            })
        });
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
            last_active_at,
            git,
        });
    }
    Ok(candidates)
}

/// `RECENT_PROJECT_WINDOW_MS` in the web's `projectImport.logic.ts`.
pub const RECENT_WINDOW_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// `DEFAULT_SELECTION_MIN_THREADS`.
pub const DEFAULT_SELECTION_MIN_THREADS: u64 = 3;

impl Candidate {
    /// Whether the scan matched an existing project (`projectId` present).
    pub fn is_new(&self) -> bool {
        self.project_id.is_none()
    }

    /// The web's default selection: a repository with enough threads, active inside the window.
    pub fn is_recent(&self, now_ms: i64) -> bool {
        if self.git.is_none() || self.thread_count < DEFAULT_SELECTION_MIN_THREADS {
            return false;
        }
        let Some(last_active_at) = self.last_active_at.as_deref().and_then(parse_time_ms) else {
            return false;
        };
        last_active_at >= now_ms - RECENT_WINDOW_MS && last_active_at <= now_ms
    }
}

/// The web's `WelcomeImportSelection`: kept per environment until setup finishes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportSelection {
    pub known_keys: Vec<String>,
    pub keys: Vec<String>,
    pub opted_out: bool,
}

/// `onboardingProjectKey`: the same JSON tuple the web stores, so a fixture can be shared.
pub fn selection_key(environment: &str, path: &str) -> String {
    serde_json::to_string(&(environment, path)).unwrap_or_default()
}

fn contains(keys: &[String], key: &str) -> bool {
    keys.iter().any(|candidate| candidate == key)
}

/// The web's default selection for the listed candidates.
pub fn selected_flags(
    environment: &str,
    candidates: &[Candidate],
    saved: Option<&ImportSelection>,
    now_ms: i64,
) -> Vec<bool> {
    let opted_out = saved.is_some_and(|selection| selection.opted_out);
    candidates
        .iter()
        .map(|candidate| {
            let key = selection_key(environment, &candidate.path);
            match saved {
                Some(selection) if contains(&selection.known_keys, &key) => {
                    !opted_out && contains(&selection.keys, &key)
                }
                _ => !opted_out && candidate.is_new() && candidate.is_recent(now_ms),
            }
        })
        .collect()
}

/// Checking the box picks recent new projects, else any new ones, else everything listed.
pub fn default_selection_keys(
    environment: &str,
    candidates: &[Candidate],
    now_ms: i64,
) -> Vec<String> {
    let recent: Vec<&Candidate> = candidates
        .iter()
        .filter(|candidate| candidate.is_new() && candidate.is_recent(now_ms))
        .collect();
    let fresh: Vec<&Candidate> = candidates
        .iter()
        .filter(|candidate| candidate.is_new())
        .collect();
    let picked = if !recent.is_empty() {
        recent
    } else if !fresh.is_empty() {
        fresh
    } else {
        candidates.iter().collect()
    };
    picked
        .into_iter()
        .map(|candidate| selection_key(environment, &candidate.path))
        .collect()
}

pub fn toggled_selection(
    environment: &str,
    candidates: &[Candidate],
    checked: bool,
    now_ms: i64,
) -> ImportSelection {
    ImportSelection {
        known_keys: candidates
            .iter()
            .map(|candidate| selection_key(environment, &candidate.path))
            .collect(),
        keys: if checked {
            default_selection_keys(environment, candidates, now_ms)
        } else {
            Vec::new()
        },
        opted_out: !checked,
    }
}

fn selections_path() -> Option<PathBuf> {
    crate::settings::DeviceSettings::path()?
        .parent()
        .map(|dir| dir.join("welcome-selections.json"))
}

fn selection_from_json(value: &Value, environment: &str) -> Option<ImportSelection> {
    let stored = value.get("selections")?.get(environment)?;
    let strings = |key: &str| {
        stored
            .get(key)
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    Some(ImportSelection {
        known_keys: strings("knownKeys"),
        keys: strings("keys"),
        opted_out: stored
            .get("optedOut")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Reads the saved selection for `environment`; tests start from the web defaults instead.
pub fn load_selection(environment: &str) -> Option<ImportSelection> {
    #[cfg(test)]
    {
        let _ = environment;
        return None;
    }
    #[cfg(not(test))]
    {
        let text = std::fs::read_to_string(selections_path()?).ok()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        selection_from_json(&value, environment)
    }
}

pub fn save_selection(environment: &str, selection: &ImportSelection) {
    if cfg!(test) {
        return;
    }
    let Some(path) = selections_path() else {
        return;
    };
    let mut root = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let selections = root.entry("selections").or_insert_with(|| json!({}));
    if !selections.is_object() {
        *selections = json!({});
    }
    selections[environment] = json!({
        "knownKeys": selection.known_keys,
        "keys": selection.keys,
        "optedOut": selection.opted_out,
    });
    let _ = std::fs::write(
        path,
        serde_json::to_string(&Value::Object(root)).unwrap_or_default(),
    );
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

pub fn format_time_ms(ms: i64) -> String {
    let seconds = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let within_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        within_day / 3_600,
        (within_day % 3_600) / 60,
        within_day % 60,
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    if month <= 2 {
        year += 1;
    }
    (year, month as u32, day as u32)
}

/// Parses the RFC 3339 timestamps the server sends (`new Date().toISOString()`), without a
/// date dependency. Accepts `Z` or a numeric offset.
pub fn parse_time_ms(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let number =
        |range: std::ops::Range<usize>| -> Option<i64> { text.get(range)?.parse::<i64>().ok() };
    let year = number(0..4)?;
    let month = number(5..7)?;
    let day = number(8..10)?;
    let hour = number(11..13)?;
    let minute = number(14..16)?;
    let second = number(17..19)?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    let mut rest = &text[19..];
    let mut millis = 0_i64;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits: String = fraction.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            return None;
        }
        let mut value = digits.chars().take(3).collect::<String>();
        while value.len() < 3 {
            value.push('0');
        }
        millis = value.parse().ok()?;
        rest = &fraction[digits.len()..];
    }
    let offset_minutes = if rest == "Z" || rest == "z" {
        0
    } else {
        let sign = match *rest.as_bytes().first()? {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        if rest.len() != 6 || rest.as_bytes()[3] != b':' {
            return None;
        }
        let hours: i64 = rest.get(1..3)?.parse().ok()?;
        let minutes: i64 = rest.get(4..6)?.parse().ok()?;
        sign * (hours * 60 + minutes)
    };
    let days = days_from_civil(year, month as u32, day as u32);
    Some(
        (days * 86_400 + hour * 3_600 + minute * 60 + second) * 1000 + millis
            - offset_minutes * 60 * 1000,
    )
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = month as i64;
    let shifted = (month + 9) % 12;
    let day_of_year = (153 * shifted + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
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

    fn candidate(path: &str, threads: u64, active: Option<&str>, git: bool) -> Candidate {
        Candidate {
            path: path.to_owned(),
            title: path.to_owned(),
            project_id: None,
            thread_count: threads,
            already_imported: false,
            last_active_at: active.map(str::to_owned),
            git: git.then(|| Git {
                remote_key: Some("github.com/example/repo".to_owned()),
                repository: Some("example/repo".to_owned()),
            }),
        }
    }

    const NOW: i64 = 1_767_225_600_000; // 2026-01-01T00:00:00Z

    #[test]
    fn parses_the_server_timestamps() {
        assert_eq!(parse_time_ms("2026-01-01T00:00:00.000Z"), Some(NOW));
        assert_eq!(format_time_ms(NOW), "2026-01-01T00:00:00.000Z");
        assert_eq!(format_time_ms(NOW + 123), "2026-01-01T00:00:00.123Z");
        assert_eq!(parse_time_ms("2026-01-01T00:00:00Z"), Some(NOW));
        assert_eq!(parse_time_ms("2026-01-01T01:00:00+01:00"), Some(NOW));
        assert_eq!(parse_time_ms("2025-12-31T19:00:00-05:00"), Some(NOW));
        assert_eq!(parse_time_ms("2026-01-01T00:00:00.123Z"), Some(NOW + 123));
        assert!(parse_time_ms("not a time").is_none());
        assert!(parse_time_ms("2026-13-01T00:00:00Z").is_none());
    }

    #[test]
    fn recent_matches_the_web_window_and_thread_floor() {
        let recent = candidate("/work/recent", 3, Some("2025-12-31T00:00:00.000Z"), true);
        assert!(recent.is_recent(NOW));
        assert!(!candidate("/work/few", 2, Some("2025-12-31T00:00:00.000Z"), true).is_recent(NOW));
        assert!(
            !candidate("/work/no-git", 9, Some("2025-12-31T00:00:00.000Z"), false).is_recent(NOW)
        );
        assert!(
            !candidate("/work/stale", 9, Some("2025-10-01T00:00:00.000Z"), true).is_recent(NOW)
        );
        assert!(
            !candidate("/work/future", 9, Some("2026-02-01T00:00:00.000Z"), true).is_recent(NOW)
        );
        assert!(!candidate("/work/unknown", 9, None, true).is_recent(NOW));
    }

    #[test]
    fn defaults_pick_recent_new_then_new_then_everything() {
        let recent = candidate("/work/recent", 3, Some("2025-12-31T00:00:00.000Z"), true);
        let old = candidate("/work/old", 9, Some("2025-01-01T00:00:00.000Z"), true);
        let mut imported = candidate("/work/imported", 9, Some("2025-12-31T00:00:00.000Z"), true);
        imported.project_id = Some("p-1".to_owned());
        let candidates = vec![recent.clone(), old.clone(), imported.clone()];
        assert_eq!(
            selected_flags("env", &candidates, None, NOW),
            vec![true, false, false]
        );
        assert_eq!(
            default_selection_keys("env", &candidates, NOW),
            vec![selection_key("env", "/work/recent")]
        );

        let no_recent = vec![old.clone(), imported.clone()];
        assert_eq!(
            default_selection_keys("env", &no_recent, NOW),
            vec![selection_key("env", "/work/old")]
        );
        let only_imported = vec![imported];
        assert_eq!(
            default_selection_keys("env", &only_imported, NOW),
            vec![selection_key("env", "/work/imported")]
        );
    }

    #[test]
    fn saved_selection_keeps_known_choices_and_opt_out() {
        let recent = candidate("/work/recent", 3, Some("2025-12-31T00:00:00.000Z"), true);
        let other = candidate("/work/other", 4, Some("2025-12-30T00:00:00.000Z"), true);
        let candidates = vec![recent, other.clone()];
        let saved = ImportSelection {
            known_keys: candidates
                .iter()
                .map(|candidate| selection_key("env", &candidate.path))
                .collect(),
            keys: vec![selection_key("env", "/work/other")],
            opted_out: false,
        };
        assert_eq!(
            selected_flags("env", &candidates, Some(&saved), NOW),
            vec![false, true]
        );
        let opted_out = ImportSelection {
            opted_out: true,
            ..saved
        };
        assert_eq!(
            selected_flags("env", &candidates, Some(&opted_out), NOW),
            vec![false, false]
        );
        let toggled = toggled_selection("env", &candidates, true, NOW);
        assert!(!toggled.opted_out);
        assert_eq!(toggled.known_keys.len(), 2);
        assert_eq!(
            toggled.keys,
            vec![
                selection_key("env", "/work/recent"),
                selection_key("env", "/work/other")
            ]
        );
    }
}
