//! What a reply sounds like, with the rules of `packages/shared/src/readAloud.ts`, and where each
//! spoken character is shown.
use super::{Badge, Block, Content, Text, links};
use regex::Regex;
use std::{collections::HashMap, ops::Range, rc::Rc, sync::LazyLock};

// Longer lead-ins delay the word picked by more speech than they are worth.
const MAX_LEAD_IN: usize = 400;
// A host and one short path segment, such as `t3.codes/docs`, is read whole.
const SHORT_URL: usize = 32;
const PAUSES: &str = ",.;:!?…";

static HTML: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:<!--(?s:.*?)-->|</?[A-Za-z][^<>]*>)").unwrap());
static HTML_BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^</?br[\s/>]").unwrap());
static NOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[\^[^\]\s]+\]:?").unwrap());
static LINES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.*) · L(\d+)(?:–(\d+)|:C\d+)?$").unwrap());
static WEB_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^https?://(?:[^@/?#]*@)?(\[[0-9a-f.]*:[0-9a-f:.]*\]|[^/?#:\[\]]+)(?::\d*)?(/[^?#]*)?([?#].*)?$",
    )
    .unwrap()
});

/// Where a spoken character is shown: a text of the reply, and its bytes there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) struct Place {
    pub seat: u32,
    pub start: u32,
    pub end: u32,
}

/// The block and the word being read, for the texts that show them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) struct Lit {
    pub first: (u32, u32),
    pub last: (u32, u32),
    pub word: Option<Place>,
}

type Said = Vec<(char, Option<Place>)>;

/// One sentence per line, addressed by character. Engines count UTF-16 units; see [`Speech::wide`].
#[derive(Default)]
pub(in crate::app) struct Speech {
    chars: Vec<char>,
    places: Vec<Option<Place>>,
    units: Vec<u32>,
    blocks: Vec<Range<usize>>,
}

/// Numbers the texts of a reply in reading order.
pub(super) fn seat(blocks: &mut [Block], next: &mut u32) {
    for block in blocks {
        match &mut block.content {
            Content::Prose(text, _) => text.seat = take(next),
            Content::Table(rows, _) => rows
                .iter_mut()
                .flatten()
                .for_each(|text| text.seat = take(next)),
            Content::Code(fence) => fence.seat = take(next),
            Content::Fold(fold) => {
                if let Some(body) = Rc::get_mut(fold.body_mut()) {
                    seat(body, next);
                }
            }
            _ => {}
        }
    }
}

fn take(next: &mut u32) -> u32 {
    *next += 1;
    *next
}

/// The formulas of a reply, whose words an environment knows.
pub(in crate::app) fn formulas(blocks: &[Block]) -> Vec<(String, bool)> {
    let mut found = Vec::new();
    for block in blocks {
        let mut add = |text: &Text| {
            found.extend(text.equations.iter().map(|(_, eq)| eq.source()));
        };
        match &block.content {
            Content::Prose(text, _) => add(text),
            Content::Table(rows, _) => rows.iter().flatten().for_each(add),
            Content::Fold(fold) => found.extend(formulas(fold.body())),
            _ => {}
        }
    }
    found
}

fn silent(text: &str) -> Said {
    text.chars().map(|c| (c, None)).collect()
}

fn over(text: &str, place: Place) -> Said {
    text.chars().map(|c| (c, Some(place))).collect()
}

/// Words put in for something the reply shows otherwise, set apart by spaces it does not have.
fn padded(said: Said) -> Said {
    let mut out = silent(" ");
    out.extend(said);
    out.push((' ', None));
    out
}

// Apple's names for the key symbols in shortcuts such as ⌘K or ⌥⇧↓.
fn key_name(key: char) -> Option<&'static str> {
    Some(match key {
        '⌘' => "Command",
        '⌥' => "Option",
        '⇧' => "Shift",
        '⌃' => "Control",
        '⎋' => "Escape",
        '⏎' | '↵' | '↩' => "Return",
        '⌤' => "Enter",
        '⌫' => "Delete",
        '⌦' => "Forward Delete",
        '⇥' => "Tab",
        '⇪' => "Caps Lock",
        '⇞' => "Page Up",
        '⇟' => "Page Down",
        _ => return None,
    })
}

fn arrow_name(key: char) -> Option<&'static str> {
    Some(match key {
        '↑' => "Up",
        '↓' => "Down",
        '←' => "Left",
        '→' => "Right",
        _ => return None,
    })
}

