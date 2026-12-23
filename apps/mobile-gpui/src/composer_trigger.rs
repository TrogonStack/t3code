//! What the composer popover is asking for, and how its matches rank and serialize.
//! Ported from packages/shared `composerTrigger`, `searchRanking`, `composerContextReferences`,
//! and packages/client-runtime `modelSearch`.
use regex::Regex;
use serde_json::{Value, json};
use std::{ops::Range, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

macro_rules! pattern {
    ($name:ident, $source:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($source).unwrap());
    };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Mention,
    PullRequest,
    Command,
    Skill,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trigger {
    pub kind: Kind,
    pub query: String,
    pub range: Range<usize>,
}

fn space(ch: char) -> bool {
    ch.is_whitespace() || ch == '\u{feff}'
}

pub fn detect(text: &str, cursor: usize) -> Option<Trigger> {
    pattern!(
        PULL_REQUEST,
        r"(?:^|\p{Ps})#([\p{L}\p{N}][\p{L}\p{M}\p{N}_-]*)?$"
    );
    pattern!(CURRENCY, r"^\p{Sc}");
    pattern!(
        AMOUNT,
        r"^\.?[0-9][0-9,._]*(?:[kKmMbBtT]|[eE][0-9]+)?[.,;:!?)]*$"
    );
    let before = text.get(..cursor)?;
    let start = before
        .char_indices()
        .rfind(|(_, ch)| space(*ch))
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    let token = &before[start..];
    let trigger = |kind, query: &str| {
        Some(Trigger {
            kind,
            query: query.into(),
            range: start..cursor,
        })
    };
    if let Some(query) = token.strip_prefix('/') {
        let rest = &text[start + 1..];
        let word = &rest[..rest.find(space).unwrap_or(rest.len())];
        // A second separator makes the word a path, even when the caret precedes it.
        return (!word.contains(['/', '\\']))
            .then(|| trigger(Kind::Command, query))
            .flatten();
    }
    let currency = CURRENCY.find(token);
    if !token.starts_with('@')
        && currency.is_none()
        && let Some(found) = PULL_REQUEST.captures(token)
    {
        let query = found.get(1).map_or("", |m| m.as_str());
        return Some(Trigger {
            kind: Kind::PullRequest,
            query: query.into(),
            range: cursor - query.len() - 1..cursor,
        });
    }
    if let Some(sign) = currency {
        let query = &token[sign.end()..];
        return (!AMOUNT.is_match(query))
            .then(|| trigger(Kind::Skill, query))
            .flatten();
    }
    trigger(Kind::Mention, token.strip_prefix('@')?)
}

/// Code spans and fenced blocks keep `/`, `$`, `#` and `@` as typed.
pub fn inside_code(text: &str, cursor: usize) -> bool {
    use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};
    if !text.contains('`') && !text.contains("~~~") {
        return false;
    }
    Parser::new(text).into_offset_iter().any(|(event, range)| {
        let source = &text[range.clone()];
        let end = match event {
            Event::Code(_) => range.end,
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) => {
                let mark = if source.starts_with('~') {
                    "~~~"
                } else {
                    "```"
                };
                let closed = source
                    .trim_end()
                    .lines()
                    .skip(1)
                    .last()
                    .is_some_and(|line| line.trim_start().starts_with(mark));
                if closed {
                    range.start + source.trim_end().len()
                } else {
                    text.len() + 1
                }
            }
            _ => return false,
        };
        range.start < cursor && cursor < end
    })
}

pub fn fold(text: &str) -> String {
    text.to_lowercase().nfc().collect()
}

#[derive(Clone, Copy, Default)]
struct Bases {
    exact: i64,
    prefix: Option<i64>,
    boundary: Option<i64>,
    includes: Option<i64>,
    fuzzy: Option<i64>,
    ignore_position: bool,
}

fn chars_to(value: &str, byte: usize) -> i64 {
    value[..byte].chars().count() as i64
}

