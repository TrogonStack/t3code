//! Thread and settings ranking, ported from packages/shared/src/paletteSearch.ts.
use super::HALF_LIFE_MS;
use std::cmp::Ordering;
use unicode_normalization::UnicodeNormalization;
use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory};

const WHOLE_WORD: f64 = 1.0;
const WHOLE_NAME: f64 = 1.5;
const MID_WORD: f64 = 0.3;
const TYPO: f64 = 0.45;
const JOINED_WORDS: f64 = 0.6;
const FILLER: [&str; 11] = [
    "a", "an", "and", "for", "in", "of", "on", "the", "to", "with", "",
];

fn alphanumeric(ch: char) -> bool {
    if ch.is_ascii() {
        return ch.is_ascii_alphanumeric();
    }
    matches!(
        ch.general_category_group(),
        GeneralCategoryGroup::Letter | GeneralCategoryGroup::Number
    )
}

fn symbol(ch: char) -> bool {
    !ch.is_ascii() && ch.general_category() == GeneralCategory::OtherSymbol
}

fn letter_mark(ch: char) -> bool {
    !ch.is_ascii()
        && !matches!(ch, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
        && matches!(
            ch.general_category(),
            GeneralCategory::NonspacingMark | GeneralCategory::SpacingMark
        )
}

fn accent(ch: char) -> bool {
    matches!(ch, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}'
        | '\u{fe20}'..='\u{fe2f}')
}

// Thai, Lao, Myanmar and Khmer have no spaces, so a letter after a mark stays their only word start.
fn spaceless(ch: char) -> bool {
    matches!(ch, '\u{e00}'..='\u{eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}')
}

fn cjk(ch: char) -> bool {
    matches!(ch, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}')
}

fn fold(ch: char) -> char {
    if ch.is_ascii() {
        return ch.to_ascii_lowercase();
    }
    let mut folded = ch
        .nfkd()
        .filter(|ch| ch.general_category_group() != GeneralCategoryGroup::Mark)
        .flat_map(char::to_lowercase);
    match (folded.next(), folded.next()) {
        (Some(one), None) => match one {
            'ς' => 'σ',
            '‘' | '’' => '\'',
            'ł' => 'l',
            'ø' => 'o',
            'đ' | 'ð' => 'd',
            'ħ' => 'h',
            'ı' => 'i',
            other => other,
        },
        // A letter that folds to several ("ß") stays one, so lengths compare as typed.
        _ => {
            let mut lower = ch.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(one), None) => one,
                _ => ch,
            }
        }
    }
}

// Results show no highlights, so accents left after composition can go before matching.
fn characters(text: &str) -> Vec<char> {
    if text.is_ascii() {
        text.chars().collect()
    } else {
        text.nfc().filter(|&ch| !accent(ch)).collect()
    }
}

fn starts_word(before: Option<char>, prev: Option<char>, ch: char, next: Option<char>) -> bool {
    if !alphanumeric(ch) && !symbol(ch) {
        return false;
    }
    let Some(prev) = prev else { return true };
    if matches!(prev, '\'' | '’') && before.is_some_and(alphanumeric) {
        return false;
    }
    let continues = alphanumeric(prev) || (letter_mark(prev) && alphanumeric(ch) && !spaceless(ch));
    !continues
        || (prev.is_lowercase() && ch.is_uppercase())
        || (prev.is_uppercase() && ch.is_uppercase() && next.is_some_and(char::is_lowercase))
        || prev.is_numeric() != ch.is_numeric()
        || cjk(ch)
}

struct Text {
    text: Vec<char>,
    starts: Vec<bool>,
}

impl Text {
    fn new(source: &str) -> Self {
        let mut text = characters(source);
        let starts = (0..text.len())
            .map(|i| {
                starts_word(
                    i.checked_sub(2).map(|i| text[i]),
                    i.checked_sub(1).map(|i| text[i]),
                    text[i],
                    text.get(i + 1).copied(),
                )
            })
            .collect();
        for ch in &mut text {
            *ch = fold(*ch);
        }
        Self { text, starts }
    }

