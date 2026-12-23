use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Hunk,
    Context,
    Added,
    Deleted,
}

#[derive(PartialEq, Eq, Debug)]
pub struct Line {
    pub kind: Kind,
    pub number: Option<u32>,
    pub text: String,
    /// The words that differ from the line this one replaces.
    pub changed: Vec<Range<usize>>,
}

impl Line {
    pub fn new(kind: Kind, number: Option<u32>, text: &str) -> Self {
        let (text, changed) = (text.to_owned(), vec![]);
        Self {
            kind,
            number,
            text,
            changed,
        }
    }
}

pub fn numbered(text: &str) -> Vec<Line> {
    (1..)
        .zip(text.split('\n'))
        .map(|(number, text)| Line::new(Kind::Context, Some(number), text))
        .collect()
}

/// The lines of a patch, or of a part of one that lost its hunk header.
pub fn diff(patch: &str) -> Option<Vec<Line>> {
    let patch = patch.trim_end_matches(['\n', '\r']);
    let lines = if patch.lines().any(|line| hunk(line).is_some()) {
        compare(hunks(patch))
    } else {
        let lines = patch.lines().map(|line| {
            let header = line.starts_with("--- ") || line.starts_with("+++ ");
            changed(line)
                .filter(|_| !header)
                .map(|(kind, text)| Line::new(kind, None, text))
        });
        lines.collect::<Option<Vec<_>>>()?
    };
    Some(lines).filter(|lines| !lines.is_empty())
}

pub fn changed(line: &str) -> Option<(Kind, &str)> {
    let kind = match line.chars().next()? {
        ' ' => Kind::Context,
        '+' => Kind::Added,
        '-' => Kind::Deleted,
        _ => return None,
    };
    Some((kind, &line[1..]))
}

pub fn hunk(line: &str) -> Option<[(u32, u32); 2]> {
    let (old, rest) = line.strip_prefix("@@ -")?.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let side = |text: &str| {
        let (start, count) = text.split_once(',').unwrap_or((text, "1"));
        Some((start.parse().ok()?, count.parse().ok()?))
    };
    Some([side(old)?, side(new)?])
}

fn hunks(patch: &str) -> Vec<Line> {
    let mut lines = vec![];
    let mut sides = [(0, 0); 2];
    for text in patch.lines() {
        if let Some(next) = hunk(text) {
            sides = next;
            lines.push(Line::new(Kind::Hunk, None, text));
            continue;
        }
        let [(old, old_left), (new, new_left)] = &mut sides;
        if *old_left == 0 && *new_left == 0 {
            continue;
        }
        let Some((kind, text)) = changed(if text.is_empty() { " " } else { text }) else {
            continue;
        };
        let number = if kind == Kind::Deleted { *old } else { *new };
        if kind != Kind::Added {
            (*old, *old_left) = (*old + 1, old_left.saturating_sub(1));
        }
        if kind != Kind::Deleted {
            (*new, *new_left) = (*new + 1, new_left.saturating_sub(1));
        }
        lines.push(Line::new(kind, Some(number), text));
    }
    lines
}

/// Puts every deleted line before the added line most like it, and marks what changed.
pub fn compare(lines: Vec<Line>) -> Vec<Line> {
    let mut out = Vec::with_capacity(lines.len());
    let mut block = [vec![], vec![]];
    let mut budget = MOST_MARKED;
    for line in lines {
        match line.kind {
            Kind::Deleted => block[0].push(line),
            Kind::Added => block[1].push(line),
            _ => {
                pair(&mut block, &mut out, &mut budget);
                out.push(line);
            }
        }
    }
    pair(&mut block, &mut out, &mut budget);
    out
}

fn pair([deleted, added]: &mut [Vec<Line>; 2], out: &mut Vec<Line>, budget: &mut usize) {
    let pairs = deleted.len().min(added.len());
    let skip = offset(deleted, added);
    let longer = if added.len() > deleted.len() {
        &mut *added
    } else {
        &mut *deleted
    };
    out.extend(longer.drain(..skip));
    let mut before: Vec<_> = deleted.drain(..pairs).collect();
    let mut after: Vec<_> = added.drain(..pairs).collect();
    for (old, new) in before.iter_mut().zip(&mut after).take(*budget) {
        [old.changed, new.changed] = words(&old.text, &new.text);
    }
    *budget = budget.saturating_sub(pairs);
    out.append(&mut before);
    if skip == 0 {
        out.append(deleted);
    }
    out.append(&mut after);
    out.append(deleted);
    out.append(added);
}

const MOST_COMPARISONS: usize = 4096;
const MOST_MARKED: usize = 1000;

fn offset(deleted: &[Line], added: &[Line]) -> usize {
    let pairs = deleted.len().min(added.len());
    let surplus = deleted.len().abs_diff(added.len());
    if pairs == 0 || surplus == 0 || pairs * (surplus + 1) > MOST_COMPARISONS {
        return 0;
    }
    let ink = |lines: &[Line]| {
        let line = |line: &Line| line.text.split_whitespace().flat_map(str::chars).collect();
        lines.iter().map(line).collect::<Vec<Vec<char>>>()
    };
    let (deleted, added) = (ink(deleted), ink(added));
    let (short, long) = if added.len() > deleted.len() {
        (deleted, added)
    } else {
        (added, deleted)
    };
    let score = |offset: usize| -> f32 {
        let pairs = short.iter().zip(&long[offset..]);
        pairs.map(|(a, b)| similarity(a, b)).sum()
    };
    let mut best = (0, score(0) + pairs as f32 * 0.5);
    for offset in 1..=surplus {
        let score = score(offset);
        if score > best.1 {
            best = (offset, score);
        }
    }
    best.0
}