/// How far a query's letters are spread through a value, or none when one is missing.
fn subsequence(value: &str, query: &str, ignore_position: bool) -> Option<i64> {
    let mut wanted = query.chars().peekable();
    let (mut first, mut previous, mut gaps) = (None, None, 0);
    for (at, ch) in value.chars().enumerate() {
        if wanted.peek() != Some(&ch) {
            continue;
        }
        wanted.next();
        let at = at as i64;
        let start = *first.get_or_insert(at);
        gaps += previous.map_or(0, |last| at - last - 1);
        previous = Some(at);
        if wanted.peek().is_none() {
            let length = query.chars().count() as i64;
            let span = at - start + 1 - length;
            if ignore_position {
                return Some(gaps * 3 + span);
            }
            let excess = (value.chars().count() as i64 - length).min(64);
            return Some(start * 2 + gaps * 3 + span + excess);
        }
    }
    None
}

fn score(value: &str, query: &str, bases: Bases, markers: &[&str]) -> Option<i64> {
    if value.is_empty() || query.is_empty() {
        return None;
    }
    if value == query {
        return Some(bases.exact);
    }
    let place = |index: i64| if bases.ignore_position { 0 } else { index * 2 };
    let penalty = if bases.ignore_position {
        0
    } else {
        (value.chars().count() as i64 - query.chars().count() as i64).clamp(0, 64)
    };
    if let Some(base) = bases.prefix.filter(|_| value.starts_with(query)) {
        return Some(base + penalty);
    }
    if let Some(base) = bases.boundary {
        let at = markers
            .iter()
            .filter_map(|marker| {
                let found = value.find(&format!("{marker}{query}"))?;
                Some(chars_to(value, found + marker.len()))
            })
            .min();
        if let Some(at) = at {
            return Some(base + place(at) + penalty);
        }
    }
    if let Some(base) = bases.includes
        && let Some(at) = value.find(query)
    {
        return Some(base + place(chars_to(value, at)) + penalty);
    }
    Some(bases.fuzzy? + subsequence(value, query, bases.ignore_position)?)
}

const WORDS: &[&str] = &[" ", "-", "_", "/"];
const NAME: &[&str] = &["-", "_", "/"];

pub struct Named<'a> {
    pub name: &'a str,
    pub display: Option<&'a str>,
    pub short: Option<&'a str>,
    pub description: Option<&'a str>,
}

impl Named<'_> {
    fn score(&self, query: &str, fuzzy: bool) -> Option<i64> {
        let bases = |base: i64, loose: Option<i64>| Bases {
            exact: base,
            prefix: Some(base + 2),
            boundary: Some(base + 4),
            includes: Some(base + 6),
            fuzzy: loose.filter(|_| fuzzy),
            ..Default::default()
        };
        // `$` ranks an unnamed skill by its own name in the display slot too.
        let display = self.display.or(fuzzy.then_some(self.name));
        [
            (Some(self.name), bases(0, Some(100)), NAME),
            (display, bases(1, Some(110)), WORDS),
            (self.short, bases(20, None), WORDS),
            (self.description, bases(30, None), WORDS),
        ]
        .into_iter()
        .filter_map(|(value, bases, markers)| score(&fold(value?), query, bases, markers))
        .min()
    }
}

/// Ranks a skill inside the `/` menu, where `/skill` lists them all.
pub fn score_slash_skill(skill: &Named, query: &str) -> Option<i64> {
    let query = fold(query);
    let query = match query.strip_prefix("skill:") {
        Some(rest) => rest,
        None if query == "skill" => "",
        None => &query,
    };
    if query.is_empty() {
        return Some(0);
    }
    skill.score(query, false)
}

/// The twenty best skills for `$`, as indexes into `skills`.
pub fn rank_skills(skills: &[Named], query: &str) -> Vec<usize> {
    pattern!(SIGNS, r"^\p{Sc}+");
    let query = fold(&SIGNS.replace(query.trim(), ""));
    if query.is_empty() {
        return (0..skills.len().min(20)).collect();
    }
    let mut ranked: Vec<_> = skills
        .iter()
        .enumerate()
        .filter_map(|(at, skill)| {
            let label = skill.display.unwrap_or(skill.name).to_lowercase();
            Some((skill.score(&query, true)?, label, skill.name, at))
        })
        .collect();
    ranked.sort();
    ranked.truncate(20);
    ranked.into_iter().map(|(.., at)| at).collect()
}

