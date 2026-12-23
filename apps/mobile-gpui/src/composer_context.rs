use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::LazyLock,
};

pub(crate) struct Reference<'a> {
    pub range: Range<usize>,
    pub label: &'a str,
    pub kind: &'a str,
    pub id: &'a str,
}

pub(crate) fn refs(text: &str) -> Vec<Reference<'_>> {
    if !text.contains("t3-context://v1/") {
        return Vec::new();
    }
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"!?\[([^\[\]\n]{0,512})\]\(t3-context://v1/([a-z][a-z0-9-]{0,39})/([a-zA-Z0-9_-]{1,128})\)").unwrap()
    });
    let mut fences = code(text).into_iter().peekable();
    LINK.captures_iter(text)
        .filter_map(|m| {
            let range = m.get(0)?.range();
            while fences.peek().is_some_and(|f| f.end <= range.start) {
                fences.next();
            }
            if fences.peek().is_some_and(|f| f.contains(&range.start)) {
                return None;
            }
            Some(Reference {
                range,
                label: m.get(1)?.as_str(),
                kind: m.get(2)?.as_str(),
                id: m.get(3)?.as_str(),
            })
        })
        .collect()
}

fn code(text: &str) -> Vec<Range<usize>> {
    use pulldown_cmark::{Event, Parser, Tag};
    if !text.contains("```") && !text.contains("~~~") {
        return vec![];
    }
    Parser::new(text)
        .into_offset_iter()
        .filter_map(|(e, r)| matches!(e, Event::Start(Tag::CodeBlock(_))).then_some(r))
        .collect()
}