/// The key names at the start of `text`, and the bytes they were shown in.
fn keys(text: &str) -> Option<(String, usize)> {
    let modifier = |c: char| matches!(c, '⌘' | '⌥' | '⇧' | '⌃');
    let mut names = Vec::new();
    let mut size = 0;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.peek().copied().filter(|c| modifier(*c)) {
        names.push(key_name(c)?);
        size += c.len_utf8();
        chars.next();
    }
    let next = chars.next();
    // An arrow is a key only after a modifier; elsewhere, as in "a → b", the voice reads it.
    if names.is_empty() {
        let key = next?;
        if key == '↩' && chars.peek() == Some(&'\u{fe0f}') {
            return None;
        }
        return Some((key_name(key)?.to_owned(), key.len_utf8()));
    }
    if let Some((arrow, name)) = next.and_then(|c| Some((c, arrow_name(c)?))) {
        names.push(name);
        size += arrow.len_utf8();
    }
    Some((names.join(" "), size))
}

/// A file as it is said: its name, then the lines its chip shows.
fn file_words(label: &str) -> String {
    let Some(found) = LINES.captures(label) else {
        return label.to_owned();
    };
    let group = |n| found.get(n).map(|m| m.as_str());
    let name = group(1).unwrap_or(label);
    match (group(2), group(3)) {
        (Some(from), Some(to)) => format!("{name} lines {from} to {to}"),
        (Some(line), None) => format!("{name} line {line}"),
        _ => name.to_owned(),
    }
}

/// A bare web address as words: a place on a code host, a short address, or else its host.
fn url_words(href: &str) -> String {
    let Some(found) = WEB_URL.captures(href) else {
        return href.to_owned();
    };
    let group = |n| found.get(n).map_or("", |m| m.as_str());
    let host = group(1).to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path: Vec<_> = group(2)
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if let Some(place) = code_place(host, &path) {
        return place;
    }
    match path.as_slice() {
        [segment]
            if found.get(3).is_none()
                && host.chars().count() + 1 + segment.chars().count() <= SHORT_URL =>
        {
            format!("{host}/{}", links::decode(segment))
        }
        _ => host.to_owned(),
    }
}

fn code_place(host: &str, path: &[&str]) -> Option<String> {
    let gitlab = host == "gitlab.com";
    if path.is_empty() || !gitlab && host != "github.com" {
        return None;
    }
    // GitLab nests groups, and puts `-` between a project and its pages.
    let dash = path.iter().position(|part| gitlab && *part == "-");
    let (project, page) = match dash.filter(|at| *at > 0) {
        Some(at) => (path.get(..at)?, path.get(at + 1..).unwrap_or_default()),
        None if gitlab => (path, [].as_slice()),
        None => path.split_at(path.len().min(2)),
    };
    let repo = project.last()?;
    let id = page.get(1);
    Some(match (page.first().copied(), id) {
        (Some("pull"), Some(id)) => format!("{repo} pull request {id}"),
        (Some("merge_requests"), Some(id)) => format!("{repo} merge request {id}"),
        (Some("issues"), Some(id)) => format!("{repo} issue {id}"),
        (Some("commit"), Some(id)) => {
            format!("{repo} commit {}", id.chars().take(7).collect::<String>())
        }
        (Some("blob"), Some(_)) if page.len() > 2 => {
            format!("{} in {repo}", links::decode(page.last()?))
        }
        _ => format!("{repo} on {}", if gitlab { "GitLab" } else { "GitHub" }),
    })
}

fn say(text: &Text, math: &HashMap<String, String>) -> Said {
    let place = |range: &Range<usize>| Place {
        seat: text.seat,
        start: range.start as u32,
        end: range.end as u32,
    };
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(rest) = text.body.get(at..).filter(|rest| !rest.is_empty()) {
        let equation = text.equations.iter().find(|(range, _)| range.start == at);
        if let Some((range, eq)) = equation.filter(|(range, _)| range.end > at) {
            let (tex, _) = eq.source();
            let words = math.get(&tex).unwrap_or(&tex);
            out.extend(padded(over(words, place(range))));
            at = range.end;
            continue;
        }
        let file = text.marks.iter().find(|(range, badge)| {
            range.start == at && range.end > at && matches!(badge, Badge::File(_))
        });
        if let Some((range, _)) = file {
            let label = text.body.get(range.clone()).unwrap_or_default();
            out.extend(over(&file_words(label), place(range)));
            at = range.end;
            continue;
        }
        let bare = text.links.iter().find(|(range, href)| {
            let label = text.body.get(range.clone()).unwrap_or_default();
            range.start == at
                && range.end > at
                && WEB_URL.is_match(href)
                && (label == href
                    || href.strip_prefix("https://") == Some(label)
                    || href.strip_prefix("http://") == Some(label))
        });
        if let Some((range, href)) = bare {
            out.extend(padded(over(&url_words(href), place(range))));
            at = range.end;
            continue;
        }
        let code = text
            .spans
            .iter()
            .any(|(range, style)| style.code && range.contains(&at));
        let hidden = (!code)
            .then(|| HTML.find(rest).or_else(|| NOTE.find(rest)))
            .flatten();
        if let Some(tag) = hidden {
            if HTML_BREAK.is_match(tag.as_str()) {
                out.push(('\n', None));
            }
            at += tag.end();
            continue;
        }
        if let Some((names, size)) = keys(rest) {
            out.extend(padded(over(&names, place(&(at..at + size)))));
            at += size;
            continue;
        }
        let Some(c) = rest.chars().next() else { break };
        let end = at + c.len_utf8();
        out.push((c, Some(place(&(at..end)))));
        at = end;
    }
    out
}

