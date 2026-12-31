//! Quotes from an assistant reply, held in the message text as links.
use crate::composer_trigger::{encode_query, encode_segment};
use regex::Regex;
use serde_json::json;
use std::{borrow::Cow, ops::Range, sync::LazyLock};

pub const MAX_TEXT: usize = 8_000;
pub const MAX_COMMENT: usize = 8_000;
const CONTEXT: usize = 32;
const MAX_ID: usize = 4_096;
const MAX_HREF: usize = 9 * (MAX_TEXT + MAX_COMMENT + 3 * MAX_ID + 2 * CONTEXT) + 1_000;
const MAX_MESSAGE: usize = 120_000;
const PREFIX: &str = "t3-citation://v1/";

/// Places are UTF-16 offsets into the reply as people read it, with whitespace collapsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quote {
    pub environment: String,
    pub thread: String,
    pub message: String,
    pub text: String,
    pub comment: Option<String>,
    pub start: usize,
    pub end: usize,
    pub prefix: String,
    pub suffix: String,
}

pub fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn space(ch: char) -> bool {
    ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}')
}

/// Every run of whitespace as one space, also at the ends.
fn flat(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if !space(ch) {
            out.push(ch);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

pub fn first(text: &str, most: usize) -> &str {
    let mut used = 0;
    let end = text.char_indices().find_map(|(at, ch)| {
        used += ch.len_utf16();
        (used > most).then_some(at)
    });
    &text[..end.unwrap_or(text.len())]
}

fn last(text: &str, most: usize) -> &str {
    let mut used = 0;
    let start = text.char_indices().rev().find_map(|(at, ch)| {
        used += ch.len_utf16();
        (used > most).then_some(at + ch.len_utf8())
    });
    &text[start.unwrap_or(0)..]
}

impl Quote {
    /// `range` is what was selected in `text`, in UTF-16 units.
    pub fn select(source: (&str, &str, &str), text: &str, range: Range<usize>) -> Option<Self> {
        let (environment, thread, message) = source;
        let before = first(text, range.start);
        let quote = first(&text[before.len()..], range.len());
        if quote.trim_matches(space).is_empty() {
            return None;
        }
        let through = &text[..before.len() + quote.len()];
        // A selection that starts inside a run of whitespace shares its one space.
        let shared = before.ends_with(space) && quote.starts_with(space);
        let mut before = flat(before);
        if shared {
            before.pop();
        }
        let (whole, through) = (flat(text), flat(through));
        Some(Self {
            environment: environment.to_owned(),
            thread: thread.to_owned(),
            message: message.to_owned(),
            text: quote.to_owned(),
            comment: None,
            start: units(&before),
            end: units(&through),
            prefix: last(&before, CONTEXT).to_owned(),
            suffix: first(&whole[through.len()..], CONTEXT).to_owned(),
        })
    }

    pub fn with_comment(&self, comment: &str) -> Self {
        let comment = comment.trim();
        Self {
            comment: (!comment.is_empty()).then(|| comment.to_owned()),
            ..self.clone()
        }
    }

    pub fn href(&self) -> String {
        let path = [&self.environment, &self.thread, &self.message].map(|id| encode_segment(id));
        let (start, end) = (self.start.to_string(), self.end.to_string());
        let mut query = vec![
            ("text", &*self.text),
            ("start", &start),
            ("end", &end),
            ("prefix", &self.prefix),
            ("suffix", &self.suffix),
        ];
        query.extend(self.comment.as_deref().map(|comment| ("comment", comment)));
        let query = query
            .into_iter()
            .map(|(key, value)| format!("{key}={}", encode_query(value)))
            .collect::<Vec<_>>();
        format!("{PREFIX}{}?{}", path.join("/"), query.join("&"))
    }

    pub fn link(&self) -> String {
        format!("[Assistant quote]({})", self.href())
    }

    pub fn parse(href: &str) -> Option<Self> {
        if !href.starts_with(PREFIX) || href.len() > MAX_HREF {
            return None;
        }
        let url = url::Url::parse(href).ok()?;
        if url.fragment().is_some() {
            return None;
        }
        // The parser drops "." and ".." segments, which are valid ids.
        let path = href[PREFIX.len()..].split('?').next()?;
        let ids: Vec<_> = path
            .split('/')
            .map(|part| {
                let id = crate::composer_context::decode_segment(part)?;
                (!id.trim().is_empty() && units(&id) <= MAX_ID).then_some(id)
            })
            .collect::<Option<_>>()?;
        let [environment, thread, message] = <[String; 3]>::try_from(ids).ok()?;
        let pairs: Vec<_> = url.query_pairs().collect();
        let value = |key: &str| {
            let mut own = pairs.iter().filter(|(name, _)| name == key);
            let (_, value) = own.next()?;
            own.next().is_none().then(|| value.to_string())
        };
        let place = |key| {
            let digits = value(key)?;
            let plain = digits.len() <= 16 && digits.bytes().all(|b| b.is_ascii_digit());
            plain.then(|| digits.parse().ok())?
        };
        let comment = value("comment");
        if pairs.len() != 5 + usize::from(comment.is_some()) {
            return None;
        }
        let quote = Self {
            environment,
            thread,
            message,
            text: value("text")?,
            comment,
            start: place("start")?,
            end: place("end")?,
            prefix: value("prefix")?,
            suffix: value("suffix")?,
        };
        let sound = quote.end > quote.start
            && !quote.text.trim_matches(space).is_empty()
            && units(&quote.text) <= MAX_TEXT
            && quote.comment.as_deref().map_or(0, units) <= MAX_COMMENT
            && units(&quote.prefix) <= CONTEXT
            && units(&quote.suffix) <= CONTEXT;
        sound.then_some(quote)
    }

    pub fn label(&self) -> String {
        let comment = self.comment.as_deref().map(str::trim);
        let said = comment.filter(|comment| !comment.is_empty());
        let said = flat(said.unwrap_or(&self.text));
        let label = first(&said, 64);
        if label.len() == said.len() {
            said
        } else {
            format!("{label}…")
        }
    }
}

struct Found<'a> {
    range: Range<usize>,
    href: &'a str,
    quote: Quote,
}

fn find(text: &str) -> Vec<Found<'_>> {
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[Assistant quote\]\((t3-citation://v1/[^\s)]+)\)").unwrap());
    if !text.contains(PREFIX) {
        return vec![];
    }
    let links = LINK.captures_iter(text);
    links
        .filter_map(|link| {
            let href = link.get(1)?.as_str();
            Some(Found {
                range: link.get(0)?.range(),
                href,
                quote: Quote::parse(href)?,
            })
        })
        .collect()
}

pub struct Chip<'a> {
    pub range: Range<usize>,
    pub label: Cow<'a, str>,
    pub kind: &'a str,
    pub id: &'a str,
}

pub fn may_hold_chips(text: &str) -> bool {
    text.contains("t3-context://v1/") || text.contains(PREFIX)
}

/// Everything in a draft that shows as a chip. The id of a quote is its address.
pub fn chips(text: &str) -> Vec<Chip<'_>> {
    let context = crate::composer_context::refs(text).into_iter();
    let mut chips: Vec<_> = context
        .map(|item| Chip {
            range: item.range,
            label: item.label.into(),
            kind: item.kind,
            id: item.id,
        })
        .chain(find(text).into_iter().map(|item| Chip {
            range: item.range,
            label: item.quote.label().into(),
            kind: "citation",
            id: item.href,
        }))
        .collect();
    chips.sort_by_key(|chip| chip.range.start);
    chips
}

