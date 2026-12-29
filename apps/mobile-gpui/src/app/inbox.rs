use super::*;
use crate::search::Candidate;
use crate::{
    icons::Chevron,
    shell_model::{Section, partition},
};
use gpui::Role;
use std::{collections::HashMap, time::Duration};

const FIRST_PAGE: usize = 10;
const NEXT_PAGE: usize = 25;
const FOLDER_PREVIEW_COUNT: usize = 6;
const GUTTER: f32 = 17.5;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use crate::shell_model::Shell;
    use serde_json::json;

    #[gpui::test]
    fn folder_preview_and_launch_use_the_writable_checkout(cx: &mut gpui::TestAppContext) {
        let (commands, _calls) = async_channel::unbounded();
        let (view,ref mut cx)=cx.add_window_view(|window,cx|{
            window.resize(gpui::size(px(390.),px(960.)));
            let mut app=App::new(commands,window,cx);
            app.settings.prefs.boring_sidebar=true;
            for owner in [1,2] {
                let mut shell=Shell::default();
                let threads:Vec<_>=(0..4).map(|i|json!({"id":format!("t{owner}{i}"),"projectId":"p","title":"Task"})).collect();
                shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"Example","workspaceRoot":"/example","repositoryIdentity":{"canonicalKey":"shared"}}],"threads":threads}}));
                let mut env=Environment::new(owner,format!("https://server-{owner}.test"));
                env.status=Status::Connected;
                env.access=Access{read:true,operate:owner==2,..Default::default()};
                env.info=Some(Box::new(crate::environment_settings::Info::decode(&json!({}))));
                env.projects=shell.projects();
                env.rows=shell.rows();
                app.environments.push(env);
            }
            app.screen=Screen::List;
            app.list_dirty=true;
            app
        });
        draw(cx);
        view.update(cx, |app, _| {
            assert_eq!(app.list_rows.iter().filter_map(Item::thread_id).count(), 6);
            assert!(matches!(
                app.list_rows.last(),
                Some(Item::FolderMore { hidden: 2, .. })
            ));
            app.settings.prefs.grouping = settings::Grouping::Separate;
            let split = app.inbox_items("", now_ms()).0;
            assert!(matches!(
                split.first(),
                Some(Item::Folder { target: None, .. })
            ));
            assert_eq!(
                split
                    .iter()
                    .filter(|item| matches!(item, Item::Folder { .. }))
                    .count(),
                2
            );
            app.settings.prefs.grouping = settings::Grouping::Repository;
        });
        tap(cx, "folder-more-1-p");
        view.update(cx, |app, _| {
            assert_eq!(app.list_rows.iter().filter_map(Item::thread_id).count(), 8)
        });
        tap(cx, "folder-more-1-p");
        tap(cx, "folder-1-p");
        assert!(cx.debug_bounds("folder-more-1-p").is_none());
        tap(cx, "folder-new-1-p");
        view.update(cx, |app, _| {
            assert!(matches!(&app.screen,Screen::New{owner:2,project} if project=="p"))
        });
    }

    #[gpui::test]
    fn chats_expand_in_place_and_only_visit_the_visible_conversation(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, calls) = async_channel::unbounded();
        let mut shell = Shell::default();
        let at = "2026-06-01T12:00:00Z";
        let later = "2026-06-01T12:05:00Z";
        let mut threads = vec![
            json!({"id":"second","title":"Short","pinnedAt":at,"pinOrderKey":"w","updatedAt":later,"projectId":"p"}),
            json!({"id":"first","pinnedAt":at,"pinOrderKey":"b","updatedAt":at,
                "title":"Compare the two different layouts for the configuration page","projectId":"p","lastVisitedAt":"2026-05-31T12:00:00Z",
                "latestRunCompletedAt":at,"status":"completed"}),
            json!({"id":"active","title":"Active","updatedAt":later}),
            json!({"id":"busy","title":"Working","status":"running","updatedAt":at}),
            json!({"id":"later","title":"Later","snoozedUntil":"2099-01-01T00:00:00Z"}),
        ];
        threads.extend((0..13).map(|i| {
            json!({"id":format!("settled{i}"),"pinnedAt":at,
            "title":"Quiescent","settledAt":at,"settledOverride":"settled"})
        }));
        shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"Test Project"}],"threads":threads}}));
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://test.invalid".into()));
            app.connecting = Some(1);
            app.apply(
                1,
                Update::Connected(Access {
                    epoch: 3,
                    read: true,
                    operate: true,
                    ..Default::default()
                }),
                cx,
            );
            app.apply(1, Update::Threads(shell.projects(), shell.rows()), cx);
            app
        });
        draw(cx);
        let long = cx.debug_bounds("thread-1-first").unwrap();
        let short = cx.debug_bounds("thread-1-second").unwrap();
        assert_eq!(long.size.width, short.size.width);
        assert_eq!(long.bottom(), short.top());
        assert!(
            (long.size.height - short.size.height - px(23.)).abs() <= px(1.),
            "{long:?} {short:?}"
        );
        view.update(cx, |app, _| {
            assert_eq!(
                app.list_rows
                    .iter()
                    .filter_map(Item::thread_id)
                    .collect::<Vec<_>>(),
                ["first", "second", "active"]
            );
            assert!(matches!(
                &app.list_rows[3..],
                [
                    Item::Header(Section::Working, 1),
                    Item::Header(Section::Snoozed, 1),
                    Item::Header(Section::Settled, 13)
                ]
            ));
            assert_eq!(app.inbox_items("Quiescent", now_ms()).0.len(), 13);
            app.settings.prefs.boring_sidebar = true;
            let folders = app.inbox_items("", now_ms()).0;
            assert!(matches!(
                &folders[2],
                Item::Folder {
                    count: 2,
                    expanded: true,
                    ..
                }
            ));
            assert_eq!(folders[0].thread_id(), Some("first"));
            assert!(matches!(
                folders.last(),
                Some(Item::Header(Section::Settled, 13))
            ));
            app.settings.prefs.boring_sidebar = false;
        });
        tap(cx, "working-shelf");
        assert!(cx.debug_bounds("thread-1-busy").is_some());
        tap(cx, "settled-shelf");
        view.update(cx, |app, _| {
            assert_eq!(app.list_rows.iter().filter_map(Item::thread_id).count(), 14);
            assert!(matches!(app.list_rows.last(), Some(Item::More(3))));
        });
        tap(cx, "thread-1-first");
        assert!(matches!(calls.try_recv(),Ok((1,Command::Open(id))) if id=="first"));
        assert!(calls.is_empty());
        view.update(cx,|app,cx| {
            app.active = false;
            app.apply(1,Update::Transcript("first".into(),vec![]),cx);
            assert!(calls.is_empty());
            app.active = true;
            app.record_visit(cx);
            app.apply(1,Update::Threads(shell.projects(),shell.rows()),cx);
            let (1,Command::Visit(visit)) = calls.try_recv().unwrap() else {panic!("visit")};
            assert!(visit.opened);
            assert_eq!(Some(visit.at),crate::shell_model::timestamp_ms(at));
            assert!(calls.is_empty());
            app.apply(1,Update::Visited(visit),cx);
            assert_eq!(app.environments[0].rows.iter().find(|r|r.id=="first").unwrap().state,None);
            for (sequence, patch) in [
                (1,json!({"updatedAt":later,"lastVisitedAt":at,"status":"running","latestRunCompletedAt":null})),
                (2,json!({"latestRunCompletedAt":later,"status":"completed"})),
            ] {
                shell.apply(&json!({"kind":"thread.patched","sequence":sequence,"location":"active","threadId":"first","patch":patch}));
                app.apply(1,Update::Threads(shell.projects(),shell.rows()),cx);
                if sequence==1 {assert!(calls.is_empty());}
            }
            let (1,Command::Visit(visit)) = calls.try_recv().unwrap() else {panic!("completion")};
            assert!(!visit.opened);
            assert_eq!(Some(visit.at),crate::shell_model::timestamp_ms(later));
            shell.apply(&json!({"kind":"thread.patched","sequence":3,"location":"active","threadId":"first",
                "patch":{"lastVisitedAt":"2026-06-01T12:04:59.999Z"}}));
            app.apply(1,Update::Threads(shell.projects(),shell.rows()),cx);
            app.apply(1,Update::Visited(visit),cx);
            assert!(calls.is_empty());
            assert_eq!(app.environments[0].rows.iter().find(|r|r.id=="first").unwrap().state,Some("Done"));
        });
        draw(cx);
        tap(cx, "back");
        assert!(cx.debug_bounds("thread-1-busy").is_some());
    }
}