fn trim(said: &[(char, Option<Place>)]) -> &[(char, Option<Place>)] {
    let start = said.iter().position(|(c, _)| !c.is_whitespace());
    let end = said.iter().rposition(|(c, _)| !c.is_whitespace());
    start
        .zip(end)
        .and_then(|(start, end)| said.get(start..=end))
        .unwrap_or_default()
}

fn closing(chars: &[char], mut at: usize) -> usize {
    let skip = |at: &mut usize, marks: &str| {
        while chars.get(*at).is_some_and(|c| marks.contains(*c)) {
            *at += 1;
        }
    };
    skip(&mut at, "\"'”’“)]）」』");
    let mut quote = at;
    skip(&mut quote, " \u{a0}\u{202f}");
    if chars.get(quote) == Some(&'»') {
        at = quote + 1;
        skip(&mut at, "\"'”’)]");
    }
    at
}

/// The end of the sentence whose last mark is at `at`, and whether a space must follow it.
fn sentence_end(chars: &[char], at: usize) -> Option<(usize, bool)> {
    match chars.get(at)? {
        '.' | '!' | '?' | '۔' | '।' | '॥' => Some((closing(chars, at + 1), true)),
        '؟' => Some((closing(chars, at + 1), false)),
        '。' | '！' | '？' => {
            // A second straight quote may open the next sentence.
            let mut end = at + 1;
            if chars.get(end).is_some_and(|c| "\"'”’）」』".contains(*c)) {
                end += 1;
            }
            while chars.get(end).is_some_and(|c| "”’）」』".contains(*c)) {
                end += 1;
            }
            Some((end, false))
        }
        _ => None,
    }
}

fn ends_sentence(line: &[char]) -> bool {
    (0..line.len()).rev().take(12).any(|at| {
        line.get(at)
            .is_some_and(|c| ".!?؟۔।॥…:;。！？：；".contains(*c))
            && closing(line, at + 1) == line.len()
    })
}

impl Speech {
    pub(in crate::app) fn new(
        blocks: &[Block],
        skip_code: bool,
        math: &HashMap<String, String>,
    ) -> Self {
        let mut speech = Self::default();
        speech.read(blocks, skip_code, math);
        let mut units = 0;
        speech.units = Vec::with_capacity(speech.chars.len() + 1);
        for c in &speech.chars {
            speech.units.push(units);
            units += c.len_utf16() as u32;
        }
        speech.units.push(units);
        speech
    }

    fn read(&mut self, blocks: &[Block], skip_code: bool, math: &HashMap<String, String>) {
        for block in blocks {
            match &block.content {
                Content::Prose(text, _) => self.speak(&say(text, math)),
                Content::Table(rows, _) => {
                    for row in rows {
                        let mut said = Said::new();
                        for cell in row {
                            let cell = say(cell, math);
                            let cell = trim(&cell);
                            if !cell.is_empty() && !said.is_empty() {
                                said.extend(silent(", "));
                            }
                            said.extend_from_slice(cell);
                        }
                        self.speak(&said);
                    }
                }
                // A diagram's source says nothing a listener can follow.
                Content::Code(fence) if !skip_code && fence.language != "mermaid" => {
                    let said = fence.source.char_indices().map(|(at, c)| {
                        let place = Place {
                            seat: fence.seat,
                            start: at as u32,
                            end: (at + c.len_utf8()) as u32,
                        };
                        (c, Some(place))
                    });
                    self.speak(&said.collect::<Said>());
                }
                Content::Fold(fold) => self.read(fold.body(), skip_code, math),
                _ => {}
            }
        }
    }