pub fn label(src: &str, kind: &str) -> String {
    let mut len = 0;
    let value = src
        .replace(['[', ']', '\\'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let value: String = value
        .chars()
        .take_while(|ch| {
            len += ch.len_utf16();
            len <= 200
        })
        .collect();
    if value.is_empty() { kind.into() } else { value }
}

pub fn link(name: &str, kind: &str, id: &str) -> String {
    let prefix = if kind == "image" { "!" } else { "" };
    format!(
        "{prefix}[{}](t3-context://v1/{kind}/{id})",
        label(name, kind)
    )
}

pub fn retained(text: &str, records: &[Value]) -> Vec<Value> {
    if records.is_empty() {
        return vec![];
    }
    let used: HashSet<_> = refs(text).into_iter().map(|r| (r.kind, r.id)).collect();
    records
        .iter()
        .filter(|v| {
            used.contains(&(
                v["kind"].as_str().unwrap_or_default(),
                v["contextId"].as_str().unwrap_or_default(),
            ))
        })
        .cloned()
        .collect()
}

pub fn bind(plan: &mut Value, records: Vec<Value>) -> Result<(), String> {
    if records.is_empty() {
        return Ok(());
    }
    if records.len() > 200
        || serde_json::to_string(&records)
            .map_err(|_| NOT_PASTED)?
            .encode_utf16()
            .count()
            > 16_000_000
    {
        return Err(
            "This draft has too much context to send. Remove some context items and try again."
                .into(),
        );
    }
    let message = if plan["type"] == "message.dispatch" {
        plan
    } else {
        &mut plan["initialMessage"]
    };
    message["context"] = json!({"version":1,"records":records});
    Ok(())
}

pub const NOT_PASTED: &str = "Could not paste context";
pub const NO_ROOM: &str =
    "Remove some attachments or context items from the draft, then paste again.";

pub struct Import {
    pub text: String,
    pub records: Vec<Value>,
    pub files: Vec<Value>,
    /// A part of the copied context could not be resolved.
    pub lost: bool,
    /// Titles of the threads that this machine cannot reach.
    pub skipped: Vec<String>,
}

pub fn import(
    text: &str,
    fragment: Option<&str>,
    destination: Option<&str>,
    peers: &HashSet<String>,
    title: impl Fn(&str, &str) -> Option<String>,
) -> Result<Import, &'static str> {
    let parsed = fragment
        .and_then(|f| serde_json::from_str::<Value>(f).ok())
        .filter(|v| v["version"] == 1 && v["source"]["environmentId"].is_string());
    let records = parsed
        .as_ref()
        .and_then(|v| v["records"].as_array())
        .filter(|r| r.len() <= 200);
    let mut out = Import {
        text: String::new(),
        records: vec![],
        files: vec![],
        lost: false,
        skipped: vec![],
    };
    let mut remap = HashMap::new();
    let mut offset = 0;
    for r in refs(text) {
        let Some(v) = records.and_then(|rs| {
            rs.iter().find(|v| {
                v["version"] == 1
                    && v["kind"] == r.kind
                    && v["contextId"] == r.id
                    && v["label"]
                        .as_str()
                        .is_some_and(|s| s.encode_utf16().count() <= 200)
            })
        }) else {
            continue;
        };
        if r.kind == "thread"
            && (destination.is_none()
                || v["environmentId"]
                    .as_str()
                    .is_none_or(|env| Some(env) != destination && !peers.contains(env)))
        {
            let title = v["title"].as_str().unwrap_or(r.label).to_owned();
            if !out.skipped.contains(&title) {
                out.skipped.push(title);
            }
            continue;
        }
        let id = if let Some(id) = remap.get(&(r.kind, r.id)) {
            id
        } else {
            let id = crate::compose::new_id().map_err(|_| NOT_PASTED)?;
            let mut v = v.clone();
            v["contextId"] = json!(id);
            if matches!(r.kind, "image" | "file") {
                v["environmentId"] = parsed.as_ref().unwrap()["source"]["environmentId"].clone();
                out.files.push(v);
            } else {
                out.records.push(v);
            }
            remap.entry((r.kind, r.id)).or_insert(id)
        };
        out.text.push_str(&text[offset..r.range.start]);
        out.text.push_str(&link(r.label, r.kind, id));
        offset = r.range.end;
    }
    out.text.push_str(&text[offset..]);
    // An annotation references its screenshot indirectly, without a second token in the editor.
    for record in &mut out.records {
        if record["kind"] != "preview-annotation" {
            continue;
        }
        let Some(old) = record["screenshotContextId"].as_str() else {
            continue;
        };
        let Some(image) = records.and_then(|rs| {
            rs.iter()
                .find(|v| v["version"] == 1 && v["kind"] == "image" && v["contextId"] == old)
        }) else {
            record
                .as_object_mut()
                .unwrap()
                .remove("screenshotContextId");
            out.lost = true;
            continue;
        };
        let key = ("image", image["contextId"].as_str().unwrap());
        let id = if let Some(id) = remap.get(&key) {
            id.clone()
        } else {
            let id = crate::compose::new_id().map_err(|_| NOT_PASTED)?;
            let mut file = image.clone();
            file["contextId"] = json!(id);
            file["environmentId"] = parsed.as_ref().unwrap()["source"]["environmentId"].clone();
            out.files.push(file);
            remap.insert(key, id.clone());
            id
        };
        record["screenshotContextId"] = json!(id);
    }
    if let Some(env) = destination
        && contains_threads(&out.text)
    {
        rewrite_threads(
            &mut out,
            env,
            peers,
            records.map(Vec::as_slice).unwrap_or_default(),
            title,
        )?;
    }
    Ok(out)
}

const HOSTED: &str = "https://app.t3.codes/threads/";
const CUSTOM: &str = "t3-thread://v2/";

/// The environment and the thread that a link names.
pub fn thread_link(href: &str) -> Option<(Option<String>, String)> {
    if let Some(thread) = href.strip_prefix("t3-thread://v1/") {
        return Some((None, decode_segment(thread)?));
    }
    let path = href
        .strip_prefix(CUSTOM)
        .or_else(|| href.strip_prefix(HOSTED))?;
    let (environment, thread) = path.split_once('/')?;
    Some((Some(decode_segment(environment)?), decode_segment(thread)?))
}

pub fn links_threads(text: &str) -> bool {
    text.contains(HOSTED) || text.contains("t3-thread://v")
}

pub fn contains_threads(text: &str) -> bool {
    text.contains(HOSTED) || text.contains(CUSTOM) || text.contains("t3-context://v1/thread/")
}

pub(crate) fn decode_segment(raw: &str) -> Option<String> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
        } else {
            b
        });
    }
    String::from_utf8(out)
        .ok()
        .filter(|id| !id.is_empty() && !id.chars().any(char::is_control))
}