#[derive(Default)]
pub(super) struct VisitTracker {
    sent: Option<i64>,
    sent_at: i64,
    timer: Option<(i64, gpui::Task<()>)>,
}

impl VisitTracker {
    pub(super) fn disconnected(&mut self, row: Option<&ThreadRow>) {
        self.timer = None;
        if self.sent > row.and_then(|row| row.last_visited_ms)
            && !row.is_some_and(|row| {
                row.completed_ms.is_some()
                    && row.last_visited_ms == row.completed_ms.map(|ms| ms - 1)
            })
        {
            // Retry an unconfirmed visit with the next live transcript.
            self.sent = row.and_then(|row| row.last_visited_ms);
            self.sent_at = 0;
        }
    }
}

impl App {
    pub(super) fn record_visit(&mut self, cx: &mut Context<Self>) {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        if !self.active || self.transcript.is_none() || self.thread_error.is_some() {
            return;
        }
        let Some(env) = self.environments.iter().find(|env| env.id == *owner) else {
            return;
        };
        if env.status != Status::Connected || !env.access.read || !env.access.operate {
            return;
        }
        let Some(row) = env.rows.iter().find(|r| &r.id == id && r.tracks_visits) else {
            return;
        };
        let now = now_ms();
        let wake = row.woke_ms(now);
        let Some(at) = row.visit_ms.max(wake) else {
            return;
        };
        let mut next = row
            .snoozed_until_ms
            .filter(|&due| due > now && wake.is_none());
        let opened = self.visit.sent.is_none();
        let seen = self.visit.sent.max(row.last_visited_ms);
        // A visit goes to all shell subscribers. Coalesce streaming changes, but
        // let a new completion or wake clear as soon as the reader sees it.
        if opened || Some(at) > seen {
            let due = self.visit.sent_at + 60_000;
            if opened || row.completed_ms.max(wake) > seen || now >= due {
                let visit = crate::net::Visit {
                    epoch: env.access.epoch,
                    id: id.clone(),
                    at,
                    previous: row.last_visited_ms,
                    opened,
                };
                if self
                    .commands
                    .try_send((*owner, Command::Visit(visit)))
                    .is_ok()
                {
                    self.visit.sent = Some(at);
                    self.visit.sent_at = now;
                }
            } else {
                next = Some(next.map_or(due, |at| at.min(due)));
            }
        } else {
            // Keep a manual mark-unread sticky until newer activity arrives.
            self.visit.sent = seen;
        }
        if self.visit.timer.as_ref().map(|(at, _)| *at) != next {
            self.visit.timer = next.map(|due| {
                (
                    due,
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis((due - now) as u64))
                            .await;
                        let _ = this.update(cx, |app, cx| {
                            app.visit.timer = None;
                            app.record_visit(cx);
                        });
                    }),
                )
            });
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    scope: (Option<Owner>, Option<String>, String),
    show_all: std::collections::HashSet<(Owner, String)>,
    extra: usize,
    next_change: Option<i64>,
    timer: Option<(i64, gpui::Task<()>)>,
    found: Vec<(Owner, String)>,
    hold_at: Option<i64>,
}