/// Whether a message still fits once the server spells its quotes out for the provider.
pub fn fits(text: &str) -> bool {
    let found = find(text);
    if found.is_empty() || units(text) > MAX_MESSAGE {
        return units(text) <= MAX_MESSAGE;
    }
    let mut known: Vec<&str> = vec![];
    let mut spelled = vec![];
    let mut length = units(text);
    for item in &found {
        let at = known.iter().position(|href| *href == item.href);
        let at = at.unwrap_or_else(|| {
            let quote = &item.quote;
            known.push(item.href);
            let mut citation = json!({
                "version": 1,
                "environmentId": quote.environment,
                "threadId": quote.thread,
                "messageId": quote.message,
                "text": quote.text,
                "start": quote.start,
                "end": quote.end,
                "prefix": quote.prefix,
                "suffix": quote.suffix,
            });
            if let Some(comment) = &quote.comment {
                citation["comment"] = comment.as_str().into();
            }
            let id = format!("assistant-quote-{}", known.len());
            spelled.push(json!({"id": id, "citation": citation}));
            known.len() - 1
        });
        length += format!("[assistant-quote-{}]", at + 1).len();
        length -= units(&text[item.range.clone()]);
    }
    let data = serde_json::to_string_pretty(&spelled).unwrap_or_default();
    let escaped = data.matches(['<', '>', '&']).count() * "u003c".len();
    let commented = found.iter().any(|item| item.quote.comment.is_some());
    // The words `expandAssistantCitationsForProvider` puts around the quotes.
    let around = 48 + if commented { 287 } else { 174 };
    length + units(&data) + escaped + around <= MAX_MESSAGE
}

