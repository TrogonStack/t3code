//! The transcript read model built from `orchestration.subscribeThread`, mirroring
//! `packages/client-runtime/src/state/orchestrationV2Projection.ts` for what this client shows:
//! messages, summaries of tool work, and HTML render attachments. The success type is opaque,
//! so items are read straight from the JSON and anything unreadable is skipped.

use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStepStatus {
    Pending,
    Running,
    Completed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskStep {
    pub text: String,
    pub status: TaskStepStatus,
    pub duration_ms: Option<u64>,
}

/// The newest non-superseded `todo_list` artifact in a thread projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskPlan {
    pub steps: Vec<TaskStep>,
}

impl TaskPlan {
    pub fn done(&self) -> usize {
        self.steps
            .iter()
            .filter(|step| step.status == TaskStepStatus::Completed)
            .count()
    }

    pub fn current(&self) -> Option<&TaskStep> {
        self.steps
            .iter()
            .find(|step| step.status == TaskStepStatus::Running)
            .or_else(|| {
                self.steps
                    .iter()
                    .find(|step| step.status == TaskStepStatus::Pending)
            })
    }
}

/// The context-window row's data, mirroring the web's `ContextWindowSnapshot` fields the card uses.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextUsage {
    pub used_tokens: u64,
    pub max_tokens: Option<u64>,
    pub used_percentage: Option<f64>,
    pub auto_compact_threshold: Option<u64>,
    pub updated_at: String,
}

/// The details card's task and context data from `orchestration.subscribeThread`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThreadDetails {
    pub tasks: Option<TaskPlan>,
    pub context: Option<ContextUsage>,
}

fn upsert_detailed_item(items: &mut Vec<Value>, item: &Value) {
    let Some(id) = item.get("id").and_then(Value::as_str) else {
        return;
    };
    if let Some(previous) = items
        .iter_mut()
        .find(|value| value["id"].as_str() == Some(id))
    {
        *previous = item.clone();
    } else {
        items.push(item.clone());
    }
}

fn task_plan(plans: &[Value], run_ordinals: &HashMap<String, i64>) -> Option<TaskPlan> {
    let run_ordinal = |id: Option<&str>| {
        id.and_then(|id| run_ordinals.get(id))
            .copied()
            .unwrap_or(-1)
    };
    let mut latest: Option<(i64, TaskPlan)> = None;
    for plan in plans {
        if plan.get("kind").and_then(Value::as_str) != Some("todo_list")
            || plan.get("status").and_then(Value::as_str) == Some("superseded")
        {
            continue;
        }
        let steps: Vec<TaskStep> = plan
            .get("steps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|step| {
                let status = match step.get("status").and_then(Value::as_str)? {
                    "pending" => TaskStepStatus::Pending,
                    "running" => TaskStepStatus::Running,
                    "completed" => TaskStepStatus::Completed,
                    _ => return None,
                };
                Some(TaskStep {
                    text: step.get("text").and_then(Value::as_str)?.to_owned(),
                    status,
                    duration_ms: step.get("durationMs").and_then(Value::as_u64),
                })
            })
            .collect();
        if steps.is_empty() {
            continue;
        }
        let ordinal = run_ordinal(plan.get("runId").and_then(Value::as_str));
        if latest
            .as_ref()
            .is_none_or(|(current, _)| ordinal >= *current)
        {
            latest = Some((ordinal, TaskPlan { steps }));
        }
    }
    latest.map(|(_, plan)| plan)
}

