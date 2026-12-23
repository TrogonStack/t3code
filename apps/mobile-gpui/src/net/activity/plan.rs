//! How a proposed plan is shown, with the rules of `packages/shared/src/proposedPlanText.ts`.

use pulldown_cmark::{Event, Parser, Tag};
use std::collections::HashSet;

#[derive(Clone, PartialEq, Debug)]
pub struct Plan {
    pub title: Option<String>,
    /// The Markdown without the title that the card shows above it.
    pub body: String,
    /// All of it, as copying and saving write it.
    pub text: String,
}

struct Heading {
    first: usize,
    last: usize,
    text: String,
}

fn indented(line: &str) -> &str {
    let bare = line.trim_start_matches(' ');
    if line.len() - bare.len() > 3 {
        ""
    } else {
        bare
    }
}

/// None when the line is no heading, and empty text for a heading without any.
fn heading(line: &str) -> Option<&str> {
    let line = indented(line);
    let text = line.trim_start_matches('#');
    if !(1..=6).contains(&(line.len() - text.len()))
        || !(text.is_empty() || text.starts_with([' ', '\t']))
    {
        return None;
    }
    let end = text.trim_end_matches([' ', '\t']);
    let open = end.trim_end_matches('#');
    let closed = open.len() < end.len() && open.ends_with([' ', '\t']);
    Some(if closed { open } else { text }.trim())
}

fn headings(lines: &[&str]) -> Vec<Heading> {
    let source = lines.join("\n");
    let row = |at: usize| {
        source
            .bytes()
            .take(at)
            .filter(|byte| *byte == b'\n')
            .count()
    };
    let mut depth = 0;
    let mut found = Vec::new();
    for (event, range) in Parser::new(&source).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 && matches!(tag, Tag::Heading { .. }) {
                    let shown = source.get(range.clone()).unwrap_or_default().trim_end();
                    let first = row(range.start);
                    let last = row(range.start + shown.len());
                    let text = if last > first {
                        let parts = lines.get(first..last).unwrap_or_default();
                        let parts = parts.iter().map(|line| line.trim());
                        parts
                            .filter(|line| !line.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ")
                    } else {
                        let line = lines.get(first).copied().unwrap_or_default();
                        heading(line).unwrap_or_default().to_owned()
                    };
                    if !text.is_empty() {
                        found.push(Heading { first, last, text });
                    }
                    if found.len() == 2 {
                        return found;
                    }
                }
                depth += 1;
            }
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
    found
}

impl Plan {
    pub fn read(markdown: &str) -> Self {
        let plain = markdown
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let all: Vec<&str> = plain.split('\n').collect();
        let mut found = headings(&all).into_iter();
        let (title, next) = (found.next(), found.next());
        Self {
            body: body(&plain, title.as_ref(), next.as_ref()),
            title: title.map(|title| title.text),
            text: format!("{}\n", markdown.trim_end()),
        }
    }
}

/// Keeps the comments and the text that stand before the title.
fn body(plain: &str, title: Option<&Heading>, next: Option<&Heading>) -> String {
    let lines: Vec<&str> = plain.trim_end().split('\n').collect();
    let mut start = 0;
    let mut comment = None;
    let mut kept: Vec<std::ops::Range<usize>> = Vec::new();
    for line in &lines {
        if comment.is_none() && indented(line).starts_with("<!--") {
            comment = Some(start);
        }
        match comment {
            None if !line.trim().is_empty() && heading(line) != Some("") => break,
            Some(from) => {
                if let Some((_, rest)) = line.split_once("-->") {
                    if !kept.is_empty() || !rest.trim().is_empty() {
                        kept.push(from..start + 1);
                    }
                    comment = None;
                }
            }
            None => {}
        }
        start += 1;
    }
    let first = kept.first().map(|block| block.start);
    if let (None, Some(first)) = (title, first) {
        return lines.get(first..).unwrap_or_default().join("\n");
    }
    let content = start;
    if let Some(title) = title {
        start = title.last + 1;
    }
    let skip = |start: usize| {
        let rest = lines.get(start..).unwrap_or_default();
        start
            + rest
                .iter()
                .take_while(|line| line.trim().is_empty())
                .count()
    };
    start = skip(start);
    let summary = |text: &str| text.eq_ignore_ascii_case("summary");
    if lines
        .get(start)
        .and_then(|line| heading(line))
        .is_some_and(summary)
    {
        start += 1;
    } else if let Some(next) = next.filter(|next| next.first == start && summary(&next.text)) {
        start = next.last + 1;
    }
    let body = lines.get(skip(start)..).unwrap_or_default().join("\n");
    if let Some(title) = title.filter(|title| title.first > content) {
        let before = lines.get(first.unwrap_or(content)..title.first);
        let before = before.unwrap_or_default().join("\n");
        let before = before.trim_end();
        if body.is_empty() {
            return before.to_owned();
        }
        let text = format!("{before}\n{body}");
        let used: HashSet<&str> = text.split(|c: char| !c.is_ascii_digit()).collect();
        let label = (0..).map(|n: usize| n.to_string());
        let label = label.into_iter().find(|n| !used.contains(n.as_str()));
        // The definition shows nothing and keeps two lists from running into each other.
        return format!("{before}\n\n[{}]: <>\n\n{body}", label.unwrap_or_default());
    }
    let blocks = kept.into_iter().filter_map(|block| lines.get(block));
    let before = blocks.map(|block| block.join("\n")).collect::<Vec<_>>();
    match (before.is_empty(), body.is_empty()) {
        (true, _) => body,
        (_, true) => before.join("\n"),
        _ => format!("{}\n\n{body}", before.join("\n")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_leaves_the_body_and_what_stands_before_it_stays() {
        let read = |text: &str| {
            let plan = Plan::read(text);
            (plan.title.unwrap_or_default(), plan.body)
        };
        let pair = |title: &str, body: &str| (title.to_owned(), body.to_owned());
        assert_eq!(
            read("\u{feff}# Move it #\r\n\r\n## Summary\r\n\r\n- One\r\n"),
            pair("Move it", "- One")
        );
        assert_eq!(
            read("Long\ntitle\n====\n\nBody"),
            pair("Long title", "Body")
        );
        assert_eq!(read("```\n# code\n```"), pair("", "```\n# code\n```"));
        assert_eq!(read("<!-- plan -->\n# A\nB"), pair("A", "B"));
        assert_eq!(read("<!-- a --> note\n# A\nB 0"), {
            pair("A", "<!-- a --> note\n\nB 0")
        });
        assert_eq!(
            read("- first 0\n\n# A\n- second"),
            pair("A", "- first 0\n\n[1]: <>\n\n- second")
        );
        assert_eq!(read("# Only"), pair("Only", ""));
        assert_eq!(Plan::read("# A\nB\n\n").text, "# A\nB\n");
    }
}