#[derive(Default)]
pub struct ModelNames<'a> {
    pub name: &'a str,
    pub backend: Option<&'a str>,
    pub driver: &'a str,
    pub provider: &'a str,
    pub slug: &'a str,
}

impl ModelNames<'_> {
    fn joined(&self) -> String {
        let names = [
            Some(self.name),
            self.backend,
            Some(self.driver),
            Some(self.provider),
        ];
        let names: Vec<_> = names.into_iter().flatten().collect();
        fold(&names.join(" "))
    }

    fn score(&self, words: &str) -> Option<i64> {
        let whole = |name: &str| fold(name).split_whitespace().collect::<Vec<_>>().join(" ");
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        if words == whole(self.name) {
            return Some(-1000);
        }
        let joined = self.joined();
        let fields = [
            (0, self.name),
            (20, self.backend.unwrap_or_default()),
            (30, self.driver),
            (40, self.provider),
            (50, &joined),
            (60, self.slug),
        ]
        .map(|(base, text)| (base, fold(text.trim())));
        let mut total = 0;
        for token in words.split(' ') {
            total += fields
                .iter()
                .filter_map(|(base, field)| {
                    let base = *base;
                    let bases = Bases {
                        exact: base,
                        prefix: Some(base + 2),
                        boundary: Some(base + 4),
                        includes: Some(base + 6),
                        fuzzy: (token.chars().count() >= 3).then_some(base + 100),
                        ignore_position: true,
                    };
                    score(field, token, bases, WORDS)
                })
                .min()?;
        }
        Some(total)
    }
}

/// The models an `@` mention names, best first. A bare `@` or a single letter names none.
pub fn rank_models(models: &[ModelNames], query: &str) -> Vec<usize> {
    pattern!(SEPARATORS, r"[:/]+");
    pattern!(HYPHENS, r"-+");
    let spaced = SEPARATORS.replace_all(&fold(query), " ").trim().to_owned();
    let plain = HYPHENS.replace_all(&spaced, " ").trim().to_owned();
    if plain.chars().filter(|ch| !ch.is_whitespace()).count() < 2 {
        return Vec::new();
    }
    let starts_word = |haystack: &str, token: &str| {
        haystack.match_indices(token).any(|(at, _)| {
            !haystack[..at].chars().next_back().is_some_and(|ch| {
                ch.is_alphanumeric() || unicode_normalization::char::is_combining_mark(ch)
            })
        })
    };
    let mut queries = vec![spaced.as_str()];
    if plain != spaced {
        queries.push(&plain);
    }
    for words in queries {
        let mut ranked: Vec<_> = models
            .iter()
            .enumerate()
            .filter(|(_, model)| {
                let haystack = model.joined();
                words
                    .split_whitespace()
                    .all(|token| starts_word(&haystack, token))
            })
            .filter_map(|(at, model)| Some((model.score(words)?, at)))
            .collect();
        if !ranked.is_empty() {
            ranked.sort_unstable();
            ranked.truncate(8);
            return ranked.into_iter().map(|(_, at)| at).collect();
        }
    }
    Vec::new()
}

