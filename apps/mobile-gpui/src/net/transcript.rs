use super::{ThreadState, Value, uploads};
use crate::thread::{Entry, Kind};

// The shared reducer drops empty streaming rows. Give attachment-only messages
// visible content before reduction, without putting remote URLs into Markdown.
pub(super) fn apply(state: &mut ThreadState, mut frame: Value) -> bool {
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
        let entry = entry.or_else(|| {
            if item["type"] != "dynamic_tool" {
                return None;
            }
            Some(Entry {
                id: item["id"].as_str()?.into(),
                kind: Kind::Work,
                text: item["title"]
                    .as_str()
                    .or_else(|| item["toolName"].as_str())
                    .unwrap_or("Tool")
                    .into(),
            })
        })?;
        accepted = true;
        Some(entry)
    });
    changed || accepted
}

fn describe_files(item: &mut Value) {
    if !matches!(
        item["type"].as_str(),
        Some("user_message" | "assistant_message")
    ) {
        return;
    }
    let Some(files) = item["attachments"]
        .as_array()
        .filter(|files| !files.is_empty())
    else {
        return;
    };
    let mut text = item["text"].as_str().unwrap_or_default().to_owned();
    if text == uploads::ONLY_FILES {
        text.clear();
    }
    let refs = crate::composer_context::refs(&text);
    let inline: std::collections::HashSet<_> = item["context"]["records"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|record| {
            refs.iter()
                .any(|r| record["contextId"] == r.id && record["kind"] == r.kind)
        })
        .filter_map(|record| record["attachmentId"].as_str())
        .collect();
    for file in files {
        if file["id"].as_str().is_some_and(|id| inline.contains(id)) {
            continue;
        }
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
    fn read(file: &Value) -> Option<Self> {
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

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Outcome {
    Running,
    Success,
    Failure,
    Cancelled,
    Unknown,
}

#[derive(Debug)]
pub struct Work {
    pub symbol: &'static str,
    pub outcome: Outcome,
    pub detail: String,
    pub summary: String,
}

fn failure_hint(output: &str) -> bool {
    static HINT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)file not found|no files found|enoent|no such file|commandnotfoundexception|command not found|is not recognized as the name of a cmdlet|a parameter cannot be found that matches parameter name|cannot find path[^\n]*because it does not exist|the term '[^\n]*is not recognized|exit code[ :\t]+[1-9]\d*\b").unwrap()
    });
    HINT.is_match(output)
}

impl Work {
    fn read(item: &Value) -> Option<Self> {
        let kind = item["type"].as_str()?;
        let input = match kind {
            "command_execution" => "input",
            "file_change" => "fileName",
            "file_search" => "pattern",
            "web_search" => "patterns",
            "dynamic_tool" => "input",
            _ => return None,
        };
        let output = match kind {
            "file_change" => "diffStr",
            "file_search" | "web_search" => "results",
            _ => "output",
        };
        let mut detail = String::new();
        for field in [input, output] {
            let value = &item[field];
            if value.is_null() {
                continue;
            }
            if !detail.is_empty() {
                detail.push_str("\n\n");
            }
            if let Some(s) = value.as_str() {
                detail.push_str(&s[..s.floor_char_boundary(32768)]);
                if s.len() > 32768 {
                    detail.push_str("\n…");
                }
            } else {
                let mut buf = std::io::Cursor::new([0u8; 32768]);
                let clipped = serde_json::to_writer_pretty(&mut buf, value).is_err();
                detail.push_str(&String::from_utf8_lossy(
                    &buf.get_ref()[..buf.position() as usize],
                ));
                if clipped {
                    detail.push_str("\n…");
                }
            }
        }
        if item["outputOmitted"] == true {
            detail.push_str("\n…");
        }
        let exit = item["exitCode"].as_i64();
        let failed = exit.map_or_else(
            || {
                item["outputIndicatesFailure"] == true
                    || item["output"]["isError"] == true
                    || item["output"]["success"] == false
                    || item["output"]
                        .as_str()
                        .is_some_and(|s| failure_hint(&s[..s.floor_char_boundary(32768)]))
            },
            |code| code != 0,
        );
        let outcome = match item["status"].as_str() {
            Some("failed") => Outcome::Failure,
            Some("cancelled" | "interrupted") => Outcome::Cancelled,
            _ if failed => Outcome::Failure,
            Some("completed") => Outcome::Success,
            Some("running" | "waiting" | "pending") => Outcome::Running,
            _ => Outcome::Unknown,
        };
        let summary = match kind {
            "command_execution" => exit.map(|code| format!("Exit {code}")),
            "file_change" if item["additions"].is_number() || item["deletions"].is_number() => {
                Some(format!(
                    "+{} −{}",
                    item["additions"].as_u64().unwrap_or(0),
                    item["deletions"].as_u64().unwrap_or(0)
                ))
            }
            "file_search" | "web_search" => item["results"]
                .as_array()
                .map(|rows| rows.len().to_string()),
            _ => None,
        }
        .unwrap_or_default();
        Some(Self {
            symbol: match kind {
                "command_execution" => "terminal",
                "file_change" => "square.and.pencil",
                "file_search" => "magnifyingglass",
                "web_search" => "globe",
                _ => "wrench",
            },
            outcome,
            detail,
            summary,
        })
    }
}

