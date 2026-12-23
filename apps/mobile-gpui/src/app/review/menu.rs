//! "Select diff": which comparison to read, and how much of it.
use super::*;
use crate::app::popup::{Item, Kind};

impl App {
    fn review_choice(&self, id: &str, label: &str, key: Option<Key>) -> Item {
        let key = key.filter(|key| self.has_review(*key));
        Item {
            disabled: key.is_none(),
            ..Item::choice(
                id,
                self.local(label),
                key.is_some() && key == self.review_key(),
            )
        }
    }

    pub(in crate::app) fn review_items(&self, kind: &Kind) -> Vec<Item> {
        if !self.reviewing() {
            return vec![];
        }
        let turns = self.review_turn_items();
        let repositories = self.review_repository_items();
        match kind {
            Kind::ReviewTurns => return turns,
            Kind::ReviewRepositories => return repositories,
            _ => {}
        }
        let newest = self.review_turns().first().map(|turn| turn.ordinal);
        let mut items = vec![
            Item::group(vec![
                self.review_choice("diff-branch", "Changes", Some(Key::Branch)),
                self.review_choice("diff-tree", "Uncommitted", Some(Key::Tree)),
                self.review_choice("diff-latest", "Latest turn", newest.map(Key::Turn)),
            ]),
            Item::group(vec![Item {
                icon: Some("line.3.horizontal.decrease"),
                ..Item::choice(
                    "diff-tests",
                    self.local("Hide test files"),
                    self.settings.prefs.hide_tests,
                )
            }]),
        ];
        if !turns.is_empty() {
            items.push(Item::menu("diff-turns", self.local("Turn"), turns));
        }
        if !repositories.is_empty() {
            let title = self.local("Repository");
            items.push(Item::menu("diff-repositories", title, repositories));
        }
        items
    }

    fn review_turn_items(&self) -> Vec<Item> {
        let shown = self.review_key();
        let turns = self.review_turns().iter();
        turns
            .map(|turn| {
                let key = Key::Turn(turn.ordinal);
                Item {
                    detail: self.review_section_detail(key),
                    ..Item::choice(
                        format!("diff-turn-{}", turn.ordinal),
                        self.review_section_title(key),
                        shown == Some(key),
                    )
                }
            })
            .collect()
    }

    fn review_repository_items(&self) -> Vec<Item> {
        let groups = self.review_groups();
        if groups.is_empty() {
            return vec![];
        }
        let chosen = self.review_group().map(|group| group.folder);
        let all = Item::choice(
            "diff-repository-all",
            self.local("All repositories"),
            chosen.is_none(),
        );
        let one = |group: Group| Item {
            detail: (group.folder != ".").then(|| group.folder.clone()),
            ..Item::choice(
                format!("diff-repository:{}", group.folder),
                group.name,
                chosen.as_ref() == Some(&group.folder),
            )
        };
        std::iter::once(all)
            .chain(groups.into_iter().map(one))
            .collect()
    }

    /// Does what the chosen row says. A row that opens a menu of its own gives that menu back.
    pub(in crate::app) fn choose_review(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Option<Kind> {
        let newest = self.review_turns().first().map(|turn| turn.ordinal);
        let turn = id.strip_prefix("diff-turn-").and_then(|n| n.parse().ok());
        match id {
            "diff-turns" => return Some(Kind::ReviewTurns),
            "diff-repositories" => return Some(Kind::ReviewRepositories),
            "diff-branch" => self.pick_review(Key::Branch, cx),
            "diff-tree" => self.pick_review(Key::Tree, cx),
            "diff-tests" => self.toggle_review_tests(cx),
            "diff-repository-all" => self.review_repository(None, cx),
            _ => {
                if let Some(folder) = id.strip_prefix("diff-repository:") {
                    self.review_repository(Some(folder.to_owned()), cx);
                } else if let Some(turn) = turn.or(newest) {
                    self.pick_review(Key::Turn(turn), cx);
                }
            }
        }
        None
    }

    fn review_repository(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        self.review.repository = self.review_key().zip(folder);
        self.review.selection = None;
        self.arrange_review(cx);
    }

    pub(super) fn toggle_review_tests(&mut self, cx: &mut Context<Self>) {
        self.settings.prefs.hide_tests ^= true;
        self.review.selection = None;
        self.save_preferences(cx);
        self.arrange_review(cx);
    }
}