impl State {
    /// Later servers may still reorder a moment after the first answer, then rows hold still.
    pub(super) fn answered(&mut self, now: i64) {
        self.hold_at.get_or_insert(now + 250);
    }

    pub(super) fn search_changed(&mut self, waiting: bool) {
        self.found.clear();
        self.hold_at = (!waiting).then_some(0);
    }
}

#[derive(PartialEq)]
pub(super) enum Item {
    Thread(Owner, Box<ThreadRow>, Section),
    Header(Section, usize),
    Folder {
        owner: Owner,
        project: String,
        title: String,
        count: usize,
        expanded: bool,
        target: Option<(Owner, String)>,
    },
    FolderMore {
        owner: Owner,
        project: String,
        hidden: usize,
    },
    More(usize),
}

impl Item {
    fn same_anchor(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Thread(a, left, _), Self::Thread(b, right, _)) => a == b && left.id == right.id,
            (Self::Header(a, _), Self::Header(b, _)) => a == b,
            (
                Self::Folder {
                    owner: a,
                    project: left,
                    ..
                },
                Self::Folder {
                    owner: b,
                    project: right,
                    ..
                },
            ) => a == b && left == right,
            (Self::More(_), Self::More(_)) => true,
            (
                Self::FolderMore {
                    owner: a,
                    project: left,
                    ..
                },
                Self::FolderMore {
                    owner: b,
                    project: right,
                    ..
                },
            ) => a == b && left == right,
            _ => false,
        }
    }

    #[cfg(test)]
    pub(super) fn thread_id(&self) -> Option<&str> {
        match self {
            Self::Thread(_, row, _) => Some(&row.id),
            _ => None,
        }
    }
}