    fn at(&self, index: usize, word: &[char]) -> bool {
        self.text[index..].starts_with(word)
    }

    // A vowel sign, or a joiner before a letter, continues the word before it.
    fn mark_continues(&self, end: usize) -> bool {
        let ch = self.text[end];
        letter_mark(ch)
            || (matches!(ch, '\u{200c}' | '\u{200d}')
                && self.text.get(end + 1).copied().is_some_and(alphanumeric))
    }

    fn ends_word(&self, end: usize) -> bool {
        end >= self.text.len()
            || (!self.mark_continues(end) && (self.starts[end] || !alphanumeric(self.text[end])))
    }

    fn word_end(&self, index: usize) -> usize {
        (index + 1..self.text.len())
            .find(|&at| self.starts[at] || !alphanumeric(self.text[at]))
            .unwrap_or(self.text.len())
    }

    fn token(&self, token: &[char], typos: bool, primary: bool, mid_word: bool) -> f64 {
        let own_boundary = !alphanumeric(token[0]) && !symbol(token[0]);
        let mut best = 0.0_f64;
        for index in 0..(self.text.len() + 1).saturating_sub(token.len()) {
            if !self.at(index, token) {
                continue;
            }
            if self.starts[index] || own_boundary {
                let end = index + token.len();
                if self.ends_word(end) {
                    return WHOLE_WORD;
                }
                let run = (end..self.text.len())
                    .take_while(|&at| alphanumeric(self.text[at]) || self.mark_continues(at))
                    .count();
                best = best.max(0.7 + 0.2 * token.len() as f64 / (token.len() + run) as f64);
            } else if mid_word && token.len() >= 4 && best == 0.0 {
                best = MID_WORD;
            }
        }
        if best <= MID_WORD && primary && self.joined(token) {
            return JOINED_WORDS;
        }
        let has_letter = token.iter().any(|&ch| {
            ch.is_ascii_alphabetic()
                || (!ch.is_ascii() && ch.general_category_group() == GeneralCategoryGroup::Letter)
        });
        // Numbers skip typos to keep pull requests distinct.
        if best > MID_WORD || !typos || token.len() < 3 || !has_letter {
            return best;
        }
        if self.typo(token) { TYPO } else { best }
    }

    fn typo(&self, token: &[char]) -> bool {
        // Any looser edit of a short word matches too much: "cron" would find every "con…".
        let short = token.len() <= 4;
        let lengths: &[usize] = if short {
            &[token.len(), token.len() + 1]
        } else {
            &[token.len(), token.len() - 1, token.len() + 1]
        };
        (0..self.text.len())
            .filter(|&at| self.starts[at])
            .any(|at| {
                let first = self.text[at];
                let kept = first == token[0]
                    || (token.len() > 3
                        && first == token[1]
                        && self.text.get(at + 1) == Some(&token[0]));
                if !kept {
                    return false;
                }
                let run = 1 + self.text[at + 1..]
                    .iter()
                    .take_while(|&&ch| alphanumeric(ch))
                    .count();
                let word = &self.text[at..at + run];
                lengths.iter().any(|&length| {
                    word.get(..length).is_some_and(|prefix| {
                        within_one_edit(token, prefix, short && length == token.len())
                    })
                })
            })
    }

