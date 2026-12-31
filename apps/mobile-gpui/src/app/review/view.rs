//! The rows of the comparison on screen, laid out once per change and never per frame.
use super::{
    Key,
    files::is_test,
    patch::{File, Kind, Line, Parsed, find_excerpt},
    place::Quoted,
};
use crate::app::draft::syntax::{Span, tokens};
use crate::app::*;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

pub(super) const ROW: f32 = 22.;
/// The most rows of one file, hunk headers included.
const MOST_ROWS: usize = 100_000;
const TOO_LONG: &str = "This diff is too large to show in full.";
/// A longer text stays plain, because coloring it would take seconds.
const MOST_COLORED: usize = 1 << 20;
/// More rows than fit on a phone.
const SCREENFUL: usize = 60;

const BINARY: [&str; 38] = [
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "icns", "avif", "heic", "tif", "tiff",
    "mp3", "wav", "flac", "ogg", "m4a", "aac", "mp4", "mov", "avi", "mkv", "webm", "pdf", "zip",
    "gz", "tgz", "bz2", "7z", "rar", "woff", "woff2", "ttf", "otf", "eot", "wasm", "exe", "dll",
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Row {
    /// Room for the header, which the diff scrolls under.
    Top,
    Head(usize),
    Hunk(usize, usize),
    Line(usize, usize),
    Note(usize, usize),
    Comment(usize, usize),
    End,
}

impl Row {
    pub fn block(self) -> Option<usize> {
        match self {
            Self::Top | Self::End => None,
            Self::Head(block)
            | Self::Hunk(block, _)
            | Self::Line(block, _)
            | Self::Note(block, _)
            | Self::Comment(block, _) => Some(block),
        }
    }
}

/// One file on screen.
pub(super) struct Block {
    pub index: usize,
    /// Tells the file from another entry of the same path, also after a refresh.
    pub fold: String,
    pub seen_as: String,
    pub mark: u64,
    pub columns: usize,
    pub folded: bool,
    pub viewed: bool,
    pub notes: Vec<&'static str>,
    pub comments: Vec<Quoted>,
    /// How far its code and its name are scrolled sideways.
    pub x: f32,
    pub name_x: f32,
}

pub(super) struct View {
    pub list: ListState,
    /// Scrolls what stands in place of the changes.
    pub fallback: gpui::ScrollHandle,
    key: Option<Key>,
    pub blocks: Vec<Block>,
    pub rows: Vec<Row>,
    /// How many files are left out because they are tests.
    pub hidden: usize,
    pub totals: Option<(u64, u64)>,
    /// The comments in the draft, whichever comparison they are on.
    pub pending: usize,
    /// What the header above the list and the screen's edge below it cover.
    pub inset: f32,
    pub below: f32,
    pub folded_comments: HashSet<String>,
    pub colors: HashMap<u64, Arc<[Vec<Span>]>>,
    coloring: Option<gpui::Task<()>>,
    /// The files on screen when they were last looked at.
    seen: Option<(usize, usize)>,
    pub pan: Option<super::gestures::Pan>,
    pub pull: super::gestures::Pull,
}

impl Default for View {
    fn default() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            fallback: Default::default(),
            key: None,
            blocks: vec![],
            rows: vec![],
            hidden: 0,
            totals: None,
            pending: 0,
            inset: 0.,
            below: 0.,
            folded_comments: Default::default(),
            colors: Default::default(),
            coloring: None,
            seen: None,
            pan: None,
            pull: Default::default(),
        }
    }
}

impl View {
    pub fn indexes(&self) -> impl Iterator<Item = usize> {
        self.blocks.iter().map(|block| block.index)
    }

    pub fn at_top(&self) -> bool {
        if self.rows.is_empty() {
            return self.fallback.offset().y >= px(0.);
        }
        let top = self.list.logical_scroll_top();
        top.item_ix == 0 && top.offset_in_item <= px(0.)
    }

    pub fn stop(&mut self) {
        self.pan = None;
        self.pull = Default::default();
        self.coloring = None;
        self.seen = None;
    }

    /// The file that the list is scrolled to.
    pub fn top_block(&self) -> Option<usize> {
        let top = self.list.logical_scroll_top().item_ix;
        self.rows.get(top..)?.iter().find_map(|row| row.block())
    }

    fn visible_blocks(&self) -> Option<(usize, usize)> {
        let top = self.list.logical_scroll_top().item_ix;
        let end = self.rows.len().min(top + SCREENFUL);
        let mut blocks = self
            .rows
            .get(top..end)?
            .iter()
            .filter_map(|row| row.block());
        let first = blocks.next()?;
        Some((first, blocks.next_back().unwrap_or(first)))
    }

