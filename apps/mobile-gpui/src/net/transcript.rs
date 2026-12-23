use super::{ThreadState, Value, activity::Activity, subagents::Subagent, uploads};
use crate::{
    catalog::{Handoff, Selection},
    thread::{Entry, Kind},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

// The shared reducer drops empty streaming rows. Give attachment-only messages
// visible content before reduction, without putting remote URLs into Markdown.
pub(crate) fn apply(state: &mut ThreadState, mut frame: Value) -> bool {
    match frame["kind"].as_str() {
        Some("snapshot") => {
            if let Some(rows) = frame
                .pointer_mut("/projection/visibleTurnItems")
                .and_then(Value::as_array_mut)
            {
                for row in rows {
                    if let Some(item) = row.get_mut("item") {
                        describe_files(item);
                    }
                }
            }
        }
        Some("event") if frame["event"]["type"] == "turn-item.updated" => {
            if let Some(item) = frame.pointer_mut("/event/payload") {
                describe_files(item);
            }
        }
        _ => {}
    }
    let mut accepted = false;
    let changed = state.apply_with(&frame, |item, entry| {
        let work = |kind, text: &str| {
            Some(Entry {
                id: item["id"].as_str()?.into(),
                kind,
                text: if text.trim().is_empty() { "…" } else { text }.into(),
            })
        };
        let entry = match entry {
            Some(entry) if entry.kind != Kind::Work => Some(entry),
            _ => match (sent_text(item), Activity::read(item)) {
                (Some(text), _) => work(Kind::Assistant, text),
                (_, Some(activity)) => work(Kind::Work, &activity.label),
                _ => None,
            },
        }?;
        accepted = true;
        Some(entry)
    });
    changed || accepted
}

/// What the sender wrote, which is empty when they only sent files.
fn written(item: &Value) -> &str {
    let guest = item.pointer("/context/guest/text").and_then(Value::as_str);
    let text = guest.or_else(|| item["text"].as_str()).unwrap_or_default();
    if text.trim().is_empty() || text == uploads::ONLY_FILES {
        ""
    } else {
        text
    }
}

/// The files that the text mentions, and whether it says nothing else.
fn linked(item: &Value, text: &str) -> (Vec<String>, bool) {
    let refs = crate::composer_context::refs(text);
    let mut rest = text.to_owned();
    let mut files = Vec::new();
    for reference in refs.iter().rev() {
        let mut records = item["context"]["records"].as_array().into_iter().flatten();
        let file = records
            .find(|r| r["contextId"] == reference.id && r["kind"] == reference.kind)
            .and_then(|record| record["attachmentId"].as_str());
        if let Some(file) = file {
            files.push(file.to_owned());
            rest.replace_range(reference.range.clone(), "");
        }
    }
    (files, rest.trim().is_empty())
}

fn describe_files(item: &mut Value) {
    if !matches!(
        item["type"].as_str(),
        Some("user_message" | "assistant_message")
    ) {
        return;
    }
    let mut text = written(item).to_owned();
    if text.is_empty() {
        for file in item["attachments"].as_array().into_iter().flatten() {
            let Some(name) = file["name"].as_str() else {
                continue;
            };
            let name = name.replace(['\n', '\r'], " ");
            let fence = "`".repeat(1 + name.split(|c| c != '`').map(str::len).max().unwrap_or(0));
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&format!("{fence} {name} {fence}"));
        }
    }
    item["text"] = text.into();
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct File {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// False for a kind of attachment that is newer than this app.
    pub known: bool,
}

impl File {
    pub fn read(file: &Value) -> Option<Self> {
        Some(Self {
            id: file["id"].as_str()?.into(),
            name: file["name"].as_str()?.into(),
            mime: file["mimeType"].as_str()?.into(),
            size: file["sizeBytes"].as_u64()?,
            known: matches!(file["type"].as_str(), None | Some("image" | "file")),
        })
    }
    pub fn record(&self, environment: &str) -> Value {
        let image = self.size <= 10 * 1024 * 1024
            && matches!(
                self.mime.as_str(),
                "image/png" | "image/jpeg" | "image/gif" | "image/webp"
            );
        serde_json::json!({"kind":if image {"image"} else {"file"},"contextId":self.id,"attachmentId":self.id,
            "name":self.name,"mimeType":self.mime,"sizeBytes":self.size,"environmentId":environment})
    }
}

/// Something a message refers to with a chip.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Mention {
    pub id: String,
    /// The look of its chip, which says more than the kind of its record.
    pub look: String,
    pub label: String,
    pub size: Option<u64>,
    pub record: Arc<Value>,
    pub file: Option<String>,
    pub thread: Option<(String, String)>,
}