    // Words typed together. A short word and a short prefix inside a title are noise
    // ("inth" in "in thread"), so those count only at its start.
    fn joined(&self, token: &[char]) -> bool {
        let first_start = self.starts.iter().position(|&start| start);
        (0..self.text.len())
            .filter(|&at| self.starts[at] && self.text[at] == token[0])
            .any(|start| {
                let mut at = start;
                let mut rest = token;
                let mut runs = Vec::new();
                while !rest.is_empty() && at < self.text.len() {
                    let end = self.word_end(at);
                    let word = &self.text[at..end];
                    if word.starts_with(rest) {
                        runs.push((rest.len(), word.len()));
                        rest = &[];
                    } else if rest.starts_with(word) {
                        runs.push((word.len(), word.len()));
                        rest = &rest[word.len()..];
                        at = end;
                        let contraction = self.text.get(at) == Some(&'\'')
                            && at + 1 < self.text.len()
                            && self.text[at + 1..self.word_end(at + 1)].starts_with(rest);
                        if contraction {
                            at += 1;
                        } else {
                            while at < self.text.len() && !self.starts[at] {
                                at += 1;
                            }
                        }
                    } else {
                        break;
                    }
                }
                let Some(((last, whole), earlier)) = runs.split_last() else {
                    return false;
                };
                rest.is_empty()
                    && !earlier.is_empty()
                    && (last == whole
                        || *last >= 3
                        || first_start == Some(start)
                        || earlier.iter().all(|(run, _)| *run >= 3))
            })
    }

    // Where the words sit side by side as whole words: the phrase's start and end.
    fn phrase(&self, words: &[Vec<char>]) -> Option<(usize, usize)> {
        let own_boundary = !alphanumeric(words[0][0]) && !symbol(words[0][0]);
        (0..self.text.len()).find_map(|start| {
            if !self.starts[start] && !own_boundary {
                return None;
            }
            let mut at = start;
            for (index, word) in words.iter().enumerate() {
                if index > 0 {
                    let gap = self.text[at..]
                        .iter()
                        .take_while(|ch| ch.is_whitespace())
                        .count();
                    if gap == 0 {
                        return None;
                    }
                    at += gap;
                }
                if !self.at(at, word) {
                    return None;
                }
                at += word.len();
            }
            self.ends_word(at).then_some((start, at))
        })
    }
}

fn within_one_edit(left: &[char], right: &[char], swap_only: bool) -> bool {
    if left.len().abs_diff(right.len()) > usize::from(!swap_only) {
        return false;
    }
    let same = left.iter().zip(right).take_while(|(a, b)| a == b).count();
    let (left, right) = (&left[same..], &right[same..]);
    let swapped = left.len() > 1
        && right.len() > 1
        && left[0] == right[1]
        && left[1] == right[0]
        && left[2..] == right[2..];
    let skip = |text: &[char]| -> Vec<char> { text.iter().skip(1).copied().collect() };
    swapped
        || (!swap_only
            && (left == right
                || skip(left) == skip(right)
                || skip(left) == right
                || left == skip(right)))
}

struct Field {
    text: Text,
    weight: f64,
    whole_words: bool,
    keyword: bool,
    context: bool,
    mid_word: bool,
}

impl Field {
    fn new(text: &str, weight: f64) -> Self {
        Self {
            text: Text::new(text),
            weight,
            whole_words: false,
            keyword: false,
            context: false,
            mid_word: false,
        }
    }
}

/// A folded query. One in double quotes asks for its words together, as typed.
#[derive(Clone)]
pub struct Query {
    words: Vec<Vec<char>>,
    exact: bool,
}

impl Query {
    pub fn new(query: &str) -> Self {
        let trimmed = query.trim();
        let quote = |ch: Option<char>| matches!(ch, Some('"' | '“' | '”'));
        let exact = trimmed.chars().count() > 2
            && quote(trimmed.chars().next())
            && quote(trimmed.chars().next_back());
        Self::folded(
            &characters(super::words(query))
                .into_iter()
                .map(fold)
                .collect::<String>(),
            exact,
        )
    }