    fn speak(&mut self, said: &[(char, Option<Place>)]) {
        let mut start = None;
        for part in said.split(|(c, _)| *c == '\n') {
            let mut line = Said::new();
            for (i, &(c, place)) in part.iter().enumerate() {
                if c.is_whitespace() {
                    match line.last_mut() {
                        Some((' ', own)) => *own = place.or(*own),
                        _ => line.push((' ', place)),
                    }
                    continue;
                }
                // Words put in are padded with spaces; none goes before a comma. A space the
                // reply itself has before the mark stays.
                let alone = part.get(i + 1).is_none_or(|(c, _)| c.is_whitespace());
                let mut last = line.iter().rev();
                let pad = last.next() == Some(&(' ', None))
                    && !last.next().is_some_and(|(c, _)| PAUSES.contains(*c));
                if PAUSES.contains(c) && alone && pad {
                    line.pop();
                }
                line.push((c, place));
            }
            let line = trim(&line);
            if line.is_empty() {
                continue;
            }
            if !self.chars.is_empty() {
                self.push('\n', None);
            }
            start.get_or_insert(self.chars.len());
            for (c, place) in line {
                self.push(*c, *place);
            }
            let from = self.chars.len() - line.len();
            if !self.chars.get(from..).is_some_and(ends_sentence) {
                self.push('.', None);
            }
        }
        if let Some(start) = start {
            self.blocks.push(start..self.chars.len());
        }
    }

    fn push(&mut self, c: char, place: Option<Place>) {
        self.chars.push(c);
        self.places.push(place);
    }

    pub(in crate::app) fn text(&self, range: Range<usize>) -> String {
        self.chars.get(range).unwrap_or_default().iter().collect()
    }

    /// The UTF-16 units before a character.
    pub(in crate::app) fn wide(&self, at: usize) -> usize {
        self.units
            .get(at)
            .or(self.units.last())
            .copied()
            .unwrap_or(0) as usize
    }

    /// The character that holds a UTF-16 unit.
    pub(in crate::app) fn narrow(&self, unit: usize) -> usize {
        self.units
            .partition_point(|start| *start as usize <= unit)
            .saturating_sub(1)
            .min(self.chars.len())
    }

    /// Splits what follows `from` at sentence ends, in pieces of at most `limit` UTF-16 units.
    pub(in crate::app) fn pieces(&self, from: usize, limit: usize) -> Vec<Range<usize>> {
        let space = |at: usize| self.chars.get(at).is_some_and(|c| c.is_whitespace());
        let mut end = self.chars.len();
        while end > from && space(end - 1) {
            end -= 1;
        }
        let mut pieces = Vec::new();
        let mut start = from;
        loop {
            while start < end && space(start) {
                start += 1;
            }
            if start >= end {
                return pieces;
            }
            if self.wide(end) - self.wide(start) <= limit {
                pieces.push(start..end);
                return pieces;
            }
            let most = self.narrow(self.wide(start) + limit).max(start + 1);
            let cut = (start..most)
                .rev()
                .filter_map(|at| sentence_end(&self.chars, at))
                .find(|(cut, spaced)| *cut <= most && (!spaced || space(*cut)))
                .map(|(cut, _)| cut)
                .or_else(|| (start + 1..most).rev().find(|at| space(*at)))
                .unwrap_or(most);
            let mut stop = cut;
            while stop > start && space(stop - 1) {
                stop -= 1;
            }
            pieces.push(start..stop);
            start = cut;
        }
    }

    /// Where to start speech that should be heard from `at`: its sentence, so the voice reads the
    /// word in context, unless that runs too long before it.
    pub(in crate::app) fn sentence_start(&self, at: usize) -> usize {
        let before = self.chars.get(..at).unwrap_or(&self.chars);
        let space = |at: usize| before.get(at).is_some_and(|c| c.is_whitespace());
        let floor = at.saturating_sub(MAX_LEAD_IN + 64);
        let mut start = if floor == 0 { Some(0) } else { None };
        for i in floor..before.len() {
            if before.get(i) == Some(&'\n') {
                start = Some(i + 1);
            } else if let Some((mut end, spaced)) = sentence_end(before, i)
                && (!spaced || space(end))
            {
                while space(end) {
                    end += 1;
                }
                start = Some(end);
            }
        }
        start
            .filter(|start| at - (*start).min(at) <= MAX_LEAD_IN)
            .unwrap_or(at)
    }