pub(super) fn observe(old: &[ThreadRow], rows: &mut [ThreadRow], now: i64) {
    let previous: HashMap<_, _> = old.iter().map(|r| (r.id.as_str(), r)).collect();
    for row in rows {
        if let Some(prior) = previous.get(row.id.as_str()) {
            row.observe(prior, now);
        }
    }
}

impl settings::Preferences {
    fn expanded(&self, section: Section) -> bool {
        match section {
            Section::Pinned | Section::Active => true,
            Section::Working => self.working_expanded,
            Section::Snoozed => self.snoozed_expanded,
            Section::Settled => self.settled_expanded,
        }
    }
}

impl App {
    fn inbox_items(&self, query: &str, now: i64) -> (Vec<Item>, Option<i64>) {
        let prefs = &self.settings.prefs;
        let linked = crate::shell_model::Delegations::new(
            self.environments.iter().flat_map(|env| &env.rows),
            self.environments
                .iter()
                .any(|env| env.info.as_ref().is_some_and(|info| info.hides_tags)),
        );
        let scoped = self.scoped().flat_map(|env| {
            let members = self
                .project
                .as_deref()
                .map(|id| prefs.grouping.members(&env.projects, id));
            env.rows
                .iter()
                .filter_map(|row| linked.listed(row))
                .filter(move |row| {
                    members
                        .as_ref()
                        .is_none_or(|ids| ids.contains(row.project_id.as_str()))
                })
                .map(|row| (env.id, row))
        });
        let ordered = partition(scoped, now, prefs.working() && !prefs.boring_sidebar);
        let next = ordered
            .iter()
            .flat_map(|(_, _, row)| [row.snoozed_until_ms, row.working_until_ms])
            .flatten()
            .filter(|&at| at > now)
            .min();
        let item = |&(section, owner, row): &(Section, Owner, &ThreadRow)| {
            let mut displayed = Box::new(row.clone());
            displayed.pinned = section == Section::Pinned;
            Item::Thread(owner, displayed, section)
        };
        if !query.is_empty() {
            let hits: HashMap<_, _> = self.scoped().map(|env| (env.id, &env.results)).collect();
            let names: HashMap<_, _> = self
                .environments
                .iter()
                .filter(|_| self.environments.len() > 1)
                .map(|env| (env.id, super::thread_filters::name(env)))
                .collect();
            let found = Results::rank_scoped(
                ordered.iter().map(|entry| Candidate {
                    item: entry,
                    thread: entry.2,
                    results: hits[&entry.1],
                    environment: names.get(&entry.1).copied(),
                }),
                query,
                now,
            );
            return (found.into_iter().map(item).collect(), next);
        }
        let mut items = Vec::new();
        for rows in ordered.chunk_by(|a, b| a.0 == b.0) {
            let section = rows[0].0;
            if section == Section::Active && prefs.boring_sidebar {
                let mut aliases = HashMap::new();
                let mut bases = HashMap::new();
                let mut representatives = HashMap::new();
                let mut targets = HashMap::new();
                for env in self.scoped() {
                    bases.insert(env.id, env.base.as_str());
                    for group in prefs.grouping.groups(&env.projects) {
                        let first = group[0];
                        // Only canonical repositories can join across machines. Project IDs
                        // and missing repository-relative paths are local to a checkout.
                        let identity =
                            first
                                .repository
                                .as_ref()
                                .and_then(|repo| match prefs.grouping {
                                    settings::Grouping::Repository => {
                                        Some((repo.key.as_str(), None))
                                    }
                                    settings::Grouping::Path => repo
                                        .relative
                                        .as_deref()
                                        .map(|path| (repo.key.as_str(), Some(path))),
                                    settings::Grouping::Separate => None,
                                });
                        let local = (env.id, first.id.as_str(), first.title.as_str());
                        let folder = identity
                            .map_or(local, |key| *representatives.entry(key).or_insert(local));
                        let key = (folder.0, folder.1);
                        if let std::collections::hash_map::Entry::Vacant(slot) = targets.entry(key)
                            && let Some(target) =
                                group.iter().find(|p| env.eligible_project(&p.id).is_some())
                        {
                            slot.insert((env.id, target.id.clone()));
                        }
                        for member in group {
                            aliases.insert((env.id, member.id.as_str()), folder);
                        }
                    }
                }
                let mut indices = HashMap::new();
                let mut folders = Vec::new();
                for entry @ &(_, owner, row) in rows {
                    let (owner, id, title) = aliases
                        .get(&(owner, row.project_id.as_str()))
                        .copied()
                        .unwrap_or((owner, &row.project_id, &row.project));
                    let index = *indices.entry((owner, id)).or_insert_with(|| {
                        folders.push((owner, id, title, Vec::new()));
                        folders.len() - 1
                    });
                    folders[index].3.push(entry);
                }
                for (owner, id, title, children) in folders {
                    let expanded = !prefs
                        .collapsed_folders
                        .contains(&(bases[&owner].to_owned(), id.to_owned()));
                    items.push(Item::Folder {
                        owner,
                        project: id.to_owned(),
                        title: if title.is_empty() {
                            self.local("Other")
                        } else {
                            title.to_owned()
                        },
                        count: children.len(),
                        expanded,
                        target: targets.remove(&(owner, id)),
                    });
                    if expanded {
                        let count = children.len();
                        let show_all = self.inbox.show_all.contains(&(owner, id.to_owned()));
                        let take = if show_all {
                            count
                        } else {
                            FOLDER_PREVIEW_COUNT
                        };
                        items.extend(children.into_iter().take(take).map(item));
                        if count > FOLDER_PREVIEW_COUNT {
                            items.push(Item::FolderMore {
                                owner,
                                project: id.to_owned(),
                                hidden: count.saturating_sub(take),
                            });
                        }
                    }
                }
                continue;
            }
            if matches!(
                section,
                Section::Working | Section::Snoozed | Section::Settled
            ) {
                items.push(Item::Header(section, rows.len()));
                if !prefs.expanded(section) {
                    continue;
                }
            }
            let limit = if section == Section::Settled {
                FIRST_PAGE + self.inbox.extra
            } else {
                rows.len()
            };
            items.extend(rows.iter().take(limit).map(item));
            if rows.len() > limit {
                items.push(Item::More((rows.len() - limit).min(NEXT_PAGE)));
            }
        }
        if prefs.boring_sidebar
            && let (Some(owner), Some(project)) = (self.filter, self.project.as_ref())
            && !items.iter().any(|i| matches!(i, Item::Folder { .. }))
            && let Some(env) = self.scoped().find(|e| e.id == owner)
            && let Some(group) = prefs
                .grouping
                .groups(&env.projects)
                .into_iter()
                .find(|g| g.iter().any(|p| p.id == *project))
        {
            let first = group[0];
            let target = group
                .iter()
                .find(|p| env.eligible_project(&p.id).is_some())
                .map(|p| (owner, p.id.clone()));
            let index = items.partition_point(|i| matches!(i, Item::Thread(_, _, Section::Pinned)));
            items.insert(
                index,
                Item::Folder {
                    owner,
                    project: first.id.clone(),
                    title: first.title.clone(),
                    count: 0,
                    expanded: true,
                    target,
                },
            );
        }
        (items, next)
    }