    fn folded(text: &str, exact: bool) -> Self {
        Self {
            words: text
                .split_whitespace()
                .map(|word| word.chars().collect())
                .collect(),
            exact,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    fn phrase(&self) -> String {
        let words: Vec<String> = self
            .words
            .iter()
            .map(|word| word.iter().collect())
            .collect();
        words.join(" ")
    }

    // Drop pull request and worktree prefixes, which the thread fields do not hold.
    fn for_threads(&self) -> Self {
        let phrase = self.phrase();
        let mut text = phrase.as_str();
        for prefix in ["pr", "pull request", "pull"] {
            if let Some(rest) = text.strip_prefix(prefix) {
                let rest = rest.trim_start();
                if rest
                    .strip_prefix('#')
                    .unwrap_or(rest)
                    .starts_with(|ch: char| ch.is_ascii_digit())
                {
                    text = rest;
                    break;
                }
            }
        }
        text = strip_worktree(text.strip_prefix('#').unwrap_or(text).trim_start());
        let words: Vec<_> = text
            .split(' ')
            .map(|word| {
                word.strip_prefix("t3-")
                    .filter(|hex| (1..=8).contains(&hex.len()) && lower_hex(hex))
                    .unwrap_or(word)
            })
            .collect();
        Self::folded(&words.join(" "), self.exact)
    }
}

fn lower_hex(text: &str) -> bool {
    text.bytes()
        .all(|ch| matches!(ch, b'0'..=b'9' | b'a'..=b'f'))
}

fn strip_worktree(branch: &str) -> &str {
    ["t3code/", "t3/"]
        .iter()
        .find_map(|prefix| branch.strip_prefix(prefix))
        .filter(|rest| rest.starts_with(|ch: char| !ch.is_whitespace()))
        .or_else(|| {
            branch
                .strip_prefix("t3-")
                .filter(|hex| hex.len() == 8 && lower_hex(hex))
        })
        .unwrap_or(branch)
}

fn filler(word: &[char]) -> bool {
    FILLER
        .iter()
        .any(|filler| filler.chars().eq(word.iter().copied()))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Match {
    /// Match quality times use.
    pub score: f64,
    pub quality: f64,
    whole_words: bool,
    /// Every word matched at a word start, without a typo.
    strong: bool,
    title: bool,
    use_: f64,
}

fn match_fields(query: &Query, fields: &[Field], typos: bool) -> Option<Match> {
    if query.is_empty() {
        return None;
    }
    if query.exact {
        return match_phrase(query, fields);
    }
    let filler_optional = query.words.iter().any(|word| !filler(word));
    let (mut total, mut counted) = (0.0, 0.0);
    let (mut whole_words, mut strong, mut title) = (true, true, false);
    for word in &query.words {
        let mut best = 0.0_f64;
        let mut at_start = false;
        for (index, field) in fields.iter().enumerate() {
            let primary = index == 0;
            if field.text.text.is_empty() || (best >= field.weight && !primary && at_start) {
                continue;
            }
            let score = field
                .text
                .token(word, typos && !field.keyword, primary, field.mid_word);
            let least = if field.whole_words {
                WHOLE_WORD
            } else if field.keyword {
                0.7
            } else {
                0.0
            };
            if score == 0.0 || score < least {
                continue;
            }
            title |= primary;
            at_start |= score >= 0.7 && !field.context;
            best = best.max(score * field.weight);
        }
        if best == 0.0 {
            if filler_optional && filler(word) {
                continue;
            }
            return None;
        }
        strong &= at_start;
        total += best;
        counted += 1.0;
        whole_words &= if filler(word) {
            filler_optional
        } else {
            word.len() >= 3 && best >= WHOLE_WORD
        };
    }
    let mut quality = total / counted;
    if let Some(primary) = fields.first() {
        let phrase: Vec<char> = query.phrase().chars().collect();
        let text = &primary.text.text;
        if *text == phrase {
            quality += WHOLE_NAME - WHOLE_WORD;
        } else if query.words.len() > 1 && text.windows(phrase.len()).any(|part| part == phrase) {
            quality += 0.25;
        }
    }
    Some(Match {
        score: quality,
        quality,
        whole_words,
        strong,
        title,
        use_: 1.0,
    })
}

fn match_phrase(query: &Query, fields: &[Field]) -> Option<Match> {
    let mut best = 0.0_f64;
    let mut primary = None;
    for (index, field) in fields.iter().enumerate() {
        let Some(range) = field.text.phrase(&query.words) else {
            continue;
        };
        best = best.max(field.weight);
        if index == 0 {
            primary = Some(range);
        }
    }
    if best == 0.0 {
        return None;
    }
    let quality = best
        + match primary {
            Some((0, end)) if end == fields[0].text.text.len() => WHOLE_NAME - WHOLE_WORD,
            Some(_) if query.words.len() > 1 => 0.25,
            _ => 0.0,
        };
    Some(Match {
        score: quality,
        quality,
        whole_words: best >= WHOLE_WORD,
        strong: true,
        title: primary.is_some(),
        use_: 1.0,
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PullRequest {
    pub number: u64,
    pub title: Option<String>,
    /// `owner/repo#1` and URLs, matched only by the whole query.
    pub references: Vec<String>,
}

/// Server-stored open history, reduced to what ranking reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opens {
    pub score: f64,
    pub scored_ms: i64,
}

#[derive(Clone, Copy, Default)]
pub struct Use {
    pub activity_ms: Option<i64>,
    pub opens: Option<Opens>,
    pub untouched_automated: bool,
    pub settled: bool,
    pub pinned: bool,
}

impl Use {
    fn uncapped(self, now: i64) -> f64 {
        if self.untouched_automated {
            return 0.65;
        }
        let decay = |then: i64| (-(now.saturating_sub(then).max(0) as f64) / HALF_LIFE_MS).exp2();
        let opens = self
            .opens
            .map_or(0.0, |opens| opens.score * decay(opens.scored_ms));
        1.0 + self.activity_ms.map_or(0.0, decay)
            + 0.5 * (1.0 + opens).log2()
            + if self.pinned { 0.15 } else { 0.0 }
            - if self.settled { 0.15 } else { 0.0 }
    }

    pub fn boost(self, now: i64) -> f64 {
        self.uncapped(now).min(2.5)
    }
}

pub struct Subject<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub branch: Option<&'a str>,
    pub project: Option<&'a str>,
    /// Only set with two or more environments; it tells same-named threads apart.
    pub environment: Option<&'a str>,
    pub pull_requests: &'a [PullRequest],
    pub usage: Use,
}

struct Prepared<'a> {
    id: &'a str,
    pull_requests: &'a [PullRequest],
    usage: Use,
    fields: Vec<Field>,
    hints: Vec<Field>,
    project: Option<usize>,
    environment: Option<usize>,
}

impl<'a> Prepared<'a> {
    fn new(subject: Subject<'a>, hinted: bool) -> Self {
        let mut fields = vec![Field {
            mid_word: true,
            ..Field::new(subject.title, 1.0)
        }];
        for pr in subject.pull_requests {
            fields.push(Field::new(&format!("#{}", pr.number), 1.0));
            if let Some(title) = &pr.title {
                fields.push(Field::new(title, 0.5));
            }
        }
        let branch = subject.branch.map(strip_worktree);
        fields.extend(branch.map(|branch| Field::new(branch, 0.6)));
        for context in [subject.project, subject.environment].into_iter().flatten() {
            fields.push(Field {
                context: true,
                ..Field::new(context, 0.25)
            });
        }
        // Only several words can be spread over unrelated fields.
        let mut hints = Vec::new();
        let (mut project, mut environment) = (None, None);
        if hinted {
            hints.extend(subject.pull_requests.iter().map(|pr| {
                let title = pr.title.as_deref().unwrap_or_default();
                Field::new(format!("#{} {title}", pr.number).trim_end(), 1.0)
            }));
            hints.extend(branch.map(|branch| Field::new(branch, 1.0)));
            for (label, slot) in [
                (subject.project, &mut project),
                (subject.environment, &mut environment),
            ] {
                if let Some(label) = label {
                    *slot = Some(hints.len());
                    hints.push(Field::new(label, 1.0));
                }
            }
        }
        Self {
            id: subject.id,
            pull_requests: subject.pull_requests,
            usage: subject.usage,
            fields,
            hints,
            project,
            environment,
        }
    }

    // Several words that no one field explains matched by coincidence.
    fn explained(&self, query: &Query, typos: bool) -> bool {
        let holds = |hint: &Field, query: &Query| {
            match_fields(query, std::slice::from_ref(hint), typos).is_some_and(|hit| hit.title)
        };
        let any = |query: &Query| self.hints.iter().any(|hint| holds(hint, query));
        if any(query) {
            return true;
        }
        let optional = query.words.iter().any(|word| !filler(word));
        let (mut words, mut in_project) = (0, false);
        let mut rest = Vec::new();
        for word in query
            .words
            .iter()
            .filter(|word| !(optional && filler(word)))
        {
            words += 1;
            let one = Query {
                words: vec![word.clone()],
                exact: false,
            };
            if self.project.is_some_and(|at| holds(&self.hints[at], &one)) {
                in_project = true;
            } else if !self
                .environment
                .is_some_and(|at| holds(&self.hints[at], &one))
            {
                rest.push(word.clone());
            }
        }
        if rest.len() == words {
            false
        } else if rest.is_empty() {
            in_project
        } else {
            any(&Query {
                words: rest,
                exact: false,
            })
        }
    }

    // IDs and links hold many words, so only a long part of one counts.
    fn reference(&self, query: &str) -> bool {
        if query.chars().count() < 8 {
            return false;
        }
        let anywhere = query.chars().any(char::is_numeric);
        // A number is never cut short: ".../pull/2288" is not pull request 22889.
        let uncut = |rest: &str| !rest.starts_with(char::is_numeric);
        let matches = |reference: &str| {
            let reference = reference.to_lowercase();
            if !anywhere {
                return reference.starts_with(query);
            }
            reference
                .find(query)
                .is_some_and(|at| uncut(&reference[at + query.len()..]))
                || (!reference.is_empty() && query.strip_prefix(&reference).is_some_and(uncut))
        };
        matches(self.id)
            || self
                .pull_requests
                .iter()
                .any(|pr| pr.references.iter().any(|reference| matches(reference)))
    }

    fn score(&self, query: &ThreadQuery, now: i64, typos: bool) -> Option<Match> {
        let mut hit = match match_fields(&query.fields, &self.fields, typos) {
            Some(hit) => {
                if !hit.title && query.spread() && !self.explained(&query.fields, typos) {
                    return None;
                }
                hit
            }
            None if self.reference(&query.whole) => Match {
                score: 0.6,
                quality: 0.6,
                whole_words: false,
                strong: true,
                title: false,
                use_: 1.0,
            },
            None => return None,
        };
        hit.use_ = self.usage.uncapped(now);
        hit.score = hit.quality * hit.use_.min(2.5);
        Some(hit)
    }
}

struct ThreadQuery {
    whole: String,
    fields: Query,
}

impl ThreadQuery {
    fn new(query: &Query) -> Self {
        Self {
            whole: query.phrase(),
            fields: query.for_threads(),
        }
    }

    fn spread(&self) -> bool {
        self.fields.words.len() > 1
    }
}

fn class(quality: f64) -> u8 {
    match quality {
        q if q >= WHOLE_NAME => 3,
        q if q >= 0.7 => 2,
        q if q >= 0.4 => 1,
        _ => 0,
    }
}

impl Match {
    fn order(&self, other: &Self) -> Ordering {
        class(other.quality)
            .cmp(&class(self.quality))
            .then_with(|| other.whole_words.cmp(&self.whole_words))
            .then_with(|| other.score.total_cmp(&self.score))
            .then_with(|| other.use_.total_cmp(&self.use_))
    }
}

// Typos add noise beside real matches, so they count only when nothing matches a word start.
fn best_pass<T>(items: &[T], score: impl Fn(&T, bool) -> Option<Match>) -> Vec<Option<Match>> {
    let pass =
        |typos| -> Vec<Option<Match>> { items.iter().map(|item| score(item, typos)).collect() };
    let exact = pass(false);
    if exact.iter().flatten().any(|hit| hit.strong) {
        exact
    } else {
        pass(true)
    }
}

/// Each thread's match in input order, `None` when it does not match.
pub fn match_threads<'a>(
    subjects: impl IntoIterator<Item = Subject<'a>>,
    query: &Query,
    now: i64,
) -> Vec<Option<Match>> {
    let query = ThreadQuery::new(query);
    let subjects: Vec<_> = subjects
        .into_iter()
        .map(|subject| Prepared::new(subject, query.spread()))
        .collect();
    best_pass(&subjects, |subject, typos| {
        subject.score(&query, now, typos)
    })
}

/// The matching items, best first.
pub fn order<T>(items: impl IntoIterator<Item = (T, Option<Match>)>) -> Vec<T> {
    let mut found: Vec<_> = items
        .into_iter()
        .filter_map(|(item, hit)| Some((item, hit?)))
        .collect();
    found.sort_by(|(_, a), (_, b)| a.order(b));
    found.into_iter().map(|(item, _)| item).collect()
}

/// Whether each item matches by its name (the first term) or its hidden keywords.
pub fn match_terms(items: &[Vec<String>], query: &Query) -> Vec<bool> {
    let meaningful = Query {
        words: query
            .words
            .iter()
            .filter(|word| !filler(word))
            .cloned()
            .collect(),
        exact: false,
    };
    let words = if meaningful.is_empty() {
        query
    } else {
        &meaningful
    };
    // Below four characters keyword prefixes match too much: "co" would list most settings.
    let short = words.phrase().chars().count() < 4;
    let items: Vec<Vec<Field>> = items
        .iter()
        .map(|terms| {
            terms
                .iter()
                .enumerate()
                .map(|(index, term)| match index {
                    0 => Field::new(term, 1.0),
                    _ => Field {
                        whole_words: short,
                        keyword: true,
                        ..Field::new(term, if short { 0.8 } else { 0.6 })
                    },
                })
                .collect()
        })
        .collect();
    best_pass(&items, |fields, typos| match_fields(query, fields, typos))
        .iter()
        .map(Option::is_some)
        .collect()
}

/// A project's folder without the home directory every project on a machine shares.
pub fn project_path(root: &str) -> String {
    let path = root.replace('\\', "/");
    let path = path.trim_end_matches('/');
    let path = match path.as_bytes() {
        [drive, b':', ..] if drive.is_ascii_alphabetic() => &path[2..],
        _ => path,
    };
    let parts: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    let at = |index: usize| parts.get(index).map(|part| part.to_lowercase());
    let skip = match (at(0).as_deref(), at(1).as_deref(), at(2).as_deref()) {
        (Some("users" | "home"), ..) => 2,
        (Some("root"), ..) => 1,
        (Some("var"), Some("home"), _) => 3,
        (Some("mnt"), Some(drive), Some("users")) if drive.len() == 1 => 4,
        _ => 0,
    };
    parts.get(skip..).unwrap_or_default().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;

    fn subject<'a>(title: &'a str) -> Subject<'a> {
        Subject {
            id: "",
            title,
            branch: None,
            project: None,
            environment: None,
            pull_requests: &[],
            usage: Use::default(),
        }
    }