    fn show(&mut self, rows: Vec<Row>) {
        let same = |(a, b): &(&Row, &Row)| a == b;
        let head = self.rows.iter().zip(&rows).take_while(same).count();
        let left = self.rows.len().min(rows.len()) - head;
        let tail = self.rows.iter().rev().zip(rows.iter().rev());
        let tail = tail.take(left).take_while(same).count();
        let (old, new) = (self.rows.len() - tail, rows.len() - tail);
        if old != head || new != head {
            self.list.splice(head..old, new - head);
            self.list = self.list.clone().with_uniform_item_height(px(ROW));
        }
        self.rows = rows;
    }

    pub fn head_row(&self, block: usize) -> Option<usize> {
        self.rows.iter().position(|row| *row == Row::Head(block))
    }
}

/// What stands in for the lines of a file that has none.
fn notes(file: &File) -> Vec<&'static str> {
    let mut notes = vec![];
    if let Some(notice) = file.notice {
        notes.push(notice);
    } else if file.lines.is_empty() && file.hunks.is_empty() {
        let extension = file.path.rsplit(['/', '.']).next().unwrap_or_default();
        let extension = extension.to_ascii_lowercase();
        if BINARY.contains(&&*extension) || matches!(&*extension, "so" | "dylib") {
            notes.push("Unsupported format. Diff contents are not available.");
        } else if file.kind == Kind::Renamed {
            notes.push("This file was renamed without modifications.");
        }
    }
    notes.extend(match file.unterminated {
        [true, true] => Some("Old and new files have no newline at end of file."),
        [false, true] => Some("New file has no newline at end of file."),
        [true, false] => Some("Old file has no newline at end of file."),
        [false, false] => None,
    });
    notes
}

/// The rows of one open file, and whether some of its lines are left out.
fn file_rows(rows: &mut Vec<Row>, block: usize, file: &File, comments: &[Quoted]) -> bool {
    let (mut hunks, mut left) = (file.hunks.iter().enumerate().peekable(), MOST_ROWS);
    for at in 0..file.lines.len() {
        while let Some((hunk, _)) = hunks.next_if(|(_, hunk)| hunk.first <= at) {
            rows.push(Row::Hunk(block, hunk));
            left = left.saturating_sub(1);
        }
        if left == 0 {
            return true;
        }
        rows.push(Row::Line(block, at));
        left -= 1;
        let here = comments.iter().enumerate();
        let here = here.filter(|(_, one)| one.lines.end == at + 1);
        rows.extend(here.map(|(comment, _)| Row::Comment(block, comment)));
    }
    rows.extend(hunks.map(|(hunk, _)| Row::Hunk(block, hunk)));
    false
}

/// The folder of the repository that a path belongs to, `.` for the thread's own.
fn folder_of<'a>(path: &str, folders: &'a [String]) -> &'a str {
    let within = |folder: &&String| {
        path.strip_prefix(&***folder)
            .is_some_and(|rest| rest.starts_with('/'))
    };
    let deepest = folders.iter().filter(within).max_by_key(|one| one.len());
    deepest.map_or(".", |folder| folder)
}

/// Where a quoted range is in this file now.
pub(super) fn locate(lines: &[Line], quoted: &Quoted) -> Option<Range<usize>> {
    find_excerpt(lines, &quoted.diff, quoted.lines.start).or_else(|| {
        let end = quoted.lines.end.min(lines.len());
        (quoted.lines.start < end).then_some(quoted.lines.start..end)
    })
}

/// Picks the entry that a comment on a path with several entries belongs to.
pub(super) fn entry_for<'a>(
    files: impl Iterator<Item = (usize, &'a File)> + Clone,
    quoted: &Quoted,
) -> Option<usize> {
    let mut same = files.filter(|(_, file)| file.path == quoted.path);
    let exact = |(_, file): &(usize, &File)| {
        find_excerpt(&file.lines, &quoted.diff, quoted.lines.start).is_some()
    };
    let reaches = |(_, file): &(usize, &File)| file.lines.len() > quoted.lines.start;
    let found = same.clone().find(exact);
    let found = found.or_else(|| same.clone().find(reaches));
    Some(found.or_else(|| same.next())?.0)
}