    pub(super) fn refresh_list_rows(&mut self, query: &str, now: i64, cx: &mut Context<Self>) {
        if self.list_dirty || self.inbox.next_change.is_some_and(|at| at <= now) {
            self.list_dirty = false;
            let scope = (self.filter, self.project.clone(), query.trim().to_owned());
            if scope != self.inbox.scope {
                self.inbox.scope = scope;
                self.inbox.extra = 0;
            }
            let (mut items, next) = self.inbox_items(query.trim(), now);
            if !query.trim().is_empty() {
                let key = |item: &Item| match item {
                    Item::Thread(owner, row, _) => Some((*owner, row.id.clone())),
                    _ => None,
                };
                if self.inbox.hold_at.is_some_and(|at| at <= now) {
                    let shown: Vec<_> = self.inbox.found.drain(..).map(Some).collect();
                    items = crate::search::hold_order(items, &shown, key);
                }
                self.inbox.found = items.iter().filter_map(key).collect();
            }
            self.inbox.next_change = next;
            if self.list_rows.len() == items.len()
                && self
                    .list_rows
                    .iter()
                    .zip(&items)
                    .all(|(a, b)| a.same_anchor(b))
            {
                // Streaming or a read receipt can change one row's height.
                // Throwing out all measured heights makes a drag jump.
                for (index, (old, new)) in self.list_rows.iter_mut().zip(items).enumerate() {
                    if *old != new {
                        *old = new;
                        self.list_scroll.remeasure_items(index..index + 1);
                    }
                }
            } else {
                let mut top = self.list_scroll.logical_scroll_top();
                if top != gpui::ListOffset::default() {
                    if let Some(anchor) = self.list_rows.get(top.item_ix)
                        && let Some(index) = items.iter().position(|item| item.same_anchor(anchor))
                    {
                        top.item_ix = index;
                    } else {
                        top = gpui::ListOffset::default();
                    }
                }
                self.list_rows = items;
                self.list_scroll
                    .reset_with_uniform_height(self.list_rows.len(), px(64.));
                self.list_scroll.scroll_to(top);
            }
        }
        // A snooze can expire between minute ticks without another message on the socket.
        let minute = now + 60_000 - now.rem_euclid(60_000);
        let mut at = self.inbox.next_change.unwrap_or(minute).min(minute);
        // Only the first minute of an on-screen run displays seconds. Keep
        // idle lists and collapsed shelves on the slower relative-time clock.
        let top = self.list_scroll.logical_scroll_top().item_ix;
        let visible = (f32::from(self.list_scroll.viewport_bounds().size.height).max(844.) / 28.)
            as usize
            + 2;
        for item in self.list_rows.iter().skip(top).take(visible) {
            let Item::Thread(_, row, Section::Pinned | Section::Active | Section::Working) = item
            else {
                continue;
            };
            let started = match row.state {
                Some("Working" | "Setting up" | "Goal") => row.working_since_ms,
                Some("Waiting") => row.completed_ms,
                _ => None,
            };
            if let Some(start) = started {
                let elapsed = (now - start).max(0);
                let unit = if elapsed < 60_000 { 1_000 } else { 60_000 };
                at = at.min(now + unit - elapsed % unit);
            }
        }
        if self.inbox.timer.as_ref().is_none_or(|(due, _)| *due != at) {
            self.inbox.timer = Some((
                at,
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis((at - now) as u64))
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.inbox.timer = None;
                        if app.screen == Screen::List {
                            cx.notify();
                        }
                    });
                }),
            ));
        }
    }

    fn shelf_header(
        &self,
        section: Section,
        count: usize,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let (id, title) = match section {
            Section::Working => ("working-shelf", "Working"),
            Section::Snoozed => ("snoozed-shelf", "Snoozed"),
            Section::Settled => ("settled-shelf", "Settled"),
            _ => unreachable!(),
        };
        let expanded = self.settings.prefs.expanded(section);
        let muted = self.settings.prefs.appearance.palette().muted;
        div()
            .id(id)
            .debug_selector(|| id.into())
            .role(Role::Button)
            .aria_label(format!("{} {count}", self.local(title)))
            .aria_expanded(expanded)
            .w_full()
            .flex()
            .items_center()
            .gap(px(7.))
            .px(px(GUTTER))
            .min_h(px(28.))
            .text_color(rgb(muted))
            .text_size(px(13.))
            .child(
                div()
                    .flex_1()
                    .font_weight(crate::MEDIUM)
                    .child(self.local(title)),
            )
            .child(count.to_string())
            .child(Chevron::Section { expanded }.render(muted))
            .on_click(cx.listener(move |this, _, _, cx| {
                let prefs = &mut this.settings.prefs;
                match section {
                    Section::Working => prefs.working_expanded = !expanded,
                    Section::Snoozed => prefs.snoozed_expanded = !expanded,
                    Section::Settled => prefs.settled_expanded = !expanded,
                    _ => return,
                }
                this.save_preferences(cx);
            }))
            .into_any_element()
    }

    pub(super) fn thread_row(
        &self,
        index: usize,
        now: i64,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let palette = self.settings.prefs.appearance.palette();
        let (owner, row, section) = match &self.list_rows[index] {
            Item::Thread(owner, row, section) => (*owner, row, *section),
            Item::Header(section, count) => return self.shelf_header(*section, *count, cx),
            Item::FolderMore {
                owner,
                project,
                hidden,
            } => {
                let key = (*owner, project.clone());
                let id = format!("folder-more-{owner}-{project}");
                let title = if *hidden == 0 {
                    self.local("Show less")
                } else {
                    format!("Show {hidden} more")
                };
                return div()
                    .id(id.clone())
                    .debug_selector(|| id)
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .aria_expanded(*hidden == 0)
                    .w_full()
                    .flex()
                    .items_center()
                    .min_h(px(36.))
                    .pl(px(45.))
                    .text_size(px(14.))
                    .text_color(rgb(palette.muted))
                    .child(title)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if !app.inbox.show_all.remove(&key) {
                            app.inbox.show_all.insert(key.clone());
                        }
                        app.list_dirty = true;
                        cx.notify();
                    }))
                    .into_any_element();
            }
            Item::Folder {
                owner,
                project,
                title,
                count,
                expanded,
                target,
            } => {
                let owner = *owner;
                let project = project.clone();
                let expanded = *expanded;
                let new_thread = target.clone().map(|(target_owner, target_project)| {
                    let id = format!("folder-new-{owner}-{project}");
                    div()
                        .id(id.clone())
                        .debug_selector(|| id)
                        .role(Role::Button)
                        .aria_label(format!("New thread in {title}"))
                        .size(px(44.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::icons::Icon::Plus.settings("plus", palette.muted))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if app.scoped().any(|env| {
                                env.id == target_owner
                                    && env.eligible_project(&target_project).is_some()
                            }) {
                                app.begin_thread(target_owner, target_project.clone(), cx);
                            }
                        }))
                });
                let id = format!("folder-{owner}-{project}");
                let header = div()
                    .id(id.clone())
                    .debug_selector(|| id)
                    .role(Role::Button)
                    .aria_expanded(expanded)
                    .aria_label(format!("{title} {count}"))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .pl(px(GUTTER))
                    .min_h(px(44.))
                    .text_color(rgb(palette.text))
                    .text_size(px(16.))
                    .child(crate::icons::Icon::Projects.settings("folder", palette.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(crate::MEDIUM)
                            .child(title.clone()),
                    )
                    .when(!expanded, |d| d.child(count.to_string()))
                    .when(*count > 0, |d| {
                        d.child(Chevron::Section { expanded }.render(palette.muted))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let Some(env) = this.environments.iter().find(|e| e.id == owner)
                                else {
                                    return;
                                };
                                let key = (env.base.clone(), project.clone());
                                let collapsed = &mut this.settings.prefs.collapsed_folders;
                                if !collapsed.remove(&key) {
                                    collapsed.insert(key);
                                }
                                this.save_preferences(cx);
                            }))
                    });
                return div()
                    .flex()
                    .w_full()
                    .pr(px(10.))
                    .items_center()
                    .child(header)
                    .children(new_thread)
                    .into_any_element();
            }
            Item::More(count) => {
                let muted = rgb(palette.muted);
                return div()
                    .id("settled-more")
                    .debug_selector(|| "settled-more".into())
                    .role(Role::Button)
                    .w_full()
                    .min_h(px(32.))
                    .px(px(GUTTER))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(muted)
                    .text_size(px(14.))
                    .child(Chevron::ShowMore.render(palette.muted))
                    .child(
                        self.local("Show {count} more")
                            .replace("{count}", &count.to_string()),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.inbox.extra += NEXT_PAGE;
                        this.list_dirty = true;
                        cx.notify();
                    }))
                    .into_any_element();
            }
        };
        let Some(env) = self.environments.iter().find(|env| env.id == owner) else {
            return gpui::Empty.into_any_element();
        };
        let slim = matches!(section, Section::Snoozed | Section::Settled);
        let id = row.id.clone();
        let title = row.title.clone();
        let last = !self.list_rows[index + 1..]
            .iter()
            .any(|item| matches!(item, Item::Thread(..)));
        let key = format!("thread-{owner}-{id}");
        let swipe = (owner, id.clone());
        let actions = swipe::thread_actions(env, row, section, now);
        let content = div()
            .id(key.clone())
            .debug_selector(move || key)
            .role(Role::Button)
            .aria_label(title.clone())
            .w_full()
            .child(
                div()
                    .flex()
                    .px(px(GUTTER))
                    .when(slim, |d| d.min_h(px(44.)).items_center())
                    .when(!slim, |d| d.py(px(8.75)))
                    .child(self.thread_row_content(row, env, now, slim, cx)),
            )
            .when(!slim && !last, |d| {
                d.child(
                    div()
                        .ml(px(GUTTER))
                        .h(px(1.))
                        .bg(rgb(palette.line).opacity(0.7)),
                )
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if this.close_swipes(cx) {
                    return;
                }
                window.dismiss_virtual_keyboard();
                window.blur(cx);
                this.remember_query(cx);
                this.open(owner, id.clone(), title.clone(), cx);
            }));
        let menu = super::popup::Kind::Row(owner, row.id.clone());
        let content = self.opens_popup(content, menu, true, cx);
        self.swipe_row(swipe, actions, slim, palette.bg, content, cx)
            .into_any_element()
    }
}