impl Mention {
    pub fn read(record: &Value) -> Option<Self> {
        let text = |key: &str| record[key].as_str().map(str::to_owned);
        let kind = record["kind"].as_str()?;
        let mime = record["mimeType"].as_str().unwrap_or_default();
        let name = record["name"].as_str().unwrap_or_default();
        let pull = &record["pullRequest"];
        let look = match (kind, pull["state"].as_str()) {
            ("file", _) if mime.starts_with("video/") => "video",
            ("file", _) if mime.starts_with("image/") => "image",
            ("review-comment", state)
                if record["sectionId"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("pull-request:")) =>
            {
                match state {
                    Some("open") if pull["isDraft"] == true => "pull-request-draft",
                    Some("open") => "pull-request-open",
                    Some("merged") => "pull-request-merged",
                    Some("closed") => "pull-request-closed",
                    _ => "pull-request",
                }
            }
            _ => kind,
        };
        let sized = matches!(kind, "image" | "file");
        Some(Self {
            id: text("contextId")?,
            look: look.into(),
            label: text("label").unwrap_or_else(|| name.to_owned()),
            size: record["sizeBytes"].as_u64().filter(|_| sized),
            record: Arc::new(record.clone()),
            file: text("attachmentId"),
            thread: text("environmentId").zip(text("threadId")),
        })
    }
}

/// Who wrote a user message, when it was not the user.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Sender {
    /// The scheduled task that wrote the message.
    Automation(String),
    Server,
    Agent {
        environment: Option<String>,
        thread: Option<String>,
        title: String,
    },
    Guest(String),
}

impl Sender {
    pub fn read(message: &Value) -> Option<Self> {
        if let Some(name) = message.pointer("/context/guest/name") {
            return name.as_str().map(|name| Self::Guest(name.into()));
        }
        if let Some(task) = message["scheduledTaskId"].as_str() {
            return Some(Self::Automation(task.into()));
        }
        if message["createdBy"] != "agent" {
            return None;
        }
        if message["creationSource"] == "server" {
            return Some(Self::Server);
        }
        let linked = &message["linkedSender"];
        let text = |value: &Value| value.as_str().map(str::to_owned);
        Some(Self::Agent {
            environment: text(&linked["environmentId"]),
            thread: text(&linked["threadId"]).or_else(|| text(&message["senderThreadId"])),
            title: text(&linked["title"]).unwrap_or_default(),
        })
    }
}

/// A turn of the thread, as far as folding needs it.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Run {
    pub id: String,
    pub ordinal: i64,
    pub status: String,
    pub started_ms: Option<i64>,
    pub completed_ms: Option<i64>,
    /// Never started, so the turn before it is still the latest one.
    pub waiting: bool,
    pub started: bool,
    pub fresh: bool,
    pub handed_off: bool,
    pub instance: String,
    pub selection: Selection,
    /// The message of the user that asked for it.
    pub message: String,
    pub requested_ms: Option<i64>,
    /// How its workspace was to be made ready, such as "worktree".
    pub workspace: Option<String>,
}

impl Run {
    pub fn unsettled(&self) -> bool {
        self.completed_ms.is_none()
            || matches!(
                self.status.as_str(),
                "preparing" | "starting" | "running" | "waiting"
            )
    }

    pub fn interrupted(&self) -> bool {
        matches!(self.status.as_str(), "interrupted" | "cancelled")
    }

    fn read(run: &Value) -> Option<Self> {
        let time = |key: &str| run[key].as_str().and_then(crate::shell_model::timestamp_ms);
        Some(Self {
            id: run["id"].as_str()?.into(),
            ordinal: run["ordinal"].as_i64().unwrap_or_default(),
            status: run["status"].as_str().unwrap_or_default().into(),
            started_ms: time("workStartedAt")
                .or_else(|| time("startedAt"))
                .or_else(|| time("requestedAt")),
            completed_ms: time("completedAt"),
            started: run["startedAt"].is_string(),
            fresh: run["freshContext"] == true,
            handed_off: run["contextHandoffId"].is_string(),
            instance: run["providerInstanceId"]
                .as_str()
                .unwrap_or_default()
                .into(),
            selection: Selection::read(&run["modelSelection"]).unwrap_or_default(),
            message: run["userMessageId"].as_str().unwrap_or_default().into(),
            requested_ms: time("requestedAt"),
            workspace: run["workspacePreparation"]["type"]
                .as_str()
                .map(str::to_owned),
            waiting: match run["status"].as_str() {
                Some("queued") => true,
                Some("cancelled") => run["startedAt"].is_null(),
                _ => false,
            },
        })
    }
}