impl App {
    /// Lays the selected comparison out again after anything about it changed.
    pub(in crate::app) fn arrange_review(&mut self, cx: &mut Context<Self>) {
        if !self.review.open {
            return;
        }
        cx.notify();
        let key = self.review_key();
        let hide = self.settings.prefs.hide_tests;
        let folders: Vec<_> = self.review_groups().into_iter().map(|g| g.folder).collect();
        let only = self.review_group().map(|group| group.folder);
        let section = key.map(Key::id).unwrap_or_default();
        let (count, quoted) = self.quoted_in(&section, cx);
        let banner = self.has_review_banner();
        let review = &mut self.review;
        let kept = review
            .thread
            .as_ref()
            .and_then(|thread| review.kept.get(thread));
        let view = &mut review.view;
        if view.key != key {
            *view = View {
                key,
                inset: view.inset,
                below: view.below,
                ..Default::default()
            };
        }
        let slot = key.and_then(|key| review.slots.get(&key));
        let files = slot.map_or(&[][..], |slot| slot.files());
        let mut seen = HashMap::new();
        let (mut blocks, mut hidden) = (vec![], 0);
        let mut totals = (0, 0);
        let mut old: HashMap<_, _> = view
            .blocks
            .drain(..)
            .map(|block| (block.fold, (block.x, block.name_x)))
            .collect();
        let lazy = slot.is_some_and(|slot| slot.source.as_ref().is_some_and(|s| s.lazy()));
        for (index, file) in files.iter().enumerate() {
            let occurrence = seen.entry(&*file.path).or_insert(0usize);
            let fold = format!("{occurrence}:{}", file.path);
            *occurrence += 1;
            if only
                .as_ref()
                .is_some_and(|only| folder_of(&file.path, &folders) != only)
            {
                continue;
            }
            totals = (totals.0 + file.added, totals.1 + file.deleted);
            if hide && is_test(&file.path) {
                hidden += 1;
                continue;
            }
            let (x, name_x) = old.remove(&fold).unwrap_or_default();
            let seen_as = if lazy {
                file.path.clone()
            } else {
                format!("{fold}#{}", file.mark)
            };
            let in_set = |set: Option<&HashSet<(Key, String)>>, id: &str| {
                key.zip(set)
                    .is_some_and(|(key, set)| set.contains(&(key, id.to_owned())))
            };
            blocks.push(Block {
                index,
                folded: in_set(kept.map(|kept| &kept.folded), &fold),
                viewed: in_set(kept.map(|kept| &kept.viewed), &seen_as),
                fold,
                seen_as,
                mark: file.mark,
                columns: file.columns,
                notes: notes(file),
                comments: vec![],
                x,
                name_x,
            });
        }
        for mut one in quoted {
            let shown = blocks.iter().enumerate();
            let shown = shown.map(|(at, block)| (at, &files[block.index]));
            let Some(at) = entry_for(shown, &one) else {
                continue;
            };
            let Some(lines) = locate(&files[blocks[at].index].lines, &one) else {
                continue;
            };
            one.lines = lines;
            blocks[at].comments.push(one);
        }
        let mut rows = vec![];
        if !blocks.is_empty() {
            rows.extend((!banner).then_some(Row::Top));
            for (at, block) in blocks.iter_mut().enumerate() {
                rows.push(Row::Head(at));
                if block.folded {
                    continue;
                }
                if file_rows(&mut rows, at, &files[block.index], &block.comments) {
                    block.notes.insert(0, TOO_LONG);
                }
                rows.extend((0..block.notes.len()).map(|note| Row::Note(at, note)));
            }
            rows.push(Row::End);
        }
        let counted = slot.and_then(|slot| slot.source.as_ref()?.totals);
        let parsed = slot.is_some_and(|slot| matches!(slot.shown, Parsed::Files { .. }));
        view.totals = parsed.then(|| counted.unwrap_or(totals));
        view.hidden = hidden;
        view.pending = count;
        view.blocks = blocks;
        view.colors
            .retain(|mark, _| files.iter().any(|file| file.mark == *mark));
        view.seen = None;
        view.show(rows);
        if review
            .selection
            .as_ref()
            .is_some_and(|selection| !view.blocks.iter().any(|block| selection.is_in(block)))
        {
            review.selection = None;
        }
    }

    /// Follows the files on screen. Called while drawing, so the work itself starts later.
    pub(super) fn watch_review(&mut self, window: &Window, cx: &mut Context<Self>) {
        let seen = self.review.view.visible_blocks();
        if seen.is_some() && self.review.view.seen != seen {
            self.review.view.seen = seen;
            cx.defer_in(window, |app, _, cx| {
                let view = &app.review.view;
                let top = view.top_block().and_then(|at| view.blocks.get(at));
                let top = top.map(|block| block.index);
                app.reach_review_file(top, false, cx);
                app.color_review(cx);
            });
        }
    }

