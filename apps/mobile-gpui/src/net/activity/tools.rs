use super::{
    Stage, Value,
    text::{pretty, title_case},
};
use crate::net::t3_tools::{REMOVE_SERVER, SEARCH_PULLS, SUMMARIES, TOOLS, Tool};

#[derive(Clone, Copy)]
pub struct Call {
    pub tool: &'static Tool,
    pub pull: Option<i64>,
    pub merge: bool,
}

impl PartialEq for Call {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.tool, other.tool) && self.pull == other.pull
    }
}

impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Call({}, {:?})", self.tool.name, self.pull)
    }
}

impl Call {
    pub fn sentence(&self, stage: Stage) -> String {
        let tool = self.tool;
        let detail = match self.pull {
            Some(number) => format!("{} #{number}", if self.merge { "MR" } else { "PR" }),
            None => tool.detail.into(),
        };
        let text = match stage {
            Stage::Running => format!("{} {detail}", tool.running),
            Stage::Done | Stage::Idle => format!("{} {detail}", tool.done),
            Stage::Failed => format!("Failed to {} {detail}", tool.action.to_lowercase()),
            Stage::Declined => format!("Declined to {} {detail}", tool.action.to_lowercase()),
            Stage::Stopped => format!("Stopped {} {detail}", tool.running.to_lowercase()),
        };
        text.trim_end().to_owned()
    }

    /// The group sentence for `count` calls that share this summary.
    pub fn summary(&self, count: usize, done: bool) -> Option<String> {
        let (_, copy) = SUMMARIES
            .iter()
            .find(|(name, _)| *name == self.tool.summary)?;
        let [one, many, tried, tried_many] = copy;
        let text = match (done, count) {
            (true, 1) => one,
            (true, _) => many,
            (false, 1) => tried,
            (false, _) => tried_many,
        };
        Some(text.replace("{n}", &count.to_string()))
    }
}

fn named(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|tool| tool.name == name)
}

pub fn call(item: &Value) -> Option<Call> {
    static SPACE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(?:t3[-_]code[-_]direct|t3-code|t3_code|t3code)(?:[.:/]|\s*·\s*)(.+)$|^(?:mcp[-_]{1,2})?t3[-_ ]?code(?:__|[-_.:/ ])(.+)$").unwrap()
    });
    let full = item["toolName"].as_str()?.trim();
    let bare = SPACE
        .captures(full)
        .and_then(|found| found.get(1).or(found.get(2)))
        .map_or(full, |found| found.as_str())
        .to_ascii_lowercase();
    let input = &item["input"];
    let field = |key: &str| {
        input[key]
            .as_str()
            .or_else(|| input["args"][key].as_str())
            .filter(|text| !text.trim().is_empty())
    };
    let tool = match bare.as_str() {
        "pull_request_list" if field("query").is_some() => Some(&SEARCH_PULLS),
        "t3_mcp_server_update" if input.get("server").is_some_and(Value::is_null) => {
            Some(&REMOVE_SERVER)
        }
        "preview_act" | "t3_queue" | "t3_pending_request" => field("action").and_then(|action| {
            let prefix = bare.strip_suffix("_act").unwrap_or(&bare);
            named(&format!("{prefix}_{action}"))
        }),
        "t3_thread_transfer" => named(match field("action") {
            Some("merge_back") => "t3_thread_merge_back",
            Some("status") => "t3_thread_transfers",
            _ => "t3_thread_fork",
        }),
        _ => None,
    }
    .or_else(|| named(&bare))
    .or_else(|| {
        full.starts_with("t3-code-")
            .then(|| {
                TOOLS
                    .iter()
                    .filter(|tool| {
                        bare.strip_suffix(tool.name)
                            .is_some_and(|rest| rest.ends_with('_'))
                    })
                    .max_by_key(|tool| tool.name.len())
            })
            .flatten()
    })?;
    let url = field("url").unwrap_or_default();
    let numbered = matches!(
        tool.summary,
        "link-pr" | "unlink-pr" | "watch-pr" | "unwatch-pr"
    );
    let pull = input["number"].as_i64().or_else(|| {
        let (_, rest) = url
            .split_once("/pull/")
            .or_else(|| url.split_once("/merge_requests/"))?;
        rest.split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()
    });
    Some(Call {
        tool,
        pull: pull.filter(|_| numbered),
        merge: url.contains("/merge_requests/"),
    })
}