fn context_usage(
    thread: &Value,
    provider_threads: &[Value],
    provider_usage: &HashMap<String, Value>,
    compactions: &[Value],
) -> Option<ContextUsage> {
    let active = thread.get("activeProviderThreadId").and_then(Value::as_str);
    let active_thread = provider_threads
        .iter()
        .find(|candidate| candidate.get("id").and_then(Value::as_str) == active);
    let live = if active_thread.is_some() {
        active.and_then(|id| provider_usage.get(id))
    } else {
        provider_usage.values().max_by(|left, right| {
            left.get("updatedAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .cmp(
                    right
                        .get("updatedAt")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                )
        })
    };
    let provider_usage = active_thread
        .and_then(|thread| thread.get("contextUsage"))
        .filter(|usage| usage.is_object());
    let provider_updated = active_thread
        .and_then(|thread| thread.get("updatedAt").and_then(Value::as_str))
        .unwrap_or_default();

    let mut compacted: Option<(Value, String)> = None;
    for item in compactions {
        if item.get("type").and_then(Value::as_str) != Some("compaction")
            || item.get("status").and_then(Value::as_str) != Some("completed")
            || item
                .get("afterTokenCount")
                .and_then(Value::as_u64)
                .is_none()
            || (active_thread.is_some()
                && item.get("providerThreadId").and_then(Value::as_str) != active)
        {
            continue;
        }
        let at = item
            .get("completedAt")
            .and_then(Value::as_str)
            .or_else(|| item.get("updatedAt").and_then(Value::as_str))
            .unwrap_or_default();
        if compacted
            .as_ref()
            .is_none_or(|(_, current)| at >= current.as_str())
        {
            compacted = Some((item.clone(), at.to_owned()));
        }
    }
    let usage_updated = live
        .and_then(|usage| usage.get("updatedAt").and_then(Value::as_str))
        .unwrap_or(provider_updated);
    if let Some((compaction, at)) = &compacted
        && (usage_updated.is_empty() || at.as_str() > usage_updated)
    {
        let used = compaction.get("afterTokenCount").and_then(Value::as_u64)?;
        let max = live
            .and_then(|usage| usage.get("maxTokens").and_then(Value::as_u64))
            .or_else(|| {
                provider_usage.and_then(|usage| usage.get("maxTokens").and_then(Value::as_u64))
            });
        return Some(ContextUsage {
            used_tokens: used,
            max_tokens: max,
            used_percentage: max
                .filter(|max| *max > 0)
                .map(|max| (used as f64 / max as f64 * 100.).min(100.)),
            auto_compact_threshold: None,
            updated_at: at.clone(),
        });
    }
    let usage = live.or(provider_usage)?;
    let used = usage.get("usedTokens").and_then(Value::as_u64)?;
    let max = usage.get("maxTokens").and_then(Value::as_u64);
    Some(ContextUsage {
        used_tokens: used,
        max_tokens: max,
        used_percentage: max
            .filter(|max| *max > 0)
            .map(|max| (used as f64 / max as f64 * 100.).min(100.)),
        auto_compact_threshold: usage.get("autoCompactThreshold").and_then(Value::as_u64),
        updated_at: usage
            .get("updatedAt")
            .and_then(Value::as_str)
            .unwrap_or(provider_updated)
            .to_owned(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    User,
    Assistant,
    /// A command, file change or search, shown as one muted line.
    Work,
    HtmlRender(crate::html_artifact::Reference),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub kind: Kind,
    pub text: Arc<str>,
}

struct Row {
    entry: Entry,
    ordinal: i64,
    /// Inherited rows (from a forked thread) keep their place; only local rows are reordered.
    local: bool,
}

#[derive(Default)]
pub struct ThreadState {
    rows: Vec<Row>,
    sequence: i64,
    seeded: bool,
    plans: Vec<Value>,
    run_ordinals: HashMap<String, i64>,
    provider_threads: Vec<Value>,
    provider_usage: HashMap<String, Value>,
    compactions: Vec<Value>,
    thread: Value,
    details: ThreadDetails,
    details_revision: u64,
}

impl ThreadState {
    pub fn details(&self) -> &ThreadDetails {
        &self.details
    }

    pub fn details_revision(&self) -> u64 {
        self.details_revision
    }

    fn refresh_details(&mut self) {
        let next = ThreadDetails {
            tasks: task_plan(&self.plans, &self.run_ordinals),
            context: context_usage(
                &self.thread,
                &self.provider_threads,
                &self.provider_usage,
                &self.compactions,
            ),
        };
        if next != self.details {
            self.details = next;
            self.details_revision = self.details_revision.wrapping_add(1);
        }
    }
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

/// The row an item shows as; `None` for the item types this client does not draw.
fn entry_of(item: &Value) -> Option<Entry> {
    let text = |key: &str| item.get(key).and_then(Value::as_str);
    let id = text("id")?.to_owned();
    let kind = item.get("type")?.as_str()?;
    if kind == "dynamic_tool" && text("status") == Some("completed") {
        let reference = crate::html_artifact::reference(text("toolName")?, &item["output"])?;
        return Some(Entry {
            id,
            text: reference.title.clone().into(),
            kind: Kind::HtmlRender(reference),
        });
    }
    let (kind, text) = match kind {
        "user_message" => (Kind::User, text("text")?.to_owned()),
        "assistant_message" => (Kind::Assistant, text("text")?.to_owned()),
        "command_execution" => (Kind::Work, format!("$ {}", first_line(text("input")?))),
        "file_change" => (Kind::Work, format!("Edited {}", text("fileName")?)),
        "file_search" => (Kind::Work, "Searched files".to_owned()),
        "web_search" => (Kind::Work, "Searched the web".to_owned()),
        _ => return None,
    };
    Some(Entry {
        id,
        kind,
        text: text.into(),
    })
}

fn row_of(
    item: &Value,
    local: bool,
    project: &mut impl FnMut(&Value, Option<Entry>) -> Option<Entry>,
) -> Option<Row> {
    Some(Row {
        ordinal: item.get("ordinal")?.as_i64()?,
        entry: project(item, entry_of(item))?,
        local,
    })
}

impl ThreadState {
    /// False until the first snapshot arrives.
    pub fn is_seeded(&self) -> bool {
        self.seeded
    }

    /// The transcript in order. Messages that have not received text yet are left out.
    pub fn entries(&self) -> Vec<Entry> {
        self.rows
            .iter()
            .map(|row| &row.entry)
            .filter(|entry| !entry.text.is_empty())
            .cloned()
            .collect()
    }

    /// Applies one stream item. Returns whether the transcript may have changed.
    pub fn apply(&mut self, item: &Value) -> bool {
        self.apply_with(item, |_, entry| entry)
    }

    // The mobile transcript also tracks status-only changes. Project only after
    // the sequence check so stale frames cannot overwrite that metadata.
    pub(crate) fn apply_with(
        &mut self,
        item: &Value,
        mut project: impl FnMut(&Value, Option<Entry>) -> Option<Entry>,
    ) -> bool {
        match item.get("kind").and_then(Value::as_str) {
            Some("snapshot") => {
                let Some(sequence) = item.get("snapshotSequence").and_then(Value::as_i64) else {
                    return false;
                };
                let rows = item.pointer("/projection/visibleTurnItems");
                self.rows = rows
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|row| {
                        let local = row.get("visibility").and_then(Value::as_str) == Some("local");
                        row_of(row.get("item")?, local, &mut project)
                    })
                    .collect();
                let projection = &item["projection"];
                self.thread = projection.get("thread").cloned().unwrap_or(Value::Null);
                self.plans = projection
                    .get("plans")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                self.run_ordinals = projection
                    .get("runs")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|run| {
                        Some((
                            run.get("id")?.as_str()?.to_owned(),
                            run.get("ordinal")?.as_i64()?,
                        ))
                    })
                    .collect();
                self.provider_threads = projection
                    .get("providerThreads")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                self.provider_usage = projection
                    .get("providerTurns")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|turn| {
                        Some((
                            turn.get("providerThreadId")?.as_str()?.to_owned(),
                            turn.get("tokenUsage")?.clone(),
                        ))
                    })
                    .collect();
                self.compactions = projection
                    .get("visibleTurnItems")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|row| row.get("item"))
                    .filter(|item| item.get("type").and_then(Value::as_str) == Some("compaction"))
                    .cloned()
                    .collect();
                self.sequence = sequence;
                self.seeded = true;
                self.refresh_details();
                true
            }
            Some("event") => {
                let Some(sequence) = item.get("sequence").and_then(Value::as_i64) else {
                    return false;
                };
                if !self.advance(sequence) {
                    return false;
                }
                let event = &item["event"];
                match event.get("type").and_then(Value::as_str) {
                    Some("run.created" | "run.updated") => {
                        let run = &event["payload"];
                        if let (Some(id), Some(ordinal)) =
                            (run["id"].as_str(), run["ordinal"].as_i64())
                        {
                            self.run_ordinals.insert(id.to_owned(), ordinal);
                            self.refresh_details();
                        }
                        return false;
                    }
                    Some("plan.updated") => {
                        if let Some(plan) = event.get("payload") {
                            upsert_detailed_item(&mut self.plans, plan);
                            self.refresh_details();
                        }
                        return false;
                    }
                    Some("provider-turn.updated") => {
                        if let Some(turn) = event.get("payload") {
                            if let (Some(provider_thread), Some(usage)) = (
                                turn.get("providerThreadId").and_then(Value::as_str),
                                turn.get("tokenUsage"),
                            ) {
                                let updated = usage
                                    .get("updatedAt")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default();
                                let newer = self.provider_usage.get(provider_thread).is_none_or(
                                    |current| {
                                        updated
                                            >= current
                                                .get("updatedAt")
                                                .and_then(Value::as_str)
                                                .unwrap_or_default()
                                    },
                                );
                                if newer {
                                    self.provider_usage
                                        .insert(provider_thread.to_owned(), usage.clone());
                                }
                            }
                            self.refresh_details();
                        }
                        return false;
                    }
                    Some("provider-thread.updated") => {
                        if let Some(thread) = event.get("payload") {
                            upsert_detailed_item(&mut self.provider_threads, thread);
                            let queued = thread["status"].as_str() == Some("not_loaded")
                                && thread["firstRunOrdinal"].is_null()
                                && thread["nativeThreadRef"].is_null()
                                && thread["providerSessionId"].is_null();
                            if !queued
                                && let Some(app_thread) = self.thread["id"].as_str()
                                && thread["appThreadId"].as_str() == Some(app_thread)
                            {
                                self.thread["activeProviderThreadId"] = thread["id"].clone();
                            }
                            self.refresh_details();
                        }
                        return false;
                    }
                    _ => {}
                }
                // Streaming text arrives as whole-item updates, not deltas.
                if event.get("type").and_then(Value::as_str) != Some("turn-item.updated") {
                    return false;
                }
                let payload = &event["payload"];
                if payload.get("type").and_then(Value::as_str) == Some("compaction") {
                    upsert_detailed_item(&mut self.compactions, payload);
                    self.refresh_details();
                }
                if let Some(row) = row_of(payload, true, &mut project) {
                    return self.upsert(row);
                }
                let Some(id) = payload
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|_| payload["type"].as_str() == Some("dynamic_tool"))
                else {
                    return false;
                };
                if let Some(index) = self.rows.iter().rposition(|row| {
                    row.local && row.entry.id == id && matches!(row.entry.kind, Kind::HtmlRender(_))
                }) {
                    self.rows.remove(index);
                    return true;
                }
                false
            }
            Some("unknown-event") => {
                if let Some(sequence) = item.get("sequence").and_then(Value::as_i64) {
                    self.advance(sequence);
                }
                false
            }
            _ => false,
        }
    }

    /// Updates land on the newest rows, so the search starts there. A moved item goes before the
    /// first later local row, like `upsertVisibleTurnItem`.
    fn upsert(&mut self, row: Row) -> bool {
        let found = self.rows.iter().rposition(|r| r.entry.id == row.entry.id);
        if let Some(index) = found {
            if self.rows[index].ordinal == row.ordinal {
                let changed = self.rows[index].entry != row.entry;
                self.rows[index].entry = row.entry;
                return changed;
            }
            self.rows.remove(index);
        }
        let at = self
            .rows
            .iter()
            .position(|r| r.local && (r.ordinal, &r.entry.id) > (row.ordinal, &row.entry.id))
            .unwrap_or(self.rows.len());
        self.rows.insert(at, row);
        true
    }

    /// Events at or below the last applied sequence are stale.
    fn advance(&mut self, sequence: i64) -> bool {
        if sequence <= self.sequence {
            return false;
        }
        self.sequence = sequence;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(id: &str, ordinal: i64, kind: &str, text: &str) -> Value {
        match kind {
            "command_execution" => {
                json!({"id": id, "ordinal": ordinal, "type": kind, "input": text})
            }
            _ => json!({"id": id, "ordinal": ordinal, "type": kind, "text": text}),
        }
    }

    fn snapshot(sequence: i64, items: Vec<(&str, Value)>) -> Value {
        let rows: Vec<Value> = items
            .into_iter()
            .map(|(visibility, item)| json!({"visibility": visibility, "item": item}))
            .collect();
        json!({
            "kind": "snapshot",
            "snapshotSequence": sequence,
            "projection": {"visibleTurnItems": rows},
        })
    }

    fn updated(sequence: i64, payload: Value) -> Value {
        json!({
            "kind": "event",
            "sequence": sequence,
            "event": {"type": "turn-item.updated", "payload": payload},
        })
    }

    fn texts(state: &ThreadState) -> Vec<String> {
        state.entries().iter().map(|e| e.text.to_string()).collect()
    }

    fn seeded() -> ThreadState {
        let mut state = ThreadState::default();
        assert!(!state.is_seeded());
        state.apply(&snapshot(
            10,
            vec![
                ("local", item("u1", 1, "user_message", "hi")),
                ("local", item("a1", 2, "assistant_message", "hello")),
                ("local", item("r1", 3, "reasoning", "thinking")),
            ],
        ));
        state
    }

    #[test]
    fn snapshot_seeds_messages_and_skips_items_it_does_not_draw() {
        let state = seeded();
        assert!(state.is_seeded());
        let kinds: Vec<_> = state.entries().into_iter().map(|e| e.kind).collect();
        assert_eq!(kinds, vec![Kind::User, Kind::Assistant]);
        assert_eq!(texts(&state), vec!["hi", "hello"]);
    }

    #[test]
    fn html_source_is_projected_from_inherited_snapshot_and_live_completion() {
        let page = |attachment: &str| {
            json!({
                "htmlRender": { "attachmentId": attachment, "title": " Report ", "height": 360 },
            })
        };
        let reference = |attachment: &str| crate::html_artifact::Reference {
            attachment: attachment.into(),
            title: "Report".to_owned(),
            height: 360,
            heights: Vec::new(),
        };
        let tool = |id: &str, ordinal: u64, name: &str, status: &str, output: Value| {
            json!({
                "id": id, "ordinal": ordinal, "type": "dynamic_tool", "toolName": name,
                "status": status, "output": output,
            })
        };
        let mut state = ThreadState::default();
        assert!(state.apply(&snapshot(
            10,
            vec![
                (
                    "inherited",
                    tool(
                        "source",
                        20,
                        "t3-code.html_render",
                        "completed",
                        page("fork-html")
                    )
                ),
                (
                    "local",
                    tool("live", 1, "html_render", "in_progress", page("live-html"))
                ),
            ]
        )));
        assert_eq!(
            state.entries()[0].kind,
            Kind::HtmlRender(reference("fork-html"))
        );
        let blocks = json!([{ "type": "text", "text": page("live-html").to_string() }]);
        assert!(state.apply(&updated(
            11,
            tool("live", 1, "mcp__t3-code__html_render", "completed", blocks)
        )));
        let entries = state.entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].id, "live");
        assert_eq!(entries[1].text.as_ref(), "Report");
        assert_eq!(entries[1].kind, Kind::HtmlRender(reference("live-html")));

        let failed = json!({ "structuredContent": page("live-html"), "isError": true });
        assert!(state.apply(&updated(
            12,
            tool("live", 1, "html_render", "completed", failed)
        )));
        assert_eq!(state.entries().len(), 1);
        assert!(!state.apply(&updated(
            13,
            tool(
                "other",
                2,
                "mcp__other__html_render",
                "completed",
                page("other-html")
            )
        )));
        assert!(!state.apply(&updated(
            14,
            tool(
                "other",
                2,
                "html_render",
                "completed",
                json!("a".repeat(16_385))
            )
        )));
    }

    #[test]
    fn streaming_updates_replace_the_item_text_in_place() {
        let mut state = seeded();
        assert!(state.apply(&updated(
            11,
            item("a1", 2, "assistant_message", "hello wor")
        )));
        assert!(state.apply(&updated(
            12,
            item("a1", 2, "assistant_message", "hello world")
        )));
        assert_eq!(texts(&state), vec!["hi", "hello world"]);
        // The same text again changes nothing.
        assert!(!state.apply(&updated(
            13,
            item("a1", 2, "assistant_message", "hello world")
        )));
    }

    #[test]
    fn new_items_land_by_ordinal_and_work_shows_as_a_line() {
        let mut state = seeded();
        assert!(state.apply(&updated(11, item("a2", 5, "assistant_message", "done"))));
        assert!(state.apply(&updated(
            12,
            item("c1", 4, "command_execution", "ls -la\nmore")
        )));
        assert_eq!(texts(&state), vec!["hi", "hello", "$ ls -la", "done"]);
        assert_eq!(state.entries()[2].kind, Kind::Work);
    }

    #[test]
    fn an_empty_streaming_message_stays_hidden_until_it_has_text() {
        let mut state = seeded();
        assert!(state.apply(&updated(11, item("a2", 5, "assistant_message", ""))));
        assert_eq!(texts(&state), vec!["hi", "hello"]);
        state.apply(&updated(12, item("a2", 5, "assistant_message", "x")));
        assert_eq!(texts(&state), vec!["hi", "hello", "x"]);
    }

    #[test]
    fn events_at_or_below_the_last_sequence_are_ignored() {
        let mut state = seeded();
        assert!(!state.apply(&updated(10, item("a1", 2, "assistant_message", "stale"))));
        assert!(!state.apply(&updated(3, item("a9", 9, "assistant_message", "old"))));
        assert_eq!(texts(&state), vec!["hi", "hello"]);
        assert!(state.apply(&updated(11, item("a1", 2, "assistant_message", "fresh"))));
        assert!(!state.apply(&updated(11, item("a1", 2, "assistant_message", "again"))));
        assert_eq!(texts(&state), vec!["hi", "fresh"]);
    }

    #[test]
    fn unknown_events_advance_the_cursor_and_other_events_change_nothing() {
        let mut state = seeded();
        assert!(!state.apply(&json!({"kind": "unknown-event", "sequence": 11, "eventType": "x"})));
        assert!(!state.apply(&updated(11, item("a1", 2, "assistant_message", "late"))));
        let message = json!({"kind": "event", "sequence": 12, "event": {"type": "run.updated"}});
        assert!(!state.apply(&message));
        assert!(!state.apply(&json!({"kind": "synchronized"})));
        assert_eq!(texts(&state), vec!["hi", "hello"]);
    }

    #[test]
    fn a_later_snapshot_replaces_everything() {
        let mut state = seeded();
        state.apply(&snapshot(
            4,
            vec![("local", item("u2", 1, "user_message", "again"))],
        ));
        assert_eq!(texts(&state), vec!["again"]);
        assert!(state.apply(&updated(5, item("a3", 2, "assistant_message", "ok"))));
        assert_eq!(texts(&state), vec!["again", "ok"]);
    }

    #[test]
    fn inherited_rows_keep_their_place_when_a_local_item_is_inserted() {
        let mut state = ThreadState::default();
        state.apply(&snapshot(
            1,
            vec![
                ("inherited", item("u1", 9, "user_message", "parent")),
                ("local", item("u2", 3, "user_message", "child")),
            ],
        ));
        state.apply(&updated(2, item("a1", 2, "assistant_message", "first")));
        assert_eq!(texts(&state), vec!["parent", "first", "child"]);
    }

    #[test]
    fn the_projection_supplies_the_latest_task_list_and_context_window() {
        let mut state = ThreadState::default();
        state.apply(&json!({
            "kind": "snapshot",
            "snapshotSequence": 1,
            "projection": {
                "thread": {"activeProviderThreadId": "provider-thread"},
                "runs": [{"id": "run-1", "ordinal": 2}],
                "plans": [{
                    "id": "plan-1",
                    "kind": "todo_list",
                    "status": "active",
                    "runId": "run-1",
                    "steps": [
                        {"id": "one", "text": "Read the code", "status": "completed", "durationMs": 1200},
                        {"id": "two", "text": "Render the card", "status": "running"}
                    ]
                }],
                "providerThreads": [{
                    "id": "provider-thread",
                    "contextUsage": {"usedTokens": 42000, "maxTokens": 128000},
                    "updatedAt": "2026-12-14T00:00:00Z"
                }],
                "providerTurns": [],
                "visibleTurnItems": []
            }
        }));
        assert_eq!(
            state.details().tasks,
            Some(TaskPlan {
                steps: vec![
                    TaskStep {
                        text: "Read the code".to_owned(),
                        status: TaskStepStatus::Completed,
                        duration_ms: Some(1200),
                    },
                    TaskStep {
                        text: "Render the card".to_owned(),
                        status: TaskStepStatus::Running,
                        duration_ms: None,
                    },
                ],
            })
        );
        let context = state.details().context.as_ref().expect("context");
        assert_eq!(context.used_tokens, 42_000);
        assert_eq!(context.max_tokens, Some(128_000));
        assert_eq!(context.used_percentage, Some(32.8125));

        state.apply(&json!({
            "kind": "event",
            "sequence": 2,
            "event": {
                "type": "plan.updated",
                "payload": {
                    "id": "plan-2",
                    "kind": "todo_list",
                    "status": "active",
                    "runId": "run-1",
                    "steps": [{"id": "three", "text": "Verify", "status": "pending"}]
                }
            }
        }));
        assert_eq!(
            state.details().tasks.as_ref().unwrap().steps[0].text,
            "Verify"
        );
    }
}
