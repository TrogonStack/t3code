//! The cards an agent leaves in the feed when only the user can go on: a secret, a machine link,
//! a feedback report or a move. Rules follow `packages/client-runtime/src/*Request.ts`.
use super::Value;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub item: String,
    /// The thread that asked. A fork inherits the card but cannot answer it.
    pub thread: String,
    pub stage: Stage,
    pub body: Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Pending,
    Done,
    Declined,
    Ended,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Secret(Secret),
    Link(Link),
    Feedback(Box<Feedback>),
    Handoff(Handoff),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Secret {
    pub label: String,
    pub reason: String,
    pub page: Option<Page>,
    /// The agent's own `url`, shown next to the button so the user can check it.
    pub address: Option<String>,
    pub placeholder: Option<String>,
    pub fields: Option<Vec<Field>>,
    pub file: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub href: String,
    pub host: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub label: String,
    pub placeholder: String,
    pub secret: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub reason: String,
    pub url: Option<String>,
    pub environment: Option<String>,
    pub hint: Option<String>,
    pub access: Option<String>,
    pub linked: Option<String>,
    pub granted: Option<String>,
    pub failure: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Feedback {
    pub kind: &'static str,
    pub subject: String,
    pub expected: String,
    pub actual: String,
    pub workaround: String,
    pub outline: Option<Trace>,
    pub conversation: Option<Trace>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    pub turns: u64,
    pub truncated: bool,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub turn: u64,
    pub what: What,
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Tool(String),
    User(u64),
    Agent(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Handoff {
    pub environment: Option<String>,
    pub project: Option<String>,
    pub accepted: Option<String>,
}

fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn some(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

impl Ask {
    pub fn read(item: &Value) -> Option<Self> {
        let (status, body) = match item["type"].as_str()? {
            "secret_request" => ("secretStatus", Body::Secret(Secret::read(item))),
            "link_request" => (
                "linkStatus",
                Body::Link(Link {
                    reason: string(&item["reason"]),
                    url: some(&item["url"]),
                    environment: some(&item["environmentId"]),
                    hint: some(&item["hint"]),
                    access: some(&item["requestedAccess"]),
                    linked: some(&item["linkedLabel"]),
                    granted: some(&item["linkedAccess"]),
                    failure: some(&item["failure"]),
                }),
            ),
            "feedback_request" => (
                "feedbackStatus",
                Body::Feedback(Box::new(Feedback::read(item))),
            ),
            "handoff_request" => (
                "handoffStatus",
                Body::Handoff(Handoff {
                    environment: some(&item["environmentId"]),
                    project: some(&item["projectId"]),
                    accepted: some(&item["acceptedLabel"]),
                }),
            ),
            _ => return None,
        };
        let stage = match item[status].as_str()? {
            "pending" => Stage::Pending,
            "saved" | "linked" | "sent" | "accepted" => Stage::Done,
            "declined" => Stage::Declined,
            "cancelled" => Stage::Ended,
            "failed" => Stage::Failed,
            _ => return None,
        };
        Some(Self {
            item: item["id"].as_str()?.to_owned(),
            thread: string(&item["threadId"]),
            stage,
            body,
        })
    }
}

impl Secret {
    fn read(item: &Value) -> Self {
        let (reason, address) = (string(&item["reason"]), some(&item["url"]));
        Self {
            label: string(&item["label"]),
            page: address
                .clone()
                .or_else(|| reason_link(&reason))
                .and_then(|url| page(&url)),
            reason,
            address,
            placeholder: some(&item["placeholder"]),
            fields: item["fields"].as_array().map(|fields| {
                fields
                    .iter()
                    .filter_map(|field| {
                        Some(Field {
                            name: field["name"].as_str()?.to_owned(),
                            label: string(&field["label"]),
                            placeholder: string(&field["placeholder"]),
                            secret: field["secret"] != false,
                        })
                    })
                    .collect()
            }),
            file: item["delivery"] == "file",
        }
    }
}

impl Feedback {
    fn read(item: &Value) -> Self {
        let preview = &item["preview"];
        Self {
            kind: match preview["kind"].as_str() {
                Some("bug") => "Bug",
                Some("confusing") => "Confusing",
                Some("missing_capability") => "Missing capability",
                Some("wrong_docs") => "Wrong docs",
                _ => "Other",
            },
            subject: string(&preview["subject"]),
            expected: string(&preview["expected"]),
            actual: string(&preview["actual"]),
            workaround: string(&preview["workaround"]),
            outline: Trace::read(&preview["trace"]),
            conversation: Trace::read(&item["conversationTrace"]),
        }
    }

    /// Exactly what Send sends.
    pub fn trace(&self, with_conversation: bool) -> Option<&Trace> {
        self.conversation
            .as_ref()
            .filter(|_| with_conversation)
            .or(self.outline.as_ref())
    }
}

impl Trace {
    fn read(value: &Value) -> Option<Self> {
        let entries = value["entries"].as_array()?;
        Some(Self {
            turns: value["turns"].as_u64().unwrap_or_default(),
            truncated: value["truncated"] == true,
            entries: entries
                .iter()
                .map(|entry| {
                    let length = entry["length"].as_u64().unwrap_or_default();
                    Entry {
                        turn: entry["turn"].as_u64().unwrap_or_default(),
                        what: match entry["type"].as_str() {
                            Some("user") => What::User(length),
                            Some("assistant") => What::Agent(length),
                            _ => What::Tool(tool_line(entry)),
                        },
                        text: some(&entry["text"]),
                    }
                })
                .collect(),
        })
    }

    /// Counted back to the oldest turn with text, so a newer turn without any is still inside it.
    pub fn text_turns(&self) -> u64 {
        self.entries
            .iter()
            .filter(|entry| entry.text.is_some())
            .map(|entry| entry.turn)
            .min()
            .map_or(0, |first| (self.turns + 1).saturating_sub(first))
    }
}

fn tool_line(entry: &Value) -> String {
    let time = entry["durationMs"].as_f64().map(|ms| {
        if ms < 10_000. {
            format!("{:.1} s", ms / 1000.)
        } else {
            format!("{:.0} s", ms / 1000.)
        }
    });
    [
        Some(some(&entry["tool"]).unwrap_or_else(|| "tool".into())),
        some(&entry["outcome"]),
        time,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// Only http(s), so an agent cannot make a card open another scheme.
pub fn page(address: &str) -> Option<Page> {
    let url = url::Url::parse(address.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str().filter(|host| !host.is_empty())?;
    Some(Page {
        host: url
            .port()
            .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")),
        href: url.into(),
    })
}

fn trim_punctuation(link: &str) -> &str {
    let mut kept = link;
    while let Some(last) = kept.chars().next_back().filter(|c| ".,;:!?)".contains(*c)) {
        if last == ')' && kept.matches('(').count() >= kept.matches(')').count() {
            break;
        }
        kept = kept.get(..kept.len() - 1).unwrap_or_default();
    }
    kept
}

/// Drops a closing `*` or `_` run only when the same run opened emphasis before the link and is
/// still open.
fn trim_emphasis<'a>(link: &'a str, before: &str) -> &'a str {
    let Some(mark) = link.chars().next_back().filter(|c| matches!(c, '*' | '_')) else {
        return link;
    };
    let count = link.chars().rev().take_while(|c| *c == mark).count().min(3);
    let run = regex::escape(&mark.to_string().repeat(count));
    let (Ok(open), Ok(close)) = (
        Regex::new(&format!(r"(?:^|[\s(*_]){run}")),
        Regex::new(&format!(r"\S{run}(?:[\s.,;:!?)]|$)")),
    ) else {
        return link;
    };
    let after = |end: usize| before.get(end..).unwrap_or_default();
    let opener = open
        .find_iter(before)
        .filter(|found| !after(found.end()).starts_with(char::is_whitespace))
        .last();
    match opener {
        Some(opener) if !close.is_match(after(opener.end())) => {
            trim_punctuation(link.get(..link.len() - count).unwrap_or_default())
        }
        _ => link,
    }
}

/// The one distinct link in the reason, for agents that put it there instead of in `url`.
fn reason_link(reason: &str) -> Option<String> {
    static LINK: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            r#"(?i)`(https?://[^`\s]+)`|<(https?://[^>\s]+)>|\]\((https?://(?:[^()\s]|\([^()\s]*\))+)\)|(https?://(?:[^\s<>"'`\[\]]|\[[^\s<>"'`\[\]]*\])+)"#,
        )
        .ok()
    });
    let mut found: Option<String> = None;
    for captures in LINK.as_ref()?.captures_iter(reason) {
        let link = match captures.get(4) {
            Some(bare) => {
                let before = reason.get(..bare.start()).unwrap_or_default();
                let mut link = trim_punctuation(bare.as_str());
                loop {
                    let next = trim_emphasis(link, before);
                    if next == link {
                        break link;
                    }
                    link = next;
                }
            }
            None => (1..=3).find_map(|group| captures.get(group))?.as_str(),
        };
        let link = page(link).map_or_else(|| link.to_owned(), |page| page.href);
        if found.as_ref().is_some_and(|other| *other != link) {
            return None;
        }
        found = Some(link);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_reason_offers_its_only_link_without_the_text_around_it() {
        for (reason, expected) in [
            ("Get it at https://a.dev/keys.", Some("https://a.dev/keys")),
            ("See (https://a.dev/x_(y)).", Some("https://a.dev/x_(y)")),
            (
                "Open **https://a.dev/k**, then paste",
                Some("https://a.dev/k"),
            ),
            ("Open **_https://a.dev/k_**.", Some("https://a.dev/k")),
            ("snake https://a.dev/k_", Some("https://a.dev/k_")),
            (
                "[keys](https://a.dev/k) or <https://a.dev/k>",
                Some("https://a.dev/k"),
            ),
            ("https://a.dev and https://a.dev/", Some("https://a.dev/")),
            ("https://a.dev or https://b.dev", None),
            ("ftp://a.dev", None),
        ] {
            assert_eq!(reason_link(reason).as_deref(), expected, "{reason}");
        }
        assert_eq!(page("javascript:alert(1)"), None);
        assert_eq!(page("http://a.dev:8080/x").unwrap().host, "a.dev:8080");
    }

    #[test]
    fn a_report_counts_its_text_back_to_the_oldest_turn_that_has_any() {
        let ask = Ask::read(&json!({
            "type":"feedback_request","id":"i","threadId":"t","feedbackStatus":"pending",
            "preview":{"kind":"bug","subject":"S","expected":"","actual":"","workaround":"",
                "trace":{"turns":3,"truncated":false,"entries":[
                    {"type":"tool","turn":1,"tool":"Bash","outcome":"failed","durationMs":1234}]}},
            "conversationTrace":{"turns":4,"truncated":true,"entries":[
                {"type":"user","turn":3,"length":4,"text":"help"},
                {"type":"assistant","turn":4,"length":9}]}
        }))
        .unwrap();
        let Body::Feedback(report) = &ask.body else {
            panic!()
        };
        let outline = report.trace(false).unwrap();
        assert_eq!(outline.text_turns(), 0);
        assert_eq!(
            outline.entries[0].what,
            What::Tool("Bash · failed · 1.2 s".into())
        );
        assert_eq!(report.trace(true).unwrap().text_turns(), 2);
    }
}
