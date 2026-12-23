//! Splits a reply into its Markdown, its folds and its artifact templates, with the rules of
//! `apps/mobile/src/lib/markdownDetails.ts` and `packages/shared/src/codexMarkdownDirectives.ts`.

use pulldown_cmark::{Event, Parser, Tag};
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

// Comments and code come first so that a tag inside them is not taken for one.
static TAGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)<!--(?s:.*?)(?:-->|\z)|```(?s:.*?)(?:```|\z)|`[^`\n]*`|(<(/?)details\b((?:[^>"']|"[^"]*"|'[^']*')*)>)"#,
    )
    .unwrap()
});
static OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)(?:^|\s)open(?:\s|=|/|$)|"[^"]*"|'[^']*'"#).unwrap());
static SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)^\s*<summary\b(?:[^>"']|"[^"]*"|'[^']*')*>((?s:.*?))</summary\s*>"#).unwrap()
});
static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<(?:[^>"']|"[^"]*"|'[^']*')*>"#).unwrap());
static ENTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&(?:#(\d+)|#[xX]([0-9a-fA-F]+)|([a-zA-Z]+));").unwrap());
static TEMPLATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?m)^ {0,3}::artifact-template(?:\[[^\]\n]*\])?\{((?:[^}"'\n]|"[^"\n]*"|'[^'\n]*')*)\}[ \t]*$"#,
    )
    .unwrap()
});
static ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"([\w-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'}]+))"#).unwrap());

#[derive(PartialEq, Debug)]
pub enum Section<'a> {
    Markdown(&'a str),
    Fold {
        summary: Option<String>,
        body: &'a str,
        open: bool,
        /// Where the fold starts in the text it was split from.
        at: usize,
    },
    Template(Template),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Template {
    pub kind: Kind,
    pub name: String,
    pub skill: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Document,
    Presentation,
    Spreadsheet,
    Site,
    GoogleDocs,
    GoogleSlides,
    GoogleSheets,
    Image,
    Email,
    Slack,
}

impl Kind {
    fn read(value: &str) -> Option<Self> {
        Some(match value {
            "document" => Self::Document,
            "presentation" => Self::Presentation,
            "spreadsheet" => Self::Spreadsheet,
            "site" => Self::Site,
            "google-docs" => Self::GoogleDocs,
            "google-slides" => Self::GoogleSlides,
            "google-sheets" => Self::GoogleSheets,
            "image" => Self::Image,
            "email" => Self::Email,
            "slack" => Self::Slack,
            _ => return None,
        })
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Document | Self::GoogleDocs => "doc.text",
            Self::Presentation | Self::Spreadsheet | Self::GoogleSlides | Self::GoogleSheets => {
                "chart.bar.xaxis"
            }
            Self::Site => "safari",
            Self::Image => "camera",
            Self::Email | Self::Slack => "text.bubble",
        }
    }
}

impl Template {
    fn read(attributes: &str) -> Option<Self> {
        let value = |name: &str| {
            let found = ATTRIBUTE
                .captures_iter(attributes)
                .filter(|found| &found[1] == name)
                .last()?;
            let value = found.get(2).or_else(|| found.get(3)).or(found.get(4))?;
            Some(decoded(value.as_str()))
        };
        let directory = value("skill_directory")?;
        let bytes = directory.as_bytes();
        let absolute = directory.starts_with('/')
            || directory.starts_with(r"\\")
            || (bytes.first().is_some_and(u8::is_ascii_alphabetic)
                && bytes.get(1) == Some(&b':')
                && matches!(bytes.get(2), Some(b'/' | b'\\')));
        let gallery =
            value("gallery_kind").is_none_or(|v| matches!(&*v, "imagegen" | "product-design"));
        if !absolute || !gallery {
            return None;
        }
        Some(Self {
            kind: Kind::read(&value("artifact_kind")?)?,
            name: Some(value("display_name")?.trim().to_owned()).filter(|name| !name.is_empty())?,
            skill: value("skill_name").filter(|skill| skill.starts_with("artifact-template-"))?,
        })
    }

    /// The message to finish for work that starts from this template.
    fn prompt(&self) -> String {
        let skill = format!("${}", self.skill);
        match self.kind {
            Kind::Document => format!("Create a document using this {skill} about…"),
            Kind::Presentation => {
                format!("Create a presentation using the {skill} template about…")
            }
            Kind::Spreadsheet => format!("Create a spreadsheet using this {skill} about…"),
            Kind::Site => format!("Create a Site using this {skill} about…"),
            Kind::GoogleDocs => format!("Create a Google Doc using this {skill} about…"),
            Kind::GoogleSlides => {
                format!("Create a Google Slides presentation using this {skill} about…")
            }
            Kind::GoogleSheets => format!("Create a Google Sheet using this {skill} about…"),
            Kind::Image => format!("Create an image using this {skill} of…"),
            Kind::Email => format!("Draft an email using this {skill} about…"),
            Kind::Slack => format!("Draft a Slack message using this {skill} about…"),
        }
    }

    /// The draft with the message at its end, or None when it already ends with it.
    pub fn draft(&self, draft: &str) -> Option<String> {
        let prompt = self.prompt();
        let ends = draft
            .trim_end()
            .strip_suffix(&prompt)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with(char::is_whitespace));
        if ends {
            return None;
        }
        let space = !draft.is_empty() && !draft.ends_with(char::is_whitespace);
        Some(format!("{draft}{}{prompt}", if space { " " } else { "" }))
    }
}

fn decoded(text: &str) -> String {
    ENTITY
        .replace_all(text, |found: &regex::Captures| {
            let number = |group: usize, radix: u32| {
                let code = u32::from_str_radix(found.get(group)?.as_str(), radix).ok()?;
                char::from_u32(code).map(String::from)
            };
            let named = || {
                Some(match found.get(3)?.as_str() {
                    "amp" => "&".to_owned(),
                    "lt" => "<".to_owned(),
                    "gt" => ">".to_owned(),
                    "quot" => "\"".to_owned(),
                    "apos" => "'".to_owned(),
                    "nbsp" => "\u{a0}".to_owned(),
                    _ => return None,
                })
            };
            number(1, 10)
                .or_else(|| number(2, 16))
                .or_else(named)
                .unwrap_or_else(|| found[0].to_owned())
        })
        .into_owned()
}

struct Fold {
    tag: Range<usize>,
    open: bool,
    body_end: usize,
    end: usize,
}

/// A fold opens only between paragraphs; once open, a tag inside one can close it. A fold that
/// has not closed yet runs to the end.
fn folds(markdown: &str) -> Vec<Fold> {
    let mut found = Vec::new();
    let mut current: Option<(Range<usize>, bool)> = None;
    let (mut depth, mut nested) = (0usize, 0usize);
    for (event, span) in Parser::new(markdown).into_offset_iter() {
        let html = match event {
            Event::Start(Tag::HtmlBlock) => {
                nested += 1;
                nested == 1 || depth > 0
            }
            Event::Start(_) => {
                nested += 1;
                false
            }
            Event::End(_) => {
                nested = nested.saturating_sub(1);
                false
            }
            Event::InlineHtml(_) => depth > 0,
            _ => false,
        };
        let Some(text) = markdown.get(span.clone()).filter(|_| html) else {
            continue;
        };
        for tag in TAGS.captures_iter(text) {
            let Some(whole) = tag.get(1) else { continue };
            let place = span.start + whole.start()..span.start + whole.end();
            if tag[2].is_empty() {
                if depth == 0 {
                    let open = OPEN
                        .find_iter(&tag[3])
                        .any(|part| !part.as_str().starts_with(['"', '\'']));
                    current = Some((place, open));
                }
                depth += 1;
            } else if depth > 0 {
                depth -= 1;
                if depth == 0
                    && let Some((tag, open)) = current.take()
                {
                    found.push(Fold {
                        tag,
                        open,
                        body_end: place.start,
                        end: place.end,
                    });
                }
            }
        }
    }
    if let Some((tag, open)) = current {
        found.push(Fold {
            tag,
            open,
            body_end: markdown.len(),
            end: markdown.len(),
        });
    }
    found
}

fn templates<'a>(markdown: &'a str, sections: &mut Vec<Section<'a>>) {
    if markdown.contains("::artifact-template") {
        let mut start = 0;
        let mut nested = 0usize;
        for (event, span) in Parser::new(markdown).into_offset_iter() {
            match event {
                Event::Start(Tag::Paragraph) if nested == 0 => {
                    let text = markdown.get(span.clone()).unwrap_or_default();
                    for line in TEMPLATE.captures_iter(text) {
                        let (Some(whole), Some(template)) = (line.get(0), Template::read(&line[1]))
                        else {
                            continue;
                        };
                        sections.push(Section::Markdown(
                            &markdown[start..span.start + whole.start()],
                        ));
                        sections.push(Section::Template(template));
                        start = span.start + whole.end();
                    }
                    nested += 1;
                }
                Event::Start(_) => nested += 1,
                Event::End(_) => nested = nested.saturating_sub(1),
                _ => {}
            }
        }
        sections.push(Section::Markdown(&markdown[start..]));
    } else {
        sections.push(Section::Markdown(markdown));
    }
}

fn mentions(text: &str, word: &[u8]) -> bool {
    text.as_bytes()
        .windows(word.len())
        .any(|part| part.eq_ignore_ascii_case(word))
}

/// The sections of a reply, or None when all of it is Markdown.
pub fn split(markdown: &str) -> Option<Vec<Section<'_>>> {
    let folds = if mentions(markdown, b"<details") {
        folds(markdown)
    } else {
        Vec::new()
    };
    if folds.is_empty() && !markdown.contains("::artifact-template") {
        return None;
    }
    let mut sections = Vec::new();
    let mut start = 0;
    for fold in folds {
        templates(&markdown[start..fold.tag.start], &mut sections);
        let mut body = &markdown[fold.tag.end..fold.body_end];
        let summary = SUMMARY.captures(body).map(|found| {
            body = &body[found[0].len()..];
            let text = TAG.replace_all(found.get(1).map_or("", |v| v.as_str()), "");
            decoded(&text).trim().to_owned()
        });
        sections.push(Section::Fold {
            summary: summary.filter(|text| !text.is_empty()),
            body,
            open: fold.open,
            at: fold.tag.start,
        });
        start = fold.end;
    }
    templates(&markdown[start..], &mut sections);
    sections
        .retain(|section| !matches!(section, Section::Markdown(text) if text.trim().is_empty()));
    Some(sections)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fold<'a>(summary: &str, body: &'a str, at: usize) -> Section<'a> {
        Section::Fold {
            summary: (!summary.is_empty()).then(|| summary.to_owned()),
            body,
            open: false,
            at,
        }
    }

    #[test]
    fn details_become_folds_unless_they_are_code_or_inline() {
        assert_eq!(
            split(
                "Short.\n\n<details>\n<summary title=\"a > b\"><b>Step &amp; check</b></summary>\n\n<details>\nInner\n</details>\n\n</details>\n\nAfter."
            ),
            Some(vec![
                Section::Markdown("Short.\n\n"),
                fold("Step & check", "\n\n<details>\nInner\n</details>\n\n", 8),
                Section::Markdown("\n\nAfter."),
            ])
        );
        // The closing tag has not streamed yet.
        assert_eq!(
            split("<details>\n<summary>Plan</summary>\n\n```html\n</details>"),
            Some(vec![fold("Plan", "\n\n```html\n</details>", 0)])
        );
        assert_eq!(
            split("<details data-x=\"open\" open>\nText\n</details>"),
            Some(vec![Section::Fold {
                summary: None,
                body: "\nText\n",
                open: true,
                at: 0,
            }])
        );
        for text in [
            "```html\n<details>\n<summary>Code</summary>\n</details>\n```",
            "Use `<details>` for folds.",
            "Text <details><summary>inline</summary>body</details> more",
            "<!-- <details> -->\n\nVisible answer.",
        ] {
            assert_eq!(split(text), None, "{text}");
        }
    }

    #[test]
    fn a_whole_template_becomes_a_card_that_extends_the_draft() {
        let line = r#"::artifact-template{artifact_kind="slack" display_name="Weekly note" skill_directory="/skills/a" skill_name="artifact-template-note"}"#;
        let text = format!("Saved.\n\n{line}\n\n```\n{line}\n```");
        let sections = split(&text).unwrap();
        let [
            Section::Markdown(_),
            Section::Template(template),
            Section::Markdown(code),
        ] = &sections[..]
        else {
            panic!("{sections:?}")
        };
        assert!(code.contains("::artifact-template"));
        assert_eq!(template.name, "Weekly note");
        let draft = template.draft("Hi").unwrap();
        assert_eq!(
            draft,
            "Hi Draft a Slack message using this $artifact-template-note about…"
        );
        assert_eq!(template.draft(&draft), None);
        let broken = line.replace("/skills/a", "skills/a");
        assert_eq!(split(&broken), Some(vec![Section::Markdown(&broken)]));
    }
}