    /// The word that holds `at`, or the next one.
    pub(in crate::app) fn word(&self, at: usize) -> Range<usize> {
        let space = |at: usize| self.chars.get(at).is_none_or(|c| c.is_whitespace());
        let size = self.chars.len();
        let mut at = at.min(size);
        while at < size && space(at) {
            at += 1;
        }
        let mut start = at;
        while start > 0 && !space(start - 1) {
            start -= 1;
        }
        // Words split after a Chinese, Japanese or Arabic sentence end, which no space may follow.
        let mut end = start;
        while end < size && !space(end) {
            end = match self.chars.get(end) {
                Some('。' | '！' | '？' | '؟') => {
                    let cut = sentence_end(&self.chars, end).map_or(end + 1, |(cut, _)| cut);
                    if cut > at {
                        return start..cut;
                    }
                    start = cut;
                    cut
                }
                _ => end + 1,
            };
        }
        start..end
    }

    /// The word shown at or after a byte of a text of the reply.
    pub(in crate::app) fn word_at(&self, seat: u32, byte: usize) -> Option<usize> {
        let at = self.places.iter().position(|place| {
            place.is_some_and(|place| (place.seat, place.end as usize) > (seat, byte))
        })?;
        Some(self.word(at).start)
    }

    pub(in crate::app) fn lit(&self, word: Range<usize>) -> Option<Lit> {
        let block = self
            .blocks
            .iter()
            .find(|block| block.contains(&word.start))?;
        let mut shown = self.places.get(block.clone())?.iter().flatten();
        let first = shown.next()?;
        let last = shown.next_back().unwrap_or(first);
        let mut parts = self.places.get(word)?.iter().flatten();
        let word = parts.next().map(|first| Place {
            end: parts
                .filter(|place| place.seat == first.seat)
                .fold(first.end, |end, place| end.max(place.end)),
            ..*first
        });
        Some(Lit {
            first: (first.seat, first.start),
            last: (last.seat, last.end),
            word,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech(markdown: &str, skip_code: bool) -> (Vec<Block>, Speech) {
        let mut blocks = super::super::fold::reply(markdown, true, 0);
        seat(&mut blocks, &mut 0);
        let speech = Speech::new(&blocks, skip_code, &HashMap::new());
        (blocks, speech)
    }

    fn said(markdown: &str) -> String {
        let (_, speech) = speech(markdown, true);
        speech.text(0..speech.chars.len())
    }

    #[test]
    fn a_reply_is_read_as_a_person_would_say_it() {
        assert_eq!(
            said("# Title\n\nOne **two**\nthree\n\n- first\n- second?\n\n```rs\nskip()\n```"),
            "Title.\nOne two.\nthree.\nfirst.\nsecond?"
        );
        assert_eq!(said("| a | b |\n|---|---|\n| 1 | |"), "a, b.\n1.");
        assert_eq!(
            said("Press ⌘⇧↓, then a → b<br>and <b>go</b>"),
            "Press Command Shift Down, then a → b.\nand go."
        );
        assert_eq!(
            said("See `src/app/main.rs:12-14` and <https://github.com/a/repo/pull/7>."),
            "See main.rs lines 12 to 14 and repo pull request 7."
        );
        assert_eq!(said("<https://www.example.com/a/b?c=1>"), "example.com.");
    }

    #[test]
    fn a_word_is_shown_where_the_reply_has_it() {
        let (blocks, speech) = speech("Héllo 👍 wörld\n\n- next `item`", true);
        let Some(Content::Prose(text, _)) = blocks.first().map(|b| &b.content) else {
            panic!("no text");
        };
        // The emoji is two units wide.
        let at = speech.narrow(9);
        let lit = speech.lit(speech.word(at)).expect("shown");
        let word = lit.word.expect("a word");
        assert_eq!(&text.body[word.start as usize..word.end as usize], "wörld");
        assert_eq!((lit.first, lit.last.0), ((text.seat, 0), text.seat));
        let next = speech.word_at(text.seat + 1, 5).expect("spoken");
        assert_eq!(speech.text(speech.word(next)), "item.");
    }

    #[test]
    fn long_speech_splits_and_resumes_at_sentences() {
        let (_, speech) = speech("One two. Three four! 你好。再见", true);
        let all: Vec<_> = speech
            .pieces(0, 12)
            .into_iter()
            .map(|piece| speech.text(piece))
            .collect();
        assert_eq!(all, ["One two.", "Three four!", "你好。再见."]);
        let four = speech.word_at(1, 15).expect("spoken");
        assert_eq!(speech.text(speech.word(four)), "four!");
        assert_eq!(speech.text(speech.sentence_start(four)..four), "Three ");
    }
}