fn rewrite_threads(
    out: &mut Import,
    owner: &str,
    peers: &HashSet<String>,
    copied: &[Value],
    title: impl Fn(&str, &str) -> Option<String>,
) -> Result<(), &'static str> {
    use pulldown_cmark::{Event, Parser, Tag};
    static BARE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"https://app\.t3\.codes/threads/[a-zA-Z0-9_%-]+(?:\.+[a-zA-Z0-9_%-]+)*/[a-zA-Z0-9_%-]+(?:\.+[a-zA-Z0-9_%-]+)*").unwrap()
    });
    let source = &out.text;
    let mut links = Vec::new();
    let mut skip = 0;
    for (event, range) in Parser::new(source).into_offset_iter() {
        if range.start < skip {
            continue;
        }
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Image { .. }) => skip = range.end,
            Event::Start(Tag::Link { dest_url, .. }) => {
                skip = range.end;
                let text = source[range.clone()]
                    .strip_prefix('[')
                    .and_then(|s| s.rsplit_once("]("))
                    .map_or("", |(s, _)| s);
                links.push((range, dest_url.to_string(), text));
            }
            Event::Text(_) => {
                for m in BARE.find_iter(&source[range.clone()]) {
                    let start = range.start + m.start();
                    let end = range.start + m.end();
                    if source[..start]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_ascii_alphanumeric() || "%/?#=&@+-".contains(c))
                        || source[end..]
                            .trim_start_matches('.')
                            .starts_with(['/', '?', '#', '%', '-'])
                    {
                        continue;
                    }
                    links.push((start..end, m.as_str().to_owned(), ""));
                }
            }
            _ => {}
        }
    }
    let mut body = String::new();
    let mut offset = 0;
    for (range, href, caption) in links {
        let (env, written, decoded) = if let Some(path) = href.strip_prefix(HOSTED) {
            let Some((a, b)) = path.split_once('/') else {
                continue;
            };
            if !BARE.find(&href).is_some_and(|m| m.as_str() == href) {
                continue;
            }
            let (Some(environment), Some(thread)) = (decode_segment(a), decode_segment(b)) else {
                continue;
            };
            (environment, thread, None)
        } else if let Some(path) = href.strip_prefix(CUSTOM) {
            let Some((a, b)) = path.split_once('/') else {
                continue;
            };
            if a.is_empty() || b.is_empty() {
                continue;
            }
            (
                a.to_owned(),
                b.to_owned(),
                decode_segment(b).filter(|d| d != b),
            )
        } else {
            continue;
        };
        if env != owner && !peers.contains(&env) {
            continue;
        }
        let candidates = [Some(written.as_str()), decoded.as_deref()];
        let known = copied
            .iter()
            .find_map(|record| {
                let id = record["threadId"].as_str()?;
                (record["kind"] == "thread"
                    && record["environmentId"] == env
                    && candidates.contains(&Some(id)))
                .then_some((id, record["title"].as_str()?.to_owned()))
            })
            .or_else(|| {
                candidates
                    .into_iter()
                    .flatten()
                    .find_map(|id| title(&env, id).map(|name| (id, name)))
            });
        let (thread, name) = known.unwrap_or_else(|| {
            (
                written.as_str(),
                if caption.is_empty() {
                    "Thread".into()
                } else {
                    caption.replace("\\_", "_").replace("\\*", "*")
                },
            )
        });
        let name = label(&name, "thread");
        let id = if let Some(id) = out
            .records
            .iter()
            .find(|r| r["kind"] == "thread" && r["environmentId"] == env && r["threadId"] == thread)
            .and_then(|r| r["contextId"].as_str())
        {
            id.to_owned()
        } else {
            if out.records.len() >= 200 {
                return Err(NO_ROOM);
            }
            let id = crate::compose::new_id().map_err(|_| NOT_PASTED)?;
            out.records.push(json!({"version":1,"kind":"thread","label":name,"title":name,"contextId":id,"environmentId":env,"threadId":thread}));
            id
        };
        body.push_str(&source[offset..range.start]);
        body.push_str(&link(&name, "thread", &id));
        offset = range.end;
    }
    body.push_str(&source[offset..]);
    out.text = body;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thread_links_use_destination_peers_and_known_titles_without_rewriting_code() {
        let text = "[remote](t3-thread://v2/peer/a%20b) https://app.t3.codes/threads/peer/a%20b. <t3-thread://v2/local/t> https://app.t3.codes/threads/unlinked/t `https://app.t3.codes/threads/peer/example`";
        let pasted = import(
            text,
            None,
            Some("local"),
            &HashSet::from(["peer".into()]),
            |env, id| (env == "peer" && id == "a b").then(|| "Known".into()),
        )
        .unwrap();
        assert_eq!(pasted.records.len(), 2);
        assert_eq!(refs(&pasted.text).len(), 3);
        assert_eq!(pasted.records[0]["title"], "Known");
        assert_eq!(pasted.records[0]["threadId"], "a b");
        assert!(pasted.text.contains("threads/unlinked/t"));
        assert!(pasted.text.contains("threads/peer/example"));
    }
    #[test]
    fn annotation_remaps_implicit_and_explicit_screenshots_once() {
        let data = json!({"version":1,"source":{"environmentId":"src"},"records":[
            {"version":1,"kind":"preview-annotation","contextId":"a","label":"Button","screenshotContextId":"s"},
            {"version":1,"kind":"image","contextId":"s","label":"Shot","attachmentId":"img"}
        ]});
        for suffix in ["", " ![Shot](t3-context://v1/image/s)"] {
            let result = import(
                &format!("[Button](t3-context://v1/preview-annotation/a){suffix}"),
                Some(&data.to_string()),
                Some("src"),
                &HashSet::new(),
                |_, _| None,
            )
            .unwrap();
            assert_eq!(result.files.len(), 1);
            assert_eq!(
                result.records[0]["screenshotContextId"],
                result.files[0]["contextId"]
            );
            assert_ne!(result.files[0]["contextId"], "s");
        }
    }
    #[test]
    fn fragment_scopes_rekeys_and_drops_deleted_context() {
        let data = json!({"version":1,"source":{"environmentId":"env"},"records":[{"kind":"mention","contextId":"a","version":1,"label":"x","path":"x"},{"kind":"thread","contextId":"b","version":1,"label":"elsewhere","environmentId":"other","threadId":"t"}]});
        let text = "[x](t3-context://v1/mention/a) [x](t3-context://v1/mention/a) [b](t3-context://v1/thread/b)";
        let result = import(
            text,
            Some(&data.to_string()),
            Some("env"),
            &HashSet::new(),
            |_, _| None,
        )
        .unwrap();
        assert_eq!(result.skipped, ["b"]);
        assert!(!result.lost);
        assert_eq!(result.records.len(), 1);
        assert_ne!(result.records[0]["contextId"], "a");
        assert_eq!(refs(&result.text)[0].id, refs(&result.text)[1].id);
        assert!(retained("deleted", &result.records).is_empty());
        assert_eq!(retained(&result.text, &result.records), result.records);
        assert!(refs(&format!("```\n{text}\n```")).is_empty());
    }
}