/// The text of a message the agent sent with its own tool, shown as a reply.
fn sent_text(item: &Value) -> Option<&str> {
    item["output"]["sentMessage"].as_str().filter(|text| {
        item["type"] == "dynamic_tool"
            && !text.trim().is_empty()
            && matches!(item["status"].as_str(), Some("completed"))
    })
}

#[derive(Default, PartialEq, Debug)]
pub struct Extras {
    pub activity: Option<Arc<Activity>>,
    pub run: Option<String>,
    pub streaming: bool,
    pub message: Option<String>,
    pub final_answer: bool,
    pub asynchronous: bool,
    pub steer: bool,
    pub promoted: bool,
    pub queued: bool,
    pub pending: bool,
    pub commentary: bool,
    pub sent: bool,
    pub sender: Option<Sender>,
    pub files: Vec<File>,
    /// The files that the text mentions itself.
    pub linked: Vec<String>,
    pub mentions: Vec<Mention>,
    pub context: String,
    pub only_files: bool,
    pub created_ms: Option<i64>,
    pub updated_ms: Option<i64>,
    pub fresh: bool,
    pub switch: Option<Box<(Selection, Selection)>>,
    pub handoff: Option<Box<Handoff>>,
    /// The message that starts a thread which moved here, with the environment it left.
    pub moved: Option<Option<String>>,
    /// Why T3 Code sent this `/compact` on its own.
    pub idle: Option<Idle>,
    /// Says that the workspace of its run is not ready.
    pub unprepared: bool,
    /// The text is the script that a workflow of the provider runs.
    pub script: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Idle {
    BeforeCacheExpires,
    OnReturn,
}

impl Idle {
    fn read(item: &Value) -> Option<Self> {
        match item["idleCompaction"].as_str() {
            Some("onReturn") => Some(Self::OnReturn),
            Some(_) => Some(Self::BeforeCacheExpires),
            None => (item["createdBy"] == "agent" && item["creationSource"] == "server")
                .then_some(Self::BeforeCacheExpires),
        }
    }
}

fn moved(item: &Value) -> Option<Option<String>> {
    let digits = item["messageId"]
        .as_str()?
        .strip_prefix("thread:import:")?
        .strip_suffix(":continue")?;
    let hex = !digits.is_empty()
        && digits
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let sender = item.get("linkedSender").filter(|_| hex)?;
    Some(sender["environmentId"].as_str().map(str::to_owned))
}

fn unprepared(item: &Value) -> bool {
    match (item["type"].as_str(), item["status"].as_str()) {
        (Some("error"), Some("failed")) => {
            item["failure"]["code"] == "workspace_preparation_failed"
        }
        (Some("command_execution"), Some("interrupted")) => item["input"] == "Preparing workspace",
        _ => false,
    }
}

/// The runs whose workspace can be prepared again.
pub fn retryable(runs: &HashMap<String, Run>, rows: &HashMap<String, Extras>) -> HashSet<String> {
    let told = |run: &str, shown: bool| {
        rows.values().any(|extras| {
            extras.unprepared
                && extras.activity.is_some() == shown
                && extras.run.as_deref() == Some(run)
        })
    };
    runs.values()
        .filter(|run| match (run.workspace.as_deref(), &*run.status) {
            (Some(_), "failed") => told(&run.id, true),
            (Some("worktree"), "interrupted") => !run.started && told(&run.id, false),
            _ => false,
        })
        .map(|run| run.id.clone())
        .collect()
}

#[derive(Default)]
pub struct Media {
    pub reset: bool,
    pub runs: Vec<Run>,
    pub agents: Vec<Subagent>,
    /// The thread that started this one as an agent of its provider.
    pub parent: Option<String>,
    pub changes: Vec<(String, Extras)>,
}

fn parent(thread: &Value) -> Option<String> {
    let lineage = &thread["lineage"];
    (thread["creationSource"] == "provider" && lineage["relationshipToParent"] == "subagent")
        .then(|| lineage["parentThreadId"].as_str().map(str::to_owned))
        .flatten()
}

/// Servers mark the script of a workflow. Only threads recorded before that are told by how the
/// text begins: with its `meta` export, after any comments.
fn workflow_script(item: &Value, text: &str) -> bool {
    if item["type"] != "user_message" {
        return false;
    }
    item["workflowScript"].as_bool().unwrap_or_else(|| {
        let mut rest = text.trim_start();
        loop {
            let end = if rest.starts_with("//") {
                rest.find(['\n', '\r', '\u{2028}', '\u{2029}'])
            } else if let Some(comment) = rest.strip_prefix("/*") {
                comment.find("*/").map(|at| at + 4)
            } else {
                break;
            };
            let Some(end) = end else { return false };
            rest = rest[end..].trim_start();
        }
        let mut words = rest.split_whitespace();
        words.next() == Some("export")
            && words.next() == Some("const")
            && words.next().is_some_and(|word| {
                word.strip_prefix("meta").is_some_and(|after| {
                    !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                })
            })
    })
}

impl Media {
    pub fn read(frame: &Value) -> Option<Self> {
        let read = |item: &Value| {
            let sent = sent_text(item).is_some();
            let activity = (!sent).then(|| Activity::read(item)).flatten();
            if activity.is_none()
                && !sent
                && !unprepared(item)
                && !matches!(
                    item["type"].as_str(),
                    Some("user_message" | "assistant_message")
                )
            {
                return None;
            }
            let files = item["attachments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(File::read)
                .collect::<Vec<_>>();
            let text = written(item);
            let refs = crate::composer_context::refs(text);
            let mut context = String::new();
            let mut mentions = Vec::new();
            for record in item["context"]["records"]
                .as_array()
                .into_iter()
                .flatten()
                .take(200)
            {
                if refs.iter().any(|item| record["contextId"] == item.id) {
                    mentions.extend(Mention::read(record));
                    continue;
                }
                if matches!(record["kind"].as_str(), Some("image" | "file")) {
                    continue;
                }
                if context.len() > 64000 {
                    break;
                }
                if let Some(label) = record["label"].as_str() {
                    context.push_str(label);
                    context.push('\n');
                }
                if let Some(body) = record["text"].as_str().or_else(|| record["path"].as_str()) {
                    context.extend(body.chars().take(16000));
                    context.push_str("\n\n");
                }
            }
            let time = |key: &str| {
                item[key]
                    .as_str()
                    .and_then(crate::shell_model::timestamp_ms)
            };
            let (linked, only_links) = linked(item, text);
            let media = |f: &File| {
                ["image/", "video/", "audio/"]
                    .iter()
                    .any(|kind| f.mime.starts_with(kind))
            };
            let only_files =
                !files.is_empty() && (text.is_empty() || (only_links && !files.iter().any(media)));
            Some((
                item["id"].as_str()?.to_owned(),
                Extras {
                    activity: activity.map(Arc::new),
                    run: item["runId"].as_str().map(str::to_owned),
                    streaming: item["type"] == "assistant_message" && item["streaming"] == true,
                    message: item["messageId"].as_str().map(str::to_owned),
                    final_answer: item["phase"] == "final_answer",
                    asynchronous: item["delivery"] == "async",
                    steer: matches!(
                        item["inputIntent"].as_str(),
                        Some("steer" | "promoted_queued_to_steer")
                    ),
                    promoted: item["inputIntent"] == "promoted_queued_to_steer",
                    queued: item["inputIntent"] == "queued_turn",
                    pending: item["status"] == "pending",
                    commentary: item["phase"] == "commentary",
                    sent,
                    sender: Sender::read(item),
                    files,
                    linked,
                    mentions,
                    context,
                    only_files,
                    created_ms: time("startedAt").or_else(|| time("updatedAt")),
                    updated_ms: time("updatedAt"),
                    fresh: item["freshContext"] == true,
                    switch: Selection::read(&item["modelSwitch"]["from"])
                        .zip(Selection::read(&item["modelSwitch"]["to"]))
                        .map(Box::new),
                    handoff: (item["type"] == "handoff")
                        .then(|| Handoff::read(item))
                        .flatten()
                        .map(Box::new),
                    moved: moved(item),
                    idle: Idle::read(item),
                    unprepared: unprepared(item),
                    script: workflow_script(item, text),
                },
            ))
        };
        match frame["kind"].as_str()? {
            "snapshot" => Some(Self {
                reset: true,
                runs: frame
                    .pointer("/projection/runs")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Run::read)
                    .collect(),
                agents: frame
                    .pointer("/projection/subagents")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Subagent::read)
                    .collect(),
                parent: parent(&frame["projection"]["thread"]),
                changes: frame
                    .pointer("/projection/visibleTurnItems")?
                    .as_array()?
                    .iter()
                    .filter_map(|row| read(&row["item"]))
                    .collect(),
            }),
            "event" if frame["event"]["type"] == "turn-item.updated" => {
                let item = &frame["event"]["payload"];
                Some(Self {
                    changes: vec![read(item)?],
                    ..Default::default()
                })
            }
            "event" if frame["event"]["type"] == "subagent.updated" => Some(Self {
                agents: vec![Subagent::read(&frame["event"]["payload"])?],
                ..Default::default()
            }),
            "event"
                if matches!(
                    frame["event"]["type"].as_str(),
                    Some("run.created" | "run.updated")
                ) =>
            {
                Some(Self {
                    runs: vec![Run::read(&frame["event"]["payload"])?],
                    ..Default::default()
                })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_workflow_script_is_told_by_its_mark_or_else_by_its_first_statement() {
        for (text, script) in [
            ("// Audit\n/* a * b */\nexport const meta = {}", true),
            ("export  const\nmeta={}", true),
            ("export const metadata = {}", false),
            ("// only a comment", false),
            ("/* open", false),
            ("Run export const meta", false),
        ] {
            let mut item = json!({"type": "user_message", "text": text});
            assert_eq!(workflow_script(&item, text), script, "{text}");
            item["workflowScript"] = (!script).into();
            assert_eq!(workflow_script(&item, text), !script, "{text}");
        }
    }

    #[test]
    fn file_only_and_inline_attachments_survive_snapshot_and_replacement() {
        let mut state = ThreadState::default();
        let mut item = json!({"type":"user_message","id":"a","ordinal":1,"text":uploads::ONLY_FILES,
            "attachments":[{"id":"f","type":"image","name":"photo.png"}]});
        assert!(apply(
            &mut state,
            json!({"kind":"snapshot","snapshotSequence":1,"projection":{
            "visibleTurnItems":[{"visibility":"local","item":item}]}})
        ));
        assert_eq!(&*state.entries()[0].text, "` photo.png `");
        item["text"] = "see ![photo.png](t3-context://v1/image/ref)".into();
        item["context"] =
            json!({"records":[{"kind":"image","contextId":"ref","attachmentId":"f"}]});
        assert!(apply(
            &mut state,
            json!({"kind":"event","sequence":2,"event":{"type":"turn-item.updated","payload":item}})
        ));
        assert_eq!(state.entries().len(), 1);
        assert_eq!(state.entries()[0].text.matches("photo.png").count(), 1);
    }
}

#[cfg(test)]
mod outcomes {
    use super::*;
    use serde_json::json;
    #[test]
    fn status_only_updates_are_delivered_once_and_exit_codes_outrank_text() {
        let mut state = ThreadState::default();
        let mut item = json!({"type":"command_execution","id":"c","input":"build","ordinal":1,"status":"running"});
        assert!(apply(
            &mut state,
            json!({"kind":"snapshot","snapshotSequence":1,"projection":{"visibleTurnItems":[{"visibility":"local","item":item}]}})
        ));
        item["status"] = "completed".into();
        item["output"] = "file not found".into();
        assert!(Activity::read(&item).unwrap().failed);
        item["exitCode"] = 0.into();
        assert!(!Activity::read(&item).unwrap().failed);
        let event = json!({"kind":"event","sequence":2,"event":{"type":"turn-item.updated","payload":item}});
        assert!(apply(&mut state, event.clone()));
        assert!(!apply(&mut state, event));
        let tool = json!({"type":"dynamic_tool","id":"d","ordinal":2,"toolName":"test","status":"completed","output":{"isError":true}});
        assert!(Activity::read(&tool).unwrap().failed);
        assert!(apply(
            &mut state,
            json!({"kind":"event","sequence":3,"event":{"type":"turn-item.updated","payload":tool}})
        ));
        assert_eq!(&*state.entries()[1].text, "test");
    }
}
