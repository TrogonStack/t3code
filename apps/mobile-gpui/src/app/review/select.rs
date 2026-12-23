//! Choosing the lines that a comment is about.
use super::{Key, Target, patch::range_label, view::Block};
use crate::app::*;
use std::ops::Range;

/// A range the user started with a long press. It stays until it is commented on or cleared.
pub(super) struct Selection {
    key: Key,
    mark: u64,
    fold: String,
    start: usize,
    end: Option<usize>,
}

impl Selection {
    pub fn is_in(&self, block: &Block) -> bool {
        self.mark == block.mark && self.fold == block.fold
    }

    fn range(&self) -> Range<usize> {
        let end = self.end.unwrap_or(self.start);
        self.start.min(end)..self.start.max(end) + 1
    }

    pub fn covers(&self, block: &Block, line: usize) -> bool {
        self.is_in(block) && self.range().contains(&line)
    }
}

impl App {
    pub(super) fn hold_review_line(&mut self, block: usize, line: usize, cx: &mut Context<Self>) {
        let (Some(key), Some(block)) = (self.review_key(), self.review.view.blocks.get(block))
        else {
            return;
        };
        self.review.selection = Some(Selection {
            key,
            mark: block.mark,
            fold: block.fold.clone(),
            start: line,
            end: None,
        });
        crate::phone::selection_tick();
        cx.notify();
    }

    pub(super) fn tap_review_line(
        &mut self,
        block_at: usize,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(block) = self.review.view.blocks.get(block_at) else {
            return;
        };
        if let Some(selection) = &mut self.review.selection
            && selection.is_in(block)
        {
            selection.end = Some(line).filter(|line| *line != selection.start);
            cx.notify();
            return;
        }
        self.review.selection = None;
        if let Some(target) = self.review_target(block_at, line..line + 1) {
            self.open_comment(target, window, cx);
        }
    }

    pub(super) fn clear_review_selection(&mut self, cx: &mut Context<Self>) {
        self.review.selection = None;
        cx.notify();
    }

    /// The lines that wait for a comment, once the range has an end.
    pub(super) fn selected_target(&self) -> Option<Target> {
        let selection = self.review.selection.as_ref()?;
        selection.end?;
        let mut blocks = self.review.view.blocks.iter();
        let block = blocks.position(|block| selection.is_in(block))?;
        (self.review_key() == Some(selection.key))
            .then(|| self.review_target(block, selection.range()))?
    }

    fn review_target(&self, block: usize, range: Range<usize>) -> Option<Target> {
        let key = self.review_key()?;
        let block = self.review.view.blocks.get(block)?;
        let file = self.review_slot()?.files().get(block.index)?;
        file.lines.get(range.clone())?;
        Some(Target {
            path: file.path.clone(),
            section: key.id(),
            title: self.review_section_title(key),
            range,
            lines: file.lines.clone(),
        })
    }

    /// The name of a range of lines, with its words in the user's language.
    pub(in crate::app) fn range_words(&self, range: &str) -> String {
        let line = |text: &str| {
            let digits = text.trim_start_matches(['+', '-']).trim_start_matches('L');
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        };
        match range.split_once(" to ") {
            Some((start, end)) if line(start) && line(end) => self
                .local("{start} to {end}")
                .replace("{start}", start)
                .replace("{end}", end),
            _ => range.to_owned(),
        }
    }

    pub(super) fn selection_title(&self) -> Option<String> {
        self.review.selection.as_ref()?;
        Some(match self.selected_target() {
            Some(target) => self
                .local("Comment on {range}")
                .replace("{range}", &self.range_words(&range_label(target.quoted()))),
            None => self.local("Select range end"),
        })
    }
}