/// A reply as people read it, which is what the places of a quote refer to.
pub fn readable(markdown: &str) -> String {
    use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH;
    let mut out = String::new();
    let mut gap = "";
    let mut hidden = 0;
    for event in Parser::new_ext(markdown, options) {
        let piece: Cow<str> = match event {
            Event::Start(Tag::Image { .. } | Tag::HtmlBlock) => {
                hidden += 1;
                continue;
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let diagram = matches!(&kind, CodeBlockKind::Fenced(info)
                    if info.split_whitespace().next() == Some("mermaid"));
                hidden += usize::from(diagram || hidden > 0);
                gap = "\n\n";
                continue;
            }
            Event::End(TagEnd::Image | TagEnd::HtmlBlock) => {
                hidden -= 1;
                continue;
            }
            Event::End(TagEnd::CodeBlock) => {
                if hidden > 0 {
                    hidden -= 1;
                } else if out.ends_with('\n') {
                    out.pop();
                }
                continue;
            }
            Event::Start(Tag::Paragraph | Tag::Heading { .. }) => {
                gap = "\n\n";
                continue;
            }
            Event::Start(Tag::Item | Tag::TableCell) => {
                gap = if gap.is_empty() { "\n" } else { gap };
                continue;
            }
            Event::Text(text) | Event::Code(text) => text.into_string().into(),
            Event::InlineMath(tex) => format!("\\({}\\)", tex.trim()).into(),
            Event::DisplayMath(tex) => format!("\\[\n{}\n\\]", tex.trim()).into(),
            Event::SoftBreak | Event::HardBreak => "\n".into(),
            _ => continue,
        };
        if hidden > 0 || piece.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str(gap);
        }
        gap = "";
        out.push_str(&piece);
    }
    out
}

pub fn lead(prefix: &str) -> String {
    flat(prefix).trim_start().to_owned()
}

pub fn trail(suffix: &str) -> String {
    flat(suffix).trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: (&str, &str, &str) = ("env", "thread", "message");

    fn select(markdown: &str, quote: &str, nth: usize) -> Quote {
        let text = readable(markdown);
        let (at, _) = text.match_indices(quote).nth(nth).unwrap();
        let start = units(&text[..at]);
        Quote::select(SOURCE, &text, start..start + units(quote)).unwrap()
    }

    #[test]
    fn places_count_the_text_people_read_in_collapsed_utf16_units() {
        let same = select("first **quote** then **quote** last", "quote", 1);
        assert_eq!((same.start, same.end), (17, 22));
        assert_eq!(same.prefix, "first quote then ");
        assert_eq!(same.suffix, " last");
        let source = "![before](image.png)\n\n```mermaid\nA[\"quote\"]\n```\n\n<details><summary>quote</summary>\n\nquote quote\n\n</details>";
        assert_eq!(select(source, "quote", 0).start, 0);
        assert_eq!(select(source, "quote", 1).start, 6);
        let blocks = select("- 🎉 one\n- two\n\n```text\ncode\n```\n\nthree", "three", 0);
        assert_eq!(blocks.start, units("🎉 one two code "));
        let spaced = readable("one\n\ntwo");
        let shared = Quote::select(SOURCE, &spaced, 4..8).unwrap();
        assert_eq!((shared.start, shared.end), (3, 7));
        assert!(Quote::select(SOURCE, &spaced, 3..5).is_none());
    }

    #[test]
    fn a_quote_survives_its_link_and_shows_its_comment() {
        let quote = Quote {
            thread: "thread/(1) é".into(),
            ..select(
                "say \"a & b\" (now) + 100%\n\nmore",
                "\"a & b\" (now) + 100%",
                0,
            )
        };
        let commented = quote.with_comment("  why?\n");
        let text = format!("see {} and {}", quote.link(), commented.link());
        let chips = chips(&text);
        assert_eq!(chips.len(), 2);
        assert_eq!(Quote::parse(chips[0].id), Some(quote.clone()));
        assert_eq!(Quote::parse(chips[1].id), Some(commented.clone()));
        assert_eq!(chips[0].label, "\"a & b\" (now) + 100%");
        assert_eq!(chips[1].label, "why?");
        assert_eq!(commented.with_comment(" "), quote);
        assert!(Quote::parse(&format!("{}&extra=1", quote.href())).is_none());
        let long = "🎉".repeat(40);
        assert_eq!(
            select(&long, &long, 0).label(),
            format!("{}…", "🎉".repeat(32))
        );
    }

    #[test]
    fn repeated_quotes_count_once_toward_the_length_of_a_message() {
        let quote = select(&"a".repeat(MAX_TEXT), &"a".repeat(MAX_TEXT), 0);
        let same = quote.link().repeat(14);
        assert!(units(&same) < MAX_MESSAGE && fits(&same));
        let line = "<".repeat(MAX_TEXT);
        let other = |n: usize| quote.with_comment(&format!("{n}{}", &line[1..])).link();
        let long = [1, 2, 3].map(other).concat();
        assert!(units(&long) < MAX_MESSAGE && !fits(&long));
        assert!(fits(&quote.with_comment("short").link()));
        assert!(!fits(&"a".repeat(MAX_MESSAGE + 1)));
    }
}
