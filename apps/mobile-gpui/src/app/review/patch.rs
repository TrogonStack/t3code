use crate::app::context_sheet::code::{self, hunk};
use gpui::SharedString;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum Change {
    Same,
    Added,
    Deleted,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct Line {
    pub change: Change,
    pub old: Option<u32>,
    pub new: Option<u32>,
    /// Where the line sits in each version, also on the side that does not have it.
    at: [u32; 2],
    pub text: SharedString,
    /// The words that differ from the line this one replaces.
    pub changed: Vec<Range<usize>>,
}

impl Line {
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the file view makes its lines with it")
    )]
    pub fn plain(number: u32, text: &str) -> Self {
        Self {
            change: Change::Same,
            old: Some(number),
            new: Some(number),
            at: [number; 2],
            text: text.to_owned().into(),
            changed: vec![],
        }
    }

    pub fn number(&self) -> Option<u32> {
        self.new.or(self.old)
    }

    /// The text without the carriage return a CRLF file leaves at its end.
    pub fn shown(&self) -> &str {
        self.text.strip_suffix('\r').unwrap_or(&self.text)
    }

    fn marker(&self) -> char {
        match self.change {
            Change::Same => ' ',
            Change::Added => '+',
            Change::Deleted => '-',
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Kind {
    #[default]
    Edited,
    Renamed,
    RenamedEdited,
    New,
    Deleted,
}

impl Kind {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "change" => Self::Edited,
            "rename-pure" => Self::Renamed,
            "rename-changed" => Self::RenamedEdited,
            "new" => Self::New,
            "deleted" => Self::Deleted,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Hunk {
    /// The index of its first line in the file.
    pub first: usize,
    pub text: SharedString,
}

#[derive(Clone, Debug, Default)]
pub(super) struct File {
    pub path: String,
    pub previous: Option<String>,
    pub kind: Kind,
    pub added: u64,
    pub deleted: u64,
    pub lines: Arc<[Line]>,
    pub hunks: Vec<Hunk>,
    /// Whether the old and the new version end without a newline.
    pub unterminated: [bool; 2],
    pub notice: Option<&'static str>,
    /// The width of the longest line, in letters.
    pub columns: usize,
    /// Tells this content of the file from another one.
    pub mark: u64,
}

impl File {
    pub fn shown_name(&self) -> String {
        match &self.previous {
            Some(previous) => format!("{previous} -> {}", self.path),
            None => self.path.clone(),
        }
    }
}

#[derive(Debug, Default)]
pub(super) enum Parsed {
    #[default]
    Empty,
    Raw {
        text: String,
        reason: &'static str,
    },
    Files {
        files: Vec<File>,
        notice: Option<&'static str>,
    },
}

impl Parsed {
    pub fn files(&self) -> &[File] {
        match self {
            Self::Files { files, .. } => files,
            _ => &[],
        }
    }
}

/// One repository's patch, with the folder that its paths are shown under.
pub(crate) struct Part {
    pub folder: String,
    pub diff: String,
}

pub(super) fn parse(parts: &[Part]) -> Parsed {
    let (mut files, mut raw, mut truncated) = (vec![], String::new(), false);
    for part in parts {
        let (text, cut) = without_marker(&part.diff);
        truncated |= cut;
        if text.trim().is_empty() {
            continue;
        }
        files.extend(patch_files(text, &part.folder));
        if !raw.is_empty() {
            raw.push('\n');
        }
        raw.push_str(text.trim());
    }
    if raw.is_empty() {
        return Parsed::Empty;
    }
    if files.is_empty() {
        let reason = if truncated {
            "Diff was truncated before it could be parsed completely. Showing the raw excerpt."
        } else {
            "Unsupported diff format. Showing raw patch."
        };
        return Parsed::Raw { text: raw, reason };
    }
    let notice =
        truncated.then_some("Diff output hit the server size cap. Showing the available excerpt.");
    Parsed::Files { files, notice }
}

fn without_marker(diff: &str) -> (&str, bool) {
    let Some(text) = diff.trim_end().strip_suffix("[truncated]") else {
        return (diff, false);
    };
    if !text.is_empty() && !text.ends_with('\n') {
        return (diff, false);
    }
    let line = |text: &str| {
        let text = text.strip_suffix('\n')?;
        Some(text.strip_suffix('\r').unwrap_or(text).len())
    };
    let end = line(text).map_or(0, |end| line(&text[..end]).unwrap_or(end));
    (&text[..end], true)
}

#[derive(Default)]
struct Draft {
    file: File,
    named: bool,
    /// Every line in the shape the word comparison takes, hunk headers included.
    lines: Vec<code::Line>,
    starts: Vec<[u32; 2]>,
    pure: bool,
}

impl Draft {
    fn finish(mut self, folder: &str) -> Option<File> {
        if !self.named && self.file.path.is_empty() {
            return None;
        }
        let mut starts = self.starts.into_iter();
        let mut at = [0; 2];
        let mut lines = Vec::with_capacity(self.lines.len());
        for line in code::compare(self.lines) {
            let change = match line.kind {
                code::Kind::Hunk => {
                    at = starts.next().unwrap_or(at);
                    self.file.hunks.push(Hunk {
                        first: lines.len(),
                        text: line.text.into(),
                    });
                    continue;
                }
                code::Kind::Context => Change::Same,
                code::Kind::Added => Change::Added,
                code::Kind::Deleted => Change::Deleted,
            };
            let [old, new] = at;
            let old = (change != Change::Added).then_some(old);
            let new = (change != Change::Deleted).then_some(new);
            lines.push(Line {
                change,
                old,
                new,
                at,
                text: line.text.into(),
                changed: line.changed,
            });
            at[0] += u32::from(old.is_some());
            at[1] += u32::from(new.is_some());
            self.file.added += u64::from(change == Change::Added);
            self.file.deleted += u64::from(change == Change::Deleted);
        }
        let mut mark = DefaultHasher::new();
        for line in &lines {
            (line.marker(), &*line.text, line.old, line.new).hash(&mut mark);
        }
        self.file.mark = mark.finish();
        self.file.columns = lines
            .iter()
            .map(|line| columns(&line.text))
            .max()
            .unwrap_or(0);
        self.file.lines = lines.into();
        let file = &mut self.file;
        file.previous = file.previous.take().filter(|path| *path != file.path);
        if file.kind == Kind::Edited && file.previous.is_some() {
            file.kind = if self.pure || file.hunks.is_empty() {
                Kind::Renamed
            } else {
                Kind::RenamedEdited
            };
        }
        if !matches!(folder, "" | ".") {
            let within = |path: &str| format!("{folder}/{path}");
            file.previous = file.previous.as_deref().map(within);
            file.path = within(&file.path);
        }
        Some(self.file)
    }
}

fn columns(text: &str) -> usize {
    text.chars()
        .map(|ch| match ch {
            '\t' => 4,
            ch if ch < '\u{1100}' => 1,
            _ => 2,
        })
        .sum()
}

fn patch_files(text: &str, folder: &str) -> Vec<File> {
    let mut files = vec![];
    let mut draft: Option<Draft> = None;
    let mut left = [0u32; 2];
    let mut last = code::Kind::Context;
    for line in text.strip_suffix('\n').unwrap_or(text).split('\n') {
        if let Some(draft) = &mut draft {
            if line.starts_with('\\') && !draft.lines.is_empty() {
                let [old, new] = &mut draft.file.unterminated;
                *old |= last != code::Kind::Added;
                *new |= last != code::Kind::Deleted;
                continue;
            }
            let body = if matches!(line, "" | "\r") {
                Some((code::Kind::Context, line))
            } else {
                code::changed(line)
            };
            if let Some((kind, text)) = body.filter(|_| left != [0; 2]) {
                left[0] = left[0].saturating_sub(u32::from(kind != code::Kind::Added));
                left[1] = left[1].saturating_sub(u32::from(kind != code::Kind::Deleted));
                draft.lines.push(code::Line::new(kind, None, text));
                last = kind;
                continue;
            }
        }
        left = [0; 2];
        let line = line.trim_end_matches('\r');
        if let Some(names) = line.strip_prefix("diff --git ") {
            files.extend(draft.take().and_then(|draft| draft.finish(folder)));
            let mut next = Draft::default();
            if let Some(path) = same_name(names) {
                next.file.path = path;
            }
            draft = Some(next);
            continue;
        }
        let from = line.strip_prefix("--- ");
        if from.is_some() && draft.as_ref().is_none_or(|draft| !draft.lines.is_empty()) {
            files.extend(draft.take().and_then(|draft| draft.finish(folder)));
            draft = Some(Draft::default());
        }
        let Some(draft) = &mut draft else { continue };
        let file = &mut draft.file;
        if let Some([(old, olds), (new, news)]) = hunk(line) {
            left = [olds, news];
            let context = line.splitn(3, "@@").nth(2).unwrap_or_default().trim();
            let gap = if context.is_empty() { "" } else { " " };
            let text = format!("@@ -{old},{olds} +{new},{news} @@{gap}{context}");
            draft
                .starts
                .push([old + u32::from(olds == 0), new + u32::from(news == 0)]);
            draft
                .lines
                .push(code::Line::new(code::Kind::Hunk, None, &text));
        } else if let Some(name) = from {
            match named(name) {
                Some(path) if draft.named => file.previous = Some(path),
                Some(path) => {
                    (file.previous, file.path, draft.named) = (Some(path.clone()), path, true)
                }
                None => file.kind = Kind::New,
            }
        } else if let Some(name) = line.strip_prefix("+++ ") {
            match named(name) {
                Some(path) => (file.path, draft.named) = (path, true),
                None => file.kind = Kind::Deleted,
            }
        } else if let Some(name) = line.strip_prefix("rename from ") {
            file.previous = Some(unquote(name));
        } else if let Some(name) = line.strip_prefix("rename to ") {
            (file.path, draft.named) = (unquote(name), true);
        } else if line.starts_with("new file mode ") {
            file.kind = Kind::New;
        } else if line.starts_with("deleted file mode ") {
            file.kind = Kind::Deleted;
        } else if line == "similarity index 100%" {
            draft.pure = true;
        }
    }
    files.extend(draft.and_then(|draft| draft.finish(folder)));
    files
}

/// `a/X b/X` names one file, whatever spaces it holds. A renamed one is named on later lines.
fn same_name(names: &str) -> Option<String> {
    let (old, new) = names.split_at_checked(names.len() / 2)?;
    let new = new.strip_prefix(' ')?;
    let (old, new) = (unquote(old), unquote(new));
    let bare = |name: &str, side: &str| name.strip_prefix(side).unwrap_or(name).to_owned();
    let path = bare(&new, "b/");
    (bare(&old, "a/") == path).then_some(path)
}

fn named(name: &str) -> Option<String> {
    let name = unquote(name.trim_end_matches(['\t', '\r']));
    if name == "/dev/null" {
        return None;
    }
    let bare = name.strip_prefix("a/").or_else(|| name.strip_prefix("b/"));
    Some(bare.unwrap_or(&name).to_owned())
}

/// Git quotes a path that holds control characters or bytes outside ASCII.
fn unquote(name: &str) -> String {
    let quoted = name
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'));
    let Some(quoted) = quoted else {
        return name.to_owned();
    };
    let (mut out, mut bytes) = (vec![], quoted.bytes().peekable());
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        let Some(escape) = bytes.next() else { break };
        out.push(match escape {
            b'a' => 7,
            b'b' => 8,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 11,
            b'f' => 12,
            b'r' => b'\r',
            b'0'..=b'7' => {
                let mut value = u32::from(escape - b'0');
                for _ in 0..2 {
                    let Some(digit) = bytes.next_if(|byte| (b'0'..=b'7').contains(byte)) else {
                        break;
                    };
                    value = value * 8 + u32::from(digit - b'0');
                }
                value as u8
            }
            other => other,
        });
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What a comment quotes: the lines with their markers, under a header for each run of them.
pub(in crate::app) fn excerpt(lines: &[Line]) -> String {
    let follows = |a: &Line, b: &Line| {
        b.at[0] == a.at[0] + u32::from(a.old.is_some())
            && b.at[1] == a.at[1] + u32::from(a.new.is_some())
    };
    let mut out: Vec<String> = vec![];
    for run in lines.chunk_by(follows) {
        let Some(first) = run.first() else { continue };
        let side = |side: usize, has: fn(&Line) -> bool| {
            let count = run.iter().filter(|line| has(line)).count();
            let start = first.at[side].saturating_sub(u32::from(count == 0));
            format!("{start},{count}")
        };
        let old = side(0, |line| line.old.is_some());
        let new = side(1, |line| line.new.is_some());
        out.push(format!("@@ -{old} +{new} @@"));
        out.extend(
            run.iter()
                .map(|line| format!("{}{}", line.marker(), line.text)),
        );
    }
    out.join("\n")
}

/// Finds the quoted lines again, as close as possible to where they were.
pub(super) fn find_excerpt(lines: &[Line], excerpt: &str, near: usize) -> Option<Range<usize>> {
    let quoted: Vec<_> = excerpt
        .split('\n')
        .filter(|line| !line.starts_with("@@"))
        .collect();
    let matches = |start: &usize| {
        let found = lines.get(*start..*start + quoted.len());
        found.is_some_and(|found| {
            found.iter().zip(&quoted).all(|(line, quoted)| {
                quoted.strip_prefix(line.marker()) == Some(line.text.as_ref())
            })
        })
    };
    if quoted.is_empty() || excerpt.is_empty() {
        return None;
    }
    let last = lines.len().checked_sub(quoted.len())?;
    let start = if matches(&near) {
        near
    } else {
        (0..=last)
            .filter(matches)
            .min_by_key(|start| start.abs_diff(near))?
    };
    Some(start..start + quoted.len())
}

/// Names the lines of a comment, such as `+12` or `+3 to +7`.
pub(in crate::app) fn range_label(lines: &[Line]) -> String {
    let ends = lines.first().zip(lines.last());
    let numbers = ends.and_then(|(first, last)| first.number().zip(last.number()));
    let Some(((first, last), (start, _))) = numbers.filter(|(first, last)| first <= last).zip(ends)
    else {
        return match lines.len() {
            1 => "line".into(),
            count => format!("{count} lines"),
        };
    };
    let same = lines.iter().all(|line| line.change == start.change);
    let marker = match start.change {
        Change::Added if same => "+",
        Change::Deleted if same => "-",
        _ => "",
    };
    if first == last {
        format!("{marker}{first}")
    } else {
        format!("{marker}{first} to {marker}{last}")
    }
}

/// Where the server's note about a shortened line starts, such as `…[1,024 more characters]`.
pub(in crate::app) fn cut_note(text: &str) -> Option<usize> {
    let head = text.strip_suffix(" more characters]")?;
    let digits = head.trim_end_matches(|c: char| c.is_ascii_digit() || c == ',');
    let start = digits
        .strip_suffix('[')
        .filter(|_| digits.len() < head.len())?;
    start.ends_with(" …").then(|| start.len() - '…'.len_utf8())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(diff: &str) -> Vec<File> {
        let part = Part {
            folder: String::new(),
            diff: diff.to_owned(),
        };
        match parse(&[part]) {
            Parsed::Files { files, .. } => files,
            other => panic!("{other:?}"),
        }
    }

    const PATCH: &str = "diff --git a/src/a b.rs b/src/a b.rs\nindex 1..2 100644\n--- a/src/a b.rs\t\n+++ b/src/a b.rs\t\n@@ -1,3 +1,4 @@ fn main\n one\n--- two\n+-- two!\n+three\n four\n\\ No newline at end of file\ndiff --git a/old.txt b/new.txt\nsimilarity index 100%\nrename from old.txt\nrename to new.txt\ndiff --git \"a/caf\\303\\251\" \"b/caf\\303\\251\"\nnew file mode 100644\n--- /dev/null\n+++ \"b/caf\\303\\251\"\n@@ -0,0 +1 @@\n+x\n";

    #[test]
    fn a_patch_keeps_its_files_numbers_and_header_lookalikes() {
        let files = files(PATCH);
        let named: Vec<_> = files.iter().map(|f| (f.path.as_str(), f.kind)).collect();
        let expected = [
            ("src/a b.rs", Kind::Edited),
            ("new.txt", Kind::Renamed),
            ("café", Kind::New),
        ];
        assert_eq!(named, expected);
        assert_eq!(files[1].previous.as_deref(), Some("old.txt"));
        let edited = &files[0];
        assert_eq!((edited.added, edited.deleted), (2, 1));
        assert_eq!(edited.unterminated, [true; 2]);
        assert_eq!(edited.hunks[0].text.as_ref(), "@@ -1,3 +1,4 @@ fn main");
        let numbers: Vec<_> = edited.lines.iter().map(|l| (l.old, l.new)).collect();
        let expected = [
            (Some(1), Some(1)),
            (Some(2), None),
            (None, Some(2)),
            (None, Some(3)),
            (Some(3), Some(4)),
        ];
        assert_eq!(numbers, expected);
        assert_eq!(edited.lines[1].text.as_ref(), "-- two");
        assert_eq!(files[2].hunks[0].text.as_ref(), "@@ -0,0 +1,1 @@");
        assert_eq!(files[2].lines[0].new, Some(1));
    }

    #[test]
    fn a_quoted_excerpt_is_found_after_the_lines_move() {
        let before = files(PATCH);
        let quote = excerpt(&before[0].lines[1..4]);
        assert_eq!(quote, "@@ -2,1 +2,2 @@\n--- two\n+-- two!\n+three");
        let moved = PATCH.replace("@@ -1,3 +1,4 @@ fn main\n", "@@ -1,4 +1,5 @@\n zero\n");
        let after = files(&moved);
        assert_eq!(find_excerpt(&after[0].lines, &quote, 1), Some(2..5));
        assert_eq!(find_excerpt(&after[2].lines, &quote, 1), None);
        assert_eq!(range_label(&before[0].lines[2..4]), "+2 to +3");
        assert_eq!(range_label(&before[0].lines[..4]), "1 to 3");
    }

    #[test]
    fn a_shortened_diff_says_so() {
        let text = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n-x\n\n[truncated]\n";
        let part = |diff: &str| {
            [Part {
                folder: "libs/core".into(),
                diff: diff.into(),
            }]
        };
        let Parsed::Files { files, notice } = parse(&part(text)) else {
            panic!("no files");
        };
        assert!(notice.is_some());
        assert_eq!(files[0].path, "libs/core/a");
        assert_eq!(files[0].lines.len(), 1);
        assert!(matches!(parse(&part("\n[truncated]")), Parsed::Empty));
        assert!(matches!(parse(&part("Binary")), Parsed::Raw { .. }));
        assert_eq!(cut_note("abc …[1,024 more characters]"), Some(4));
        assert_eq!(cut_note("abc [1,024 more characters]"), None);
    }
}