pub fn failed(output: &Value, depth: usize) -> bool {
    if depth > 4 {
        return false;
    }
    match output {
        Value::String(text) => {
            text.trim_start().starts_with(['{', '['])
                && serde_json::from_str::<Value>(text)
                    .is_ok_and(|output| failed(&output, depth + 1))
        }
        Value::Array(rows) => rows.iter().any(|row| failed(row, depth + 1)),
        Value::Object(map) => {
            map.get("isError").or(map.get("is_error")) == Some(&Value::Bool(true))
                || map
                    .get("_tag")
                    .and_then(Value::as_str)
                    .is_some_and(|tag| tag.ends_with("Error") || tag.ends_with("Failure"))
                || map.get("error").is_some_and(|error| !error.is_null())
                || ["structuredContent", "content", "text"]
                    .iter()
                    .filter_map(|key| map.get(*key))
                    .any(|value| failed(value, depth + 1))
        }
        _ => false,
    }
}

pub fn javascript(item: &Value) -> bool {
    matches!(
        item["toolName"].as_str(),
        Some("js" | "cua_repl.js" | "node_repl.js")
    )
}

/// Whether the argument is the program that the tool runs.
pub fn scripted(item: &Value, key: &str) -> bool {
    key == "code"
        && (javascript(item)
            || item["toolName"] == "execute" && item["nativeItemRef"]["driver"] == "opencode")
}

/// Empty when the provider gave no useful name of its own.
pub fn title(item: &Value) -> String {
    let name = item["toolName"].as_str().unwrap_or_default();
    let title = item["title"].as_str().unwrap_or_default().trim();
    if javascript(item) {
        let own = item["input"]["title"].as_str().unwrap_or_default().trim();
        if !own.is_empty() {
            return own.into();
        }
        if !title.is_empty() && title != "js" && title != name {
            return title.into();
        }
        let code = item["input"]["code"].as_str().unwrap_or_default();
        let computer = name == "cua_repl.js"
            || code.contains("@oai/sky")
            || code
                .split("sky")
                .skip(1)
                .any(|rest| rest.trim_start().starts_with('.'));
        return if computer {
            "Computer use"
        } else {
            "Run JavaScript"
        }
        .into();
    }
    if name == "Skill"
        && let Some(skill) = item["input"]["skill"].as_str()
    {
        return format!("Skill: {skill}");
    }
    title.into()
}

pub fn subagent(title: &str) -> String {
    let title = match title.get(..9) {
        Some(prefix) if prefix.eq_ignore_ascii_case("subagent:") => {
            title.get(9..).unwrap_or_default().trim()
        }
        _ => title,
    };
    if title.is_empty() {
        return "Subagent".into();
    }
    let Some(name) = title
        .strip_prefix("/root/")
        .and_then(|path| path.trim_end_matches('/').rsplit('/').next())
    else {
        return title.into();
    };
    name.split(|c: char| c == '_' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(title_case)
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn classify(item: &Value) -> &'static str {
    let name = item["toolName"].as_str().unwrap_or_default();
    let title = item["title"].as_str().unwrap_or_default();
    let known = [name, title].iter().find_map(|name| {
        if name.contains("__") || name.contains(['.', '/']) {
            return None;
        }
        let token: String = name
            .chars()
            .filter(|c| !c.is_whitespace() && !matches!(c, '_' | '-'))
            .flat_map(char::to_lowercase)
            .collect();
        Some(match token.as_str() {
            "find" | "grep" | "glob" | "rg" | "ls" => "code-search",
            "terminal" | "bash" | "shell" => "command",
            "read" | "readfile" => "read",
            _ => return None,
        })
    });
    known.unwrap_or("other")
}

pub fn search(item: &Value) -> Option<String> {
    let data = [&item["rawInput"], &item["input"], &item["item"]["input"]]
        .into_iter()
        .find(|value| value.as_object().is_some_and(|map| !map.is_empty()))
        .unwrap_or(item);
    let first = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| data[*key].as_str())
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let query = first(&["pattern", "query", "searchTerm", "regex", "grep", "needle"]);
    let glob = first(&[
        "glob",
        "globPattern",
        "glob_pattern",
        "include",
        "filePattern",
        "file_pattern",
    ]);
    let target = first(&[
        "path",
        "target_directory",
        "targetDirectory",
        "directory",
        "cwd",
        "root",
    ])
    .and_then(|path| {
        path.rsplit(['/', '\\'])
            .find(|part| !part.is_empty() && *part != ".")
    });
    Some(match (query, glob, target) {
        (Some(query), _, Some(target)) => format!("Searched {query} in {target}"),
        (None, Some(glob), Some(target)) => format!("Searched files {glob} in {target}"),
        (None, Some(glob), None) => format!("Searched files {glob}"),
        (Some(query), _, None) => format!("Searched {query}"),
        (None, None, Some(target)) => format!("Searched in {target}"),
        _ => return None,
    })
}