pub fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn encoded(text: &str, keep: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut buffer = [0; 4];
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || keep.contains(ch) {
            out.push(ch);
        } else {
            for byte in ch.encode_utf8(&mut buffer).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// `encodeURIComponent`, with the marks a Markdown link cannot hold escaped too.
pub fn encode_segment(text: &str) -> String {
    encoded(text, "-_.~")
}

/// `URLSearchParams` writes spaces as `+`.
pub fn encode_query(text: &str) -> String {
    encoded(text, "-_.* ").replace(' ', "+")
}

// Bare names a reader would not take for a file, and names that read as a URI scheme.
fn needs_dot_slash(path: &str) -> bool {
    pattern!(ROOTED, r"(?i)^(?:[a-z]:[\\/]|[\\/])");
    pattern!(SCHEME, r"(?i)^[a-z][a-z\d+.-]*:");
    pattern!(PREFIXED, r"^(?:~|\.{1,2})/");
    pattern!(ELIDED, r"(?:^|[\\/])(?:\.{3,}|…)(?:[\\/]|$)");
    pattern!(
        NESTED,
        r"^(?:[\p{L}\p{M}\p{N}._$+@()\[\]-]+(?: +[\p{L}\p{M}\p{N}._$+@()\[\]-]+)*/)+(?:[\p{L}\p{M}\p{N}._$+@()\[\]-]+(?: +[\p{L}\p{M}\p{N}._$+@()\[\]-]+)*(?::\d+(?::\d+|-\d+)?)?)?$"
    );
    pattern!(
        NAMED,
        r"^[\p{L}\p{M}\p{N}._$+()\[\]-]+(?: +[\p{L}\p{M}\p{N}._$+()\[\]-]+)*\.[\p{L}\p{M}\p{N}_-]+(?::\d+(?::\d+|-\d+)?)?$"
    );
    const PLAIN: [&str; 26] = [
        "Makefile",
        "makefile",
        "GNUmakefile",
        "Dockerfile",
        "Containerfile",
        "Justfile",
        "justfile",
        "Rakefile",
        "Gemfile",
        "Procfile",
        "Brewfile",
        "Caddyfile",
        "Vagrantfile",
        "Jenkinsfile",
        "Podfile",
        "Fastfile",
        "BUILD",
        "WORKSPACE",
        "LICENSE",
        "LICENCE",
        "COPYING",
        "NOTICE",
        "AUTHORS",
        "CONTRIBUTORS",
        "CHANGELOG",
        "README",
    ];
    if path.is_empty() || ROOTED.is_match(path) {
        return false;
    }
    SCHEME.is_match(path)
        || ELIDED.is_match(path)
        || !(PREFIXED.is_match(path)
            || PLAIN.contains(&path)
            || path == "CODEOWNERS"
            || NESTED.is_match(path)
            || NAMED.is_match(path))
}

pub fn file_link(path: &str) -> String {
    let mut label = String::new();
    for ch in basename(path).chars() {
        match ch {
            '[' => label.push_str("&#91;"),
            ']' => label.push_str("&#93;"),
            '\\' | '*' | '_' | '~' | '&' | '`' | '<' => label.extend(['\\', ch]),
            _ => label.push(ch),
        }
    }
    let target = encoded(path, "-_.!~*';/:@=+$,");
    let prefix = if needs_dot_slash(path) { "./" } else { "" };
    format!("[{label}]({prefix}{target})")
}

/// The id a reference to a thread carries, the same on every client so a repeat adds no record.
fn context_id(prefix: &str, value: &str) -> String {
    pattern!(PLAIN, r"^[a-zA-Z0-9_-]{1,128}$");
    pattern!(OTHER, r"[^a-zA-Z0-9_-]+");
    let whole = format!("{prefix}_{value}");
    if PLAIN.is_match(&whole) {
        return whole;
    }
    let units: Vec<_> = whole.encode_utf16().collect();
    let hash = |seed: u32, units: &mut dyn Iterator<Item = &u16>| {
        units.fold(seed, |hash, unit| {
            (hash ^ u32::from(*unit)).wrapping_mul(0x0100_0193)
        })
    };
    let head: String = whole.chars().take(48).collect();
    let slug = OTHER.replace_all(&head, "-");
    let slug = match slug.trim_matches('-') {
        "" => "ctx",
        slug => slug,
    };
    format!(
        "{slug}-{:08x}{:08x}",
        hash(0x811c_9dc5, &mut units.iter()),
        hash(0x9dc5_811c, &mut units.iter().rev())
    )
}

pub fn thread_record(environment: &str, thread: &str, title: &str) -> Value {
    let label = crate::composer_context::label(title, "thread");
    json!({"version":1,"kind":"thread","contextId":context_id("thread", thread),"label":label,
        "environmentId":environment,"threadId":thread,"title":label})
}

pub fn machine_record(environment: &str, name: &str) -> Value {
    json!({"version":1,"kind":"environment","contextId":context_id("environment", environment),
        "label":crate::composer_context::label(name, "environment"),"environmentId":environment})
}

pub fn reference(record: &Value) -> String {
    let field = |key: &str| record[key].as_str().unwrap_or_default();
    crate::composer_context::link(field("label"), field("kind"), field("contextId"))
}

/// `/clear` as the whole message starts a fresh session instead of sending.
pub fn is_clear(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case("/clear")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_end(text: &str) -> Option<(Kind, String, usize)> {
        detect(text, text.len()).map(|t| (t.kind, t.query, t.range.start))
    }

    #[test]
    fn a_token_opens_only_the_menu_it_can_mean() {
        let found = |kind, query: &str, start| Some((kind, query.to_owned(), start));
        assert_eq!(at_end("/mo"), found(Kind::Command, "mo", 0));
        assert_eq!(at_end("look at @src/a"), found(Kind::Mention, "src/a", 8));
        assert_eq!(at_end("see (#12"), found(Kind::PullRequest, "12", 5));
        assert_eq!(at_end("£rev"), found(Kind::Skill, "rev", 0));
        assert_eq!(at_end("use $"), found(Kind::Skill, "", 4));
        for text in [
            "/usr/bin",
            "costs $10k.",
            "a@b",
            "issue#4",
            "#4.",
            "plain",
            "",
        ] {
            assert_eq!(at_end(text), None, "{text}");
        }
        assert_eq!(detect("/usr/bin", 3), None);
        assert_eq!(detect("é", 1), None);
    }

    #[test]
    fn code_keeps_its_symbols() {
        for text in ["`/mo", "`a` /mo", "```\nx\n```\n/mo"] {
            assert!(!inside_code(text, text.len()), "{text}");
        }
        assert!(inside_code("`/mo`", 4));
        assert!(inside_code("```\n/mo", 7));
        assert!(inside_code("~~~\n/mo\n~~~", 7));
    }

    #[test]
    fn skills_rank_names_before_descriptions_and_only_dollar_guesses() {
        let skill = |name, short| Named {
            name,
            display: None,
            short,
            description: None,
        };
        let skills = [
            skill("deploy", Some("Runs a review first")),
            skill("code-review", None),
            skill("review", None),
        ];
        assert_eq!(rank_skills(&skills, "$review"), [2, 1, 0]);
        assert_eq!(rank_skills(&skills, "cdrv"), [1]);
        assert_eq!(rank_skills(&skills, "").len(), 3);
        assert_eq!(score_slash_skill(&skills[1], "cdrv"), None);
        assert_eq!(score_slash_skill(&skills[1], "skill"), Some(0));
        assert!(score_slash_skill(&skills[2], "skill:rev") < score_slash_skill(&skills[1], "rev"));
    }

    #[test]
    fn model_mentions_need_word_starts_and_prefer_a_whole_name() {
        let model = |name, slug| ModelNames {
            name,
            slug,
            driver: "claudeAgent",
            provider: "Claude",
            ..Default::default()
        };
        let models = [
            model("Opus 5 Fast", "opus-5-fast"),
            model("Opus 5", "opus-5"),
            model("Haiku", "haiku"),
        ];
        assert_eq!(rank_models(&models, "opus-5"), [1, 0]);
        assert_eq!(rank_models(&models, "claude:haiku"), [2]);
        assert!(rank_models(&models, "pus").is_empty());
        assert!(rank_models(&models, "o").is_empty());
    }

    #[test]
    fn files_and_references_serialize_as_other_clients_read_them() {
        assert_eq!(file_link("src/a b.rs"), "[a b.rs](src/a%20b.rs)");
        assert_eq!(file_link("notes"), "[notes](./notes)");
        assert_eq!(file_link("LICENSE"), "[LICENSE](LICENSE)");
        assert_eq!(
            file_link("app/[id]/page_(x).tsx"),
            "[page\\_(x).tsx](app/%5Bid%5D/page_%28x%29.tsx)"
        );
        let record = thread_record("env", "0f-1", "Fix [it]");
        assert_eq!(
            reference(&record),
            "[Fix it](t3-context://v1/thread/thread_0f-1)"
        );
        let hashed = context_id("thread", "a:b");
        assert!(hashed.starts_with("thread_a-b-") && hashed.len() == 27);
    }
}
