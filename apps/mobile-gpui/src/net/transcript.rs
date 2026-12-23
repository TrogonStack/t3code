use super::{ThreadState, Value, activity::Activity, uploads};
use crate::thread::{Entry, Kind};
use std::sync::Arc;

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
}

impl File {
    pub fn read(file: &Value) -> Option<Self> {
        Some(Self {
            id: file["id"].as_str()?.into(),
            name: file["name"].as_str()?.into(),
            mime: file["mimeType"].as_str()?.into(),
            size: file["sizeBytes"].as_u64()?,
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
    Automation,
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
        if message["scheduledTaskId"].is_string() {
            return Some(Self::Automation);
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
}

#[derive(Default)]
pub struct Media {
    pub reset: bool,
    pub runs: Vec<Run>,
    pub changes: Vec<(String, Extras)>,
}

impl Media {
    pub fn read(frame: &Value) -> Option<Self> {
        let read = |item: &Value| {
            let sent = sent_text(item).is_some();
            let activity = (!sent).then(|| Activity::read(item)).flatten();
            if activity.is_none()
                && !sent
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