    fn rank<'a>(titles: &[&'a str], query: &str) -> Vec<&'a str> {
        let hits = match_threads(titles.iter().map(|t| subject(t)), &Query::new(query), 0);
        order(titles.iter().copied().zip(hits))
    }

    #[test]
    fn titles_rank_as_in_the_shared_client() {
        for (query, titles, expected) in [
            (
                "auth",
                &["authentication", "oauth tokens", "auth"][..],
                &["auth", "authentication", "oauth tokens"][..],
            ),
            ("ui", &["Build", "UI polish", "Quick fix"], &["UI polish"]),
            ("ci", &["Decision log"], &[]),
            ("railwya", &["Railway deploy"], &["Railway deploy"]),
            ("trim mpc", &["Trim MCP output"], &["Trim MCP output"]),
            ("githbu", &["GitHub login"], &["GitHub login"]),
            ("srv", &["Server crash"], &["Server crash"]),
            ("ing", &["Nightly build"], &[]),
            ("cron", &["Config cleanup"], &[]),
            ("enter", &["external links"], &["external links"]),
            (
                "fix the sidebar",
                &["Fix sidebar lag"],
                &["Fix sidebar lag"],
            ),
            ("dont", &["Don’t reload"], &["Don’t reload"]),
            ("don't", &["Don’t reload"], &["Don’t reload"]),
            (
                "vscodesettings",
                &["VS Code's settings"],
                &["VS Code's settings"],
            ),
            ("fsl", &["fix sidebar lag"], &[]),
            (
                "\"sidebar lag\"",
                &["lag in sidebar", "Fix sidebar  lag"],
                &["Fix sidebar  lag"],
            ),
            ("搜索", &["修复搜索"], &["修复搜索"]),
            (
                "resume",
                &["re\u{301}sume\u{301} upload"],
                &["re\u{301}sume\u{301} upload"],
            ),
            ("idebar", &["Sidebar"], &["Sidebar"]),
            (
                "ts",
                &["parser.tsx", "index.ts"],
                &["index.ts", "parser.tsx"],
            ),
        ] {
            assert_eq!(rank(titles, query), expected, "{query}");
        }
    }

    #[test]
    fn numbers_branches_projects_and_links_find_their_thread() {
        let prs = [PullRequest {
            number: 22889,
            title: Some("perf: trim MCP payloads".into()),
            references: vec![
                "acme/t3code#22889".into(),
                "https://github.com/acme/t3code/pull/22889".into(),
            ],
        }];
        let thread = || Subject {
            id: "5fe6f59c-0000-4000-8000-000000000000",
            branch: Some("t3/models"),
            project: Some("lakebed"),
            environment: Some("beebox"),
            pull_requests: &prs,
            ..subject("Slow list")
        };
        for (query, found) in [
            ("#22889", true),
            ("pr 22889", true),
            ("\"pr 22889\"", true),
            ("22189", false),
            ("trim mcp", true),
            ("t3/models", true),
            ("lakebed perf", true),
            ("lakebed beebox", true),
            ("models trim", false),
            ("5fe6f59c", true),
            ("acme/t3code#22889", true),
            ("https://github.com/acme/t3code/pull/22889/files", true),
            ("https://github.com/acme/t3code/pull/2288", false),
            ("github.com", false),
        ] {
            let hit = match_threads([thread()], &Query::new(query), 0)[0];
            assert_eq!(hit.is_some(), found, "{query}");
        }
    }

    #[test]
    fn use_orders_equal_matches_without_lifting_weaker_ones() {
        let used = |activity_ms, settled, pinned, untouched_automated| Use {
            activity_ms: Some(activity_ms),
            settled,
            pinned,
            untouched_automated,
            opens: None,
        };
        let now = 100 * DAY;
        let rows = [
            ("automated", "Triage issues", used(now, false, false, true)),
            ("settled", "Triage issues", used(now, true, false, false)),
            ("active", "Triage issues", used(now, false, false, false)),
            ("pinned", "Triage issues", used(now, false, true, false)),
            ("prefix", "Triaged", used(now, false, true, false)),
        ];
        let hits = match_threads(
            rows.iter().map(|(_, title, usage)| Subject {
                usage: *usage,
                ..subject(title)
            }),
            &Query::new("triage"),
            now,
        );
        let ranked = order(rows.iter().map(|row| row.0).zip(hits));
        assert_eq!(
            ranked,
            ["pinned", "active", "settled", "automated", "prefix"]
        );
    }
}
