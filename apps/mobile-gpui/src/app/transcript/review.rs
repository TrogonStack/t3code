use crate::app::context_sheet::Comment;
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

pub(super) enum Part<'a> {
    Text(&'a str),
    Note(Box<Note>),
}

pub(super) struct Note {
    pub comment: Comment,
    /// Comments written on a pull request keep the look of a reply.
    pub own: bool,
}

struct Fields {
    path: String,
    section_id: String,
    section: String,
    range: String,
    text: String,
    patch: String,
    language: String,
}

/// The text of a message and the notes on code that sit between it.
pub(super) fn split(message: &str) -> Option<Vec<Part<'_>>> {
    let notes = notes(message);
    if notes.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    let mut from = 0;
    let words = |parts: &mut Vec<_>, range: Range<usize>| {
        let text = message[range].trim();
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
    };
    for (range, note) in notes {
        words(&mut parts, from..range.start);
        from = range.end;
        parts.push(Part::Note(Box::new(Note {
            own: !note.section_id.starts_with("pull-request:"),
            comment: Comment::new(
                [note.path, note.section, note.range, note.text],
                &note.patch,
                Some(&note.language),
            ),
        })));
    }
    words(&mut parts, from..message.len());
    Some(parts)
}

fn notes(message: &str) -> Vec<(Range<usize>, Fields)> {
    static NOTE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"<review_comment\b([^>]*)>\s*([\s\S]*?)</review_comment>").unwrap()
    });
    if !message.contains("<review_comment") {
        return Vec::new();
    }
    let chips = crate::composer_context::refs(message);
    let hidden = |range: &Range<usize>| {
        let inside = |at: usize| chips.iter().any(|chip| chip.range.contains(&at));
        inside(range.start) || inside(range.end - 1)
    };
    NOTE.captures_iter(message)
        .filter_map(|found| {
            let range = found.get(0)?.range();
            let note = read(found.get(1)?.as_str(), found.get(2)?.as_str())?;
            (!hidden(&range)).then_some((range, note))
        })
        .collect()
}

fn read(attributes: &str, body: &str) -> Option<Fields> {
    static PAIR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"([a-zA-Z][a-zA-Z0-9_-]*)="([^"]*)""#).unwrap());
    let field = |name: &str| {
        let mut pairs = PAIR.captures_iter(attributes);
        let pair = pairs.find(|pair| pair.get(1).is_some_and(|key| key.as_str() == name))?;
        let value = pair.get(2)?.as_str();
        let value = [
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&quot;", "\""),
            ("&amp;", "&"),
        ]
        .into_iter()
        .fold(value.to_owned(), |value, (from, to)| {
            value.replace(from, to)
        });
        Some(value).filter(|value| !value.is_empty())
    };
    let whole =
        |name| field(name).is_some_and(|value: String| value.bytes().all(|b| b.is_ascii_digit()));
    if !whole("startIndex") || !whole("endIndex") {
        return None;
    }
    let named = |name, other: &str| {
        let value = field(name).map(|value| value.trim().to_owned());
        value
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| other.to_owned())
    };
    let (text, language, patch) = last_fence(body).unwrap_or((body, "", ""));
    Some(Fields {
        path: field("filePath")?,
        section_id: field("sectionId")?,
        section: named("sectionTitle", "Review"),
        range: named("rangeLabel", "line"),
        text: text.trim().to_owned(),
        patch: patch.to_owned(),
        language: if language.is_empty() {
            "diff".to_owned()
        } else {
            language.to_owned()
        },
    })
}

/// The text before the last closed fence, then the language and the lines of that fence.
fn last_fence(body: &str) -> Option<(&str, &str, &str)> {
    static OPEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(`{3,})([^\s`]*)[^\n]*\n").unwrap());
    let mut from = 0;
    let mut last = None;
    while let Some(open) = OPEN.captures_at(body, from) {
        let (Some(all), Some(ticks), Some(language)) = (open.get(0), open.get(1), open.get(2))
        else {
            break;
        };
        let close = format!("\n{}", ticks.as_str());
        let Some(end) = body[all.end()..].find(&close) else {
            from = all.end();
            continue;
        };
        let inner = &body[all.end()..all.end() + end];
        last = Some((&body[..all.start()], language.as_str(), inner));
        from = all.end() + end + close.len();
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_needs_its_place_in_the_change_and_keeps_quoted_fences_as_text() {
        let note = |attributes: &str| {
            format!(
                "Look:\n<review_comment {attributes}>\nTry\n```rs\nx\n```\nhere\n```diff\n-a\n+b\n```\n</review_comment>\nThanks"
            )
        };
        let whole = note(
            r#"sectionId="s" sectionTitle="A &amp; B" filePath="a&lt;b.rs" startIndex="1" endIndex="2" rangeLabel="+1 to +2""#,
        );
        let found = notes(&whole);
        let [(range, fields)] = &found[..] else {
            panic!("one note");
        };
        assert_eq!(&whole[..range.start], "Look:\n");
        assert_eq!(&whole[range.end..], "\nThanks");
        assert_eq!(fields.path, "a<b.rs");
        assert_eq!(fields.section, "A & B");
        assert_eq!(fields.text, "Try\n```rs\nx\n```\nhere");
        assert_eq!(fields.patch, "-a\n+b");
        assert_eq!(fields.language, "diff");
        assert!(notes(&note(r#"sectionId="s" filePath="a" startIndex="1""#)).is_empty());
    }
}