fn similarity(a: &[char], b: &[char]) -> f32 {
    if a == b {
        return 1.;
    }
    let shortest = a.len().min(b.len());
    let same = |(a, b): &(&char, &char)| a == b;
    let prefix = a.iter().zip(b).take_while(same).count();
    let ends = a.iter().rev().zip(b.iter().rev());
    let suffix = ends.take(shortest - prefix).take_while(same).count();
    (prefix + suffix) as f32 / a.len().max(b.len()) as f32
}

fn tokens(text: &str) -> Vec<Range<usize>> {
    let class = |c: char| match c {
        _ if c.is_alphanumeric() || c == '_' => 0,
        _ if c.is_whitespace() => 1,
        _ => 2,
    };
    let mut out: Vec<Range<usize>> = vec![];
    let mut last = 2;
    for (at, c) in text.char_indices() {
        let now = class(c);
        let end = at + c.len_utf8();
        match out.last_mut().filter(|_| now == last && now != 2) {
            Some(token) => token.end = end,
            None => out.push(at..end),
        }
        last = now;
    }
    out
}

const LONGEST: usize = 1000;
const MOST_RANGES: usize = 4;
const MOST_CHANGED: f32 = 0.45;

fn words(old: &str, new: &str) -> [Vec<Range<usize>>; 2] {
    if old.len().max(new.len()) > LONGEST {
        return Default::default();
    }
    let (a, b) = (tokens(old), tokens(new));
    let wide = b.len() + 1;
    let mut common = vec![0u16; (a.len() + 1) * wide];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i * wide + j] = if old[a[i].clone()] == new[b[j].clone()] {
                common[(i + 1) * wide + j + 1] + 1
            } else {
                common[(i + 1) * wide + j].max(common[i * wide + j + 1])
            };
        }
    }
    let (mut before, mut after) = (vec![], vec![]);
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        let same = i < a.len() && j < b.len() && old[a[i].clone()] == new[b[j].clone()];
        if same {
            (i, j) = (i + 1, j + 1);
        } else if j == b.len()
            || (i < a.len() && common[(i + 1) * wide + j] >= common[i * wide + j + 1])
        {
            before.push(a[i].clone());
            i += 1;
        } else {
            after.push(b[j].clone());
            j += 1;
        }
    }
    [readable(old, before), readable(new, after)]
}

/// Leaves out ranges that would mark most of the line, or only its spaces.
fn readable(text: &str, ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut joined: Vec<Range<usize>> = vec![];
    for range in ranges {
        match joined.last_mut() {
            Some(last) if text[last.end..range.start].chars().count() <= 1 => last.end = range.end,
            _ => joined.push(range),
        }
    }
    joined.retain_mut(|range| {
        let word = &text[range.clone()];
        range.start += word.len() - word.trim_start().len();
        range.end -= word.len() - word.trim_end().len();
        range.start < range.end
    });
    let ink = |text: &str| text.chars().filter(|c| !c.is_whitespace()).count() as f32;
    let marked: f32 = joined.iter().map(|range| ink(&text[range.clone()])).sum();
    if joined.len() > MOST_RANGES || marked > ink(text) * MOST_CHANGED {
        joined.clear();
    }
    joined
}

#[cfg(test)]
#[test]
fn patches_become_numbered_lines_with_their_changed_words() {
    let patch = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -3,3 +3,3 @@ fn main\n one\n-fs::read(path).unwrap()\n+fs::read(path)\n\n";
    let lines = diff(patch).unwrap();
    let shown: Vec<_> = lines
        .iter()
        .map(|line| (line.kind, line.number, line.text.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (Kind::Hunk, None, "@@ -3,3 +3,3 @@ fn main"),
            (Kind::Context, Some(3), "one"),
            (Kind::Deleted, Some(4), "fs::read(path).unwrap()"),
            (Kind::Added, Some(4), "fs::read(path)"),
        ]
    );
    let marked = lines[2].changed.iter();
    let marked: Vec<_> = marked.map(|r| &lines[2].text[r.clone()]).collect();
    assert_eq!(marked, [".unwrap()"]);
    let shifted = diff("@@ -1,2 +1,3 @@\n-fn load() {\n-    read().unwrap()\n+/// Loads.\n+fn load() -> R {\n+    read()\n").unwrap();
    let order: Vec<_> = shifted
        .iter()
        .map(|line| (line.kind, line.number))
        .collect();
    assert_eq!(
        order,
        [
            (Kind::Hunk, None),
            (Kind::Added, Some(1)),
            (Kind::Deleted, Some(1)),
            (Kind::Deleted, Some(2)),
            (Kind::Added, Some(2)),
            (Kind::Added, Some(3)),
        ]
    );
    assert_eq!(diff("+a\n b").unwrap()[0].number, None);
    assert_eq!(diff("let a = 1;"), None);
    assert_eq!(diff(""), None);
}