fn blocks(value: &Value, depth: usize) -> Option<String> {
    if depth > 4 {
        return None;
    }
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(rows) => rows
            .iter()
            .map(|row| blocks(row, depth + 1))
            .collect::<Option<Vec<_>>>()
            .map(|rows| rows.join("\n")),
        Value::Object(map) => match map.get("type").and_then(Value::as_str) {
            Some("text") => map.get("text")?.as_str().map(str::to_owned),
            Some("content") => blocks(map.get("content")?, depth + 1),
            Some("image") => Some("[image]".into()),
            Some("resource_link") => map.get("uri")?.as_str().map(str::to_owned),
            Some("resource") => {
                let resource = map.get("resource")?;
                resource["text"]
                    .as_str()
                    .or_else(|| resource["uri"].as_str())
                    .map(str::to_owned)
            }
            _ => {
                let content = blocks(map.get("content")?, depth + 1)?;
                let structured = map.get("structuredContent");
                let known = map.keys().all(|key| {
                    matches!(
                        key.as_str(),
                        "content" | "structuredContent" | "isError" | "is_error" | "_meta"
                    )
                });
                if !known {
                    return None;
                }
                match structured {
                    Some(value) if content.trim().is_empty() => Some(pretty(value)),
                    _ => Some(content),
                }
            }
        },
        _ => None,
    }
}

pub fn output(value: &Value) -> String {
    if value.is_null()
        || value.as_object().is_some_and(serde_json::Map::is_empty)
        || value.as_array().is_some_and(Vec::is_empty)
    {
        return String::new();
    }
    let Some(text) = blocks(value, 0) else {
        return pretty(value);
    };
    if text.trim_start().starts_with(['{', '['])
        && let Ok(value) = serde_json::from_str::<Value>(&text)
    {
        return pretty(&value);
    }
    text
}

pub fn images(value: &Value) -> usize {
    let blocks = match value {
        Value::Array(blocks) => blocks.as_slice(),
        value => match &value["content"] {
            Value::Array(blocks) => blocks.as_slice(),
            _ => std::slice::from_ref(value),
        },
    };
    let image = |block: &&Value| {
        let source = &block["source"];
        let mime = if source.is_object() {
            &source["media_type"]
        } else {
            &block["mimeType"]
        };
        block["type"] == "image"
            && (!source.is_object() || source["type"] == "base64")
            && mime.as_str().is_some_and(|mime| {
                ["image/png", "image/jpeg", "image/gif", "image/webp"]
                    .iter()
                    .any(|known| mime.eq_ignore_ascii_case(known))
            })
    };
    blocks.iter().filter(image).take(8).count()
}

pub fn file_results(item: &Value) -> String {
    let rows = item["results"].as_array().map_or(&[][..], Vec::as_slice);
    if let [only] = rows
        && item["status"] == "failed"
        && only["line"].is_null()
        && let Some(preview) = only["preview"].as_str()
    {
        return preview.into();
    }
    let mut files: Vec<(&str, Vec<String>)> = Vec::new();
    for row in rows {
        let Some(name) = row["fileName"].as_str() else {
            continue;
        };
        let at = files.iter().position(|(file, _)| *file == name);
        let at = at.unwrap_or_else(|| {
            files.push((name, vec![]));
            files.len() - 1
        });
        let preview = row["preview"].as_str().unwrap_or_default().trim_end();
        let line = match (row["line"].as_i64(), row["column"].as_i64()) {
            (Some(line), Some(column)) => format!("{line}:{column}: {preview}"),
            (Some(line), None) => format!("{line}: {preview}"),
            _ => preview.to_owned(),
        };
        if !line.is_empty()
            && let Some((_, lines)) = files.get_mut(at)
        {
            lines.push(line.trim_end().to_owned());
        }
    }
    let gap = if files.iter().all(|(_, lines)| lines.is_empty()) {
        "\n"
    } else {
        "\n\n"
    };
    files
        .into_iter()
        .map(|(name, lines)| {
            std::iter::once(name.to_owned())
                .chain(lines)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect::<Vec<_>>()
        .join(gap)
}

pub fn web_results(item: &Value) -> String {
    item["results"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let text = |key: &str| {
                row[key]
                    .as_str()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
            };
            [
                text("title").or_else(|| text("url")),
                text("title").and_then(|_| text("url")),
                text("snippet"),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n")
        })
        .filter(|row| !row.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}
