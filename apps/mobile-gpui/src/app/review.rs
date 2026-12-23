//! What changed in the open thread, on a screen pushed over it.
mod comment;
mod files;
mod gestures;
mod load;
mod menu;
mod patch;
mod place;
mod rows;
mod screen;
mod sections;
mod select;
mod view;

use super::*;
use crate::net::turns::Turn;
use sections::Key;
use std::collections::{HashMap, HashSet};

pub(super) use comment::{Comment, Target};
pub(super) use patch::Line;

#[derive(Default)]
pub(super) struct State {
    pub(super) open: bool,
    /// The thread whose comparisons are held in `slots`.
    thread: Option<(Owner, String)>,
    /// What the user chose in every thread reviewed since the app started.
    kept: HashMap<(Owner, String), Kept>,
    slots: HashMap<Key, load::Slot>,
    repository: Option<(Key, String)>,
    view: view::View,
    selection: Option<select::Selection>,
    pub(super) comment: Option<Comment>,
}

#[derive(Default)]
struct Kept {
    pick: Option<Key>,
    folded: HashSet<(Key, String)>,
    viewed: HashSet<(Key, String)>,
}

/// A repository whose files can be shown on their own.
struct Group {
    folder: String,
    name: String,
}

impl State {
    fn changed_thread(&mut self, thread: (Owner, String)) {
        self.thread = Some(thread);
        self.slots.clear();
        self.view = Default::default();
        self.selection = None;
    }

    fn kept(&self) -> Option<&Kept> {
        self.kept.get(self.thread.as_ref()?)
    }

    fn keep(&mut self) -> Option<&mut Kept> {
        Some(self.kept.entry(self.thread.clone()?).or_default())
    }

    pub(super) fn closed(&mut self) {
        self.open = false;
        self.repository = None;
        self.selection = None;
        self.view.stop();
    }
}

impl App {
    pub(super) fn open_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.review.open || !matches!(self.screen, Screen::Thread { .. }) {
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.review.closed();
        self.review.open = true;
        self.push_review(cx);
        self.refresh_stale_review(false, cx);
        self.arrange_review(cx);
        cx.notify();
    }

    pub(super) fn reviewing(&self) -> bool {
        self.review.open && matches!(self.screen, Screen::Thread { .. })
    }

    /// The page that the user looks at.
    pub(super) fn top_screen(&self) -> Screen {
        if self.reviewing() {
            Screen::Review
        } else {
            self.screen.clone()
        }
    }

    fn reviewed_thread(&self) -> Option<(Owner, String)> {
        match &self.screen {
            Screen::Thread { owner, id, .. } if self.review.open => Some((*owner, id.clone())),
            _ => None,
        }
    }

    fn review_turns(&self) -> &[Turn] {
        self.thread_detail()
            .map_or(&[], |detail| detail.turns.as_ref())
    }

    /// Identifies the state of the working tree, which decides when to compare it again.
    fn review_tree(&self) -> u64 {
        self.git_status().map_or(0, |status| status.tree)
    }

    fn has_review(&self, key: Key) -> bool {
        match key {
            Key::Turn(ordinal) => self.review_turns().iter().any(|one| one.ordinal == ordinal),
            _ => self
                .review
                .slots
                .get(&key)
                .is_some_and(|slot| slot.listed()),
        }
    }

    /// The comparison on screen. A choice waits until its comparison is back.
    fn review_key(&self) -> Option<Key> {
        let pick = self.review.kept().and_then(|kept| kept.pick);
        let newest = self
            .review_turns()
            .first()
            .map(|one| Key::Turn(one.ordinal));
        [pick, Some(Key::Branch), newest, Some(Key::Tree)]
            .into_iter()
            .flatten()
            .find(|key| self.has_review(*key))
    }

    fn review_slot(&self) -> Option<&load::Slot> {
        self.review.slots.get(&self.review_key()?)
    }

    fn pick_review(&mut self, key: Key, cx: &mut Context<Self>) {
        if self.review_key() == Some(key) {
            return;
        }
        if let Some(kept) = self.review.keep() {
            kept.pick = Some(key);
        }
        self.review.selection = None;
        self.review.view.stop();
        self.follow_review(cx);
        self.arrange_review(cx);
        cx.notify();
    }

    fn review_turn(&self, key: Key) -> Option<&Turn> {
        let Key::Turn(ordinal) = key else { return None };
        self.review_turns()
            .iter()
            .find(|turn| turn.ordinal == ordinal)
    }

    /// The repositories that a turn changed, when there is more than one to tell apart.
    fn review_groups(&self) -> Vec<Group> {
        let Some(turn) = self.review_key().and_then(|key| self.review_turn(key)) else {
            return vec![];
        };
        let mut groups = vec![];
        if turn.root {
            let title = self
                .thread_detail()
                .map(|detail| detail.facts.project_title.clone())
                .filter(|title| !title.is_empty());
            groups.push(Group {
                folder: ".".into(),
                name: title.unwrap_or_else(|| self.local("Project")),
            });
        }
        groups.extend(turn.repositories.iter().filter_map(|repository| {
            let folder = repository.folder.clone();
            let folder = folder.filter(|folder| !matches!(&**folder, "" | "."))?;
            (!repository.unlisted).then(|| Group {
                folder,
                name: repository.name.clone(),
            })
        }));
        if groups.len() < 2 { vec![] } else { groups }
    }

    fn review_group(&self) -> Option<Group> {
        let (section, folder) = self.review.repository.as_ref()?;
        self.review_groups()
            .into_iter()
            .find(|group| self.review_key() == Some(*section) && group.folder == *folder)
    }

    fn review_section_title(&self, key: Key) -> String {
        let title = self
            .review
            .slots
            .get(&key)
            .and_then(|slot| slot.source.as_ref()?.title.clone());
        match key {
            Key::Turn(ordinal) => self
                .local("Turn {count}")
                .replace("{count}", &ordinal.to_string()),
            Key::Tree => title.unwrap_or_else(|| self.local("Uncommitted")),
            Key::Branch => title.unwrap_or_else(|| self.local("Changes")),
        }
    }

    fn review_section_detail(&self, key: Key) -> Option<String> {
        if let Some(turn) = self.review_turn(key) {
            let changed = turn.files > 0 || !turn.repositories.is_empty();
            if turn.status != "ready" && !changed {
                return Some(
                    self.local("Diff {status}")
                        .replace("{status}", &turn.status),
                );
            }
            let mut parts = vec![self.local_count("{count} files changed", turn.files as i64)];
            let names: Vec<_> = turn.repositories.iter().map(|one| &*one.name).collect();
            if !names.is_empty() {
                parts.push(names.join(", "));
            }
            return Some(parts.join(" · "));
        }
        let source = self.review.slots.get(&key)?.source.as_ref()?;
        Some(match key {
            Key::Tree => self.local("Staged, unstaged, and untracked files"),
            _ => source
                .range()
                .unwrap_or_else(|| self.local("Base branch unavailable")),
        })
    }

    /// The repositories that a turn changed without a way to show how.
    fn review_unlisted(&self) -> Vec<&str> {
        let turn = self.review_key().and_then(|key| self.review_turn(key));
        let repositories = turn.map_or(&[][..], |turn| &turn.repositories);
        repositories
            .iter()
            .filter(|one| one.unlisted)
            .map(|one| &*one.name)
            .collect()
    }
}
