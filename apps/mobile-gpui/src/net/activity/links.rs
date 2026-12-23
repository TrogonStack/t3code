//! The thread or the picture that a piece of work points at.

use super::{super::Value, Kind};

const PICTURES: [&str; 14] = [
    ".avif", ".bmp", ".gif", ".ico", ".heic", ".heif", ".jfif", ".jpeg", ".jpg", ".png", ".svg",
    ".tif", ".tiff", ".webp",
];

#[derive(Clone, PartialEq, Debug)]
pub struct Link {
    /// None for the environment that the item came from.
    pub environment: Option<String>,
    pub thread: String,
    /// What the server called the thread when the item was made.
    pub title: String,
    /// The row itself opens the thread, instead of a button at its end.
    pub whole: bool,
}

/// The path of an image that the server can load, without the space around it.
pub fn picture(path: &str) -> Option<&str> {
    let path = path.trim();
    let scheme = path.split_once("://").is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && !scheme.eq_ignore_ascii_case("file")
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    let lower = path.to_ascii_lowercase();
    (path.len() <= 4096
        && !path.contains(['\r', '\n'])
        && !scheme
        && PICTURES.iter().any(|end| lower.ends_with(end)))
    .then_some(path)
}

pub(super) fn shown(item: &Value) -> Option<&str> {
    item["viewedImagePath"].as_str().and_then(picture)
}

pub(super) fn viewed(item: &Value, action: &str, files: &[String]) -> Option<String> {
    shown(item)
        .or_else(|| match files {
            [path] if action == "read" => picture(path),
            _ => None,
        })
        .map(str::to_owned)
}

fn returned(value: &Value, depth: usize) -> Option<Value> {
    if depth > 4 {
        return None;
    }
    match value {
        Value::String(text) if text.trim_start().starts_with(['{', '[']) => {
            returned(&serde_json::from_str(text).ok()?, depth + 1)
        }
        Value::Array(rows) => rows.iter().find_map(|row| returned(row, depth + 1)),
        Value::Object(map) => {
            if map.get("isError") == Some(&Value::Bool(true)) {
                return None;
            }
            if let Some(thread) = map.get("thread").filter(|it| it["threadId"].is_string()) {
                return Some(thread.clone());
            }
            ["structuredContent", "content", "text"]
                .iter()
                .filter_map(|key| map.get(*key))
                .find_map(|value| returned(value, depth + 1))
        }
        _ => None,
    }
}

fn read(item: &Value) -> Option<Link> {
    let input = &item["input"];
    let args = if input["args"].is_object() {
        &input["args"]
    } else {
        input
    };
    let field = |value: &Value, key: &str| {
        let text = value[key].as_str().unwrap_or_default().trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let answer = returned(&item["output"], 0).unwrap_or_default();
    let thread = field(args, "threadId").or_else(|| field(&answer, "threadId"))?;
    let same = field(&answer, "threadId").as_ref() == Some(&thread);
    let linked = answer["link"].as_str().filter(|_| same).and_then(|link| {
        let start = link.find("](").map_or(0, |at| at + 2);
        let url = link
            .get(start..)?
            .trim_matches(|c| matches!(c, '<' | '>' | ')'));
        let (environment, target) = crate::composer_context::thread_link(url)?;
        environment.filter(|_| target == thread)
    });
    let environment = field(args, "environmentId").or_else(|| linked.clone());
    let title = if same && (linked.is_none() || linked == environment) {
        field(&answer, "title").unwrap_or_default()
    } else {
        String::new()
    };
    Some(Link {
        environment,
        thread,
        title,
        whole: false,
    })
}

pub(super) fn thread(item: &Value, kind: Kind, tool: Option<&str>) -> Option<Link> {
    let whole = |thread: &Value| {
        Some(Link {
            environment: None,
            thread: thread.as_str()?.to_owned(),
            title: String::new(),
            whole: true,
        })
    };
    let source = &item["source"];
    match kind {
        Kind::Tool if tool == Some("t3_thread_read") => read(item),
        Kind::Update if item["type"] == "thread_created" => whole(&item["targetThreadId"]),
        Kind::Notification
            if matches!(source["kind"].as_str(), Some("subagent" | "delegated_task")) =>
        {
            whole(&source["childThreadId"])
        }
        _ => None,
    }
}