#[derive(Default)]
pub struct Extras {
    pub work: Option<Work>,
    pub run: Option<String>,
    pub streaming: bool,
    pub message: Option<String>,
    pub final_answer: bool,
    pub asynchronous: bool,
    pub steer: bool,
    pub files: Vec<File>,
    pub context: String,
    pub only_files: bool,
    pub created_ms: Option<i64>,
    pub updated_ms: Option<i64>,
}

pub struct Media {
    pub reset: bool,
    pub changes: Vec<(String, Extras)>,
}

impl Media {
    pub fn read(frame: &Value) -> Option<Self> {
        let read = |item: &Value| {
            let work = Work::read(item);
            if work.is_none()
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
            let mut context = String::new();
            for record in item["context"]["records"]
                .as_array()
                .into_iter()
                .flatten()
                .take(200)
            {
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
            let only_files = !files.is_empty()
                && item["text"]
                    .as_str()
                    .is_some_and(|s| s.is_empty() || s == uploads::ONLY_FILES);
            Some((
                item["id"].as_str()?.to_owned(),
                Extras {
                    work,
                    run: item["runId"].as_str().map(str::to_owned),
                    streaming: item["type"] == "assistant_message" && item["streaming"] == true,
                    message: item["messageId"].as_str().map(str::to_owned),
                    final_answer: item["phase"] == "final_answer",
                    asynchronous: item["delivery"] == "async",
                    steer: matches!(
                        item["inputIntent"].as_str(),
                        Some("steer" | "promoted_queued_to_steer")
                    ),
                    files,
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
                    reset: false,
                    changes: vec![read(item)?],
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
        assert_eq!(Work::read(&item).unwrap().outcome, Outcome::Failure);
        item["exitCode"] = 0.into();
        assert_eq!(Work::read(&item).unwrap().outcome, Outcome::Success);
        let event = json!({"kind":"event","sequence":2,"event":{"type":"turn-item.updated","payload":item}});
        assert!(apply(&mut state, event.clone()));
        assert!(!apply(&mut state, event));
        let tool = json!({"type":"dynamic_tool","id":"d","ordinal":2,"toolName":"test","status":"completed","output":{"isError":true}});
        assert_eq!(Work::read(&tool).unwrap().outcome, Outcome::Failure);
        assert!(apply(
            &mut state,
            json!({"kind":"event","sequence":3,"event":{"type":"turn-item.updated","payload":tool}})
        ));
        assert_eq!(&*state.entries()[1].text, "test");
    }
}
