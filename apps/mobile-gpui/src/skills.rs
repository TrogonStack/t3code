use crate::provider_commands::Skill;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// Where the text names a skill, outside of its code and links.
pub fn named<'a>(text: &str, skills: &'a [Skill]) -> Vec<(Range<usize>, &'a Skill)> {
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    let mut found: Vec<_> = text
        .match_indices('$')
        .filter_map(|(at, _)| {
            let before = text[..at].chars().next_back();
            if before.is_some_and(|c| word(c) || matches!(c, '$' | '\\')) {
                return None;
            }
            let rest = &text[at + 1..];
            let skill = skills
                .iter()
                .filter(|skill| {
                    rest.strip_prefix(&skill.name)
                        .is_some_and(|rest| !rest.starts_with(word))
                })
                .max_by_key(|skill| skill.name.len())?;
            Some((at..at + 1 + skill.name.len(), skill))
        })
        .collect();
    if found.is_empty() {
        return found;
    }
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut code = false;
    for (event, span) in Parser::new_ext(text, options).into_offset_iter() {
        let covered = match event {
            Event::Start(Tag::CodeBlock(_)) => {
                code = true;
                true
            }
            Event::End(TagEnd::CodeBlock) => {
                code = false;
                true
            }
            Event::Text(_) => code,
            Event::Start(Tag::Link { .. } | Tag::Image { .. })
            | Event::Code(_)
            | Event::Html(_)
            | Event::InlineHtml(_) => true,
            _ => false,
        };
        if covered {
            found.retain(|(at, _)| at.end <= span.start || at.start >= span.end);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_message_names_skills_outside_of_code_and_links() {
        let offer = crate::provider_commands::Offer::read(&json!({
            "skills": [{"name": "review"}, {"name": "review:deep"}, {"name": ""}],
        }));
        let own = offer.at(None).every_skill();

        let text = "Use $review, $review:deep and $reviews, a$review, `$review` or [$review](a).\n\n    $review\n";
        let named: Vec<_> = named(text, own)
            .into_iter()
            .map(|(at, skill)| (&text[at], skill.name.as_str()))
            .collect();
        assert_eq!(
            named,
            [("$review", "review"), ("$review:deep", "review:deep")]
        );
    }
}