    /// Colors the files on screen, one at a time.
    fn color_review(&mut self, cx: &mut Context<Self>) {
        let view = &self.review.view;
        let (Some((first, last)), None) = (view.seen, &view.coloring) else {
            return;
        };
        let Some(slot) = self.review_slot() else {
            return;
        };
        let visible = view.blocks.get(first..=last).unwrap_or_default();
        let plain = visible.iter().find_map(|block| {
            let file = slot.files().get(block.index)?;
            let wanted = !block.folded && !file.lines.is_empty();
            (wanted && !view.colors.contains_key(&file.mark)).then_some(file)
        });
        let Some(file) = plain else { return };
        let (mark, path, lines) = (file.mark, file.path.clone(), file.lines.clone());
        let work = cx
            .background_executor()
            .spawn(async move { colors(&path, &lines) });
        self.review.view.coloring = Some(cx.spawn(async move |this, cx| {
            let colors = work.await;
            let _ = this.update(cx, |app, cx| {
                app.review.view.coloring = None;
                app.review.view.colors.insert(mark, colors);
                app.color_review(cx);
                cx.notify();
            });
        }));
    }

    pub(super) fn toggle_review_file(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(block) = self.review.view.blocks.get(at) else {
            return;
        };
        let (index, folded) = (block.index, !block.folded);
        self.reach_review_file(Some(index), true, cx);
        self.fold_review_file(at, folded, cx);
    }

    fn fold_review_file(&mut self, at: usize, folded: bool, cx: &mut Context<Self>) {
        let (Some(key), Some(block)) = (self.review_key(), self.review.view.blocks.get(at)) else {
            return;
        };
        let id = (key, block.fold.clone());
        if let Some(kept) = self.review.keep() {
            if folded {
                kept.folded.insert(id);
            } else {
                kept.folded.remove(&id);
            }
        }
        let view = &self.review.view;
        let scrolled = view
            .head_row(at)
            .filter(|head| view.list.logical_scroll_top().item_ix > *head);
        self.arrange_review(cx);
        // Its header was held at the top, and stays there.
        if let Some(item_ix) = scrolled {
            let view = &self.review.view;
            view.list.scroll_to(gpui::ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
            view.list.scroll_by(-px(self.review.view.inset));
        }
    }

    pub(super) fn view_review_file(&mut self, at: usize, cx: &mut Context<Self>) {
        let (Some(key), Some(block)) = (self.review_key(), self.review.view.blocks.get(at)) else {
            return;
        };
        let (id, viewed) = ((key, block.seen_as.clone()), !block.viewed);
        crate::phone::selection_tick();
        if let Some(kept) = self.review.keep() {
            if viewed {
                kept.viewed.insert(id);
            } else {
                kept.viewed.remove(&id);
            }
        }
        if viewed {
            self.fold_review_file(at, true, cx);
        } else {
            self.arrange_review(cx);
        }
    }
}

/// The lexer tokens of every line, from the version of the file that has it.
pub(super) fn colors(path: &str, lines: &[Line]) -> Arc<[Vec<Span>]> {
    let mut out = vec![vec![]; lines.len()];
    let mut side = |has: fn(&Line) -> bool, wanted: fn(&Line) -> bool| {
        if !lines.iter().any(wanted) {
            return;
        }
        let (mut text, mut starts) = (String::new(), vec![]);
        for (at, line) in lines.iter().enumerate().filter(|(_, line)| has(line)) {
            starts.push((at, text.len()));
            text.push_str(line.shown());
            text.push('\n');
        }
        if text.len() > MOST_COLORED {
            return;
        }
        let mut first = 0;
        for (range, token) in tokens(path, &text) {
            while let Some((_, next)) = starts.get(first + 1)
                && *next <= range.start
            {
                first += 1;
            }
            for (at, start) in starts[first..].iter().take_while(|(_, at)| *at < range.end) {
                let Some(line) = lines.get(*at).filter(|line| wanted(line)) else {
                    continue;
                };
                let from = range.start.max(*start) - start;
                let to = (range.end - start).min(line.shown().len());
                if from < to {
                    out[*at].push((from..to, token));
                }
            }
        }
    };
    side(|line| line.new.is_some(), |line| line.new.is_some());
    side(|line| line.old.is_some(), |line| line.new.is_none());
    out.into()
}
