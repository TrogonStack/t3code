use super::*;
use crate::net::archive::{Action, Group, Item, Reply, Request};
use crate::search::{Query, Subject, match_threads, project_path};
use std::collections::HashMap;

const PAGE_SIZE: usize = 50;
#[derive(Default)]
pub(super) struct Archive {
    query: Option<Entity<TextInput>>,
    scope: Option<Owner>,
    oldest: bool,
    options: bool,
    selected: Option<(Owner, String)>,
    confirming: bool,
    pages: usize,
    servers: HashMap<Owner, Server>,
}

struct Server {
    epoch: u64,
    data: Result<Option<Vec<Group>>, ()>,
}

impl Archive {
    fn collapse(&mut self) {
        self.selected = None;
        self.confirming = false;
        self.options = false;
        self.pages = 1;
    }
}

struct Matches<'a> {
    owner: Owner,
    label: String,
    group: &'a Group,
    items: Vec<&'a Item>,
}

fn date_order(a: i64, b: i64, oldest: bool) -> std::cmp::Ordering {
    if oldest { a.cmp(&b) } else { b.cmp(&a) }
}

fn matching_groups<'a>(
    groups: &'a [Group],
    owner: Owner,
    label: &str,
    query: &str,
    oldest: bool,
) -> Vec<Matches<'a>> {
    let folded = query.to_lowercase();
    let contains = |s: &str| s.to_lowercase().contains(&folded);
    let all = query.is_empty() || contains(label);
    let query = Query::new(query);
    let subjects = groups.iter().flat_map(|group| &group.items);
    let found = match_threads(
        subjects.map(|item| Subject {
            id: &item.id,
            title: &item.title,
            branch: Some(item.branch.as_str()).filter(|branch| !branch.is_empty()),
            project: None,
            environment: None,
            pull_requests: &item.pull_requests,
            usage: Default::default(),
        }),
        &query,
        0,
    );
    let mut found = found.into_iter();
    groups
        .iter()
        .filter_map(|group| {
            let whole = all || contains(&group.title) || contains(&project_path(&group.root));
            let mut items: Vec<_> = group
                .items
                .iter()
                .zip(found.by_ref())
                .filter(|(_, hit)| whole || hit.is_some())
                .map(|(item, _)| item)
                .collect();
            if items.is_empty() {
                return None;
            }
            items.sort_by(|a, b| {
                date_order(a.time, b.time, oldest)
                    .then_with(|| a.title.cmp(&b.title))
                    .then_with(|| a.id.cmp(&b.id))
            });
            Some(Matches {
                owner,
                label: label.into(),
                group,
                items,
            })
        })
        .collect()
}

impl App {
    pub(in crate::app) fn open_archive(&mut self, cx: &mut Context<Self>) {
        let placeholder = self.local("Search archived threads");
        let field = cx.new(|cx| TextInput::new(&placeholder, "", cx));
        cx.subscribe(&field, |this, _, _: &Edited, cx| {
            this.settings.archive.collapse();
            cx.notify();
        })
        .detach();
        let a = &mut self.settings.archive;
        a.query = Some(field);
        a.scope = None;
        a.collapse();
        self.refresh_archive();
    }

    pub(in crate::app) fn archive_disconnected(&mut self, owner: Owner) {
        let a = &mut self.settings.archive;
        a.servers.remove(&owner);
        if a.selected.as_ref().is_some_and(|(id, _)| *id == owner) {
            a.collapse();
        }
    }

    fn refresh_archive(&mut self) {
        self.settings.archive.collapse();
        for idx in 0..self.environments.len() {
            let owner = self.environments[idx].id;
            if self.settings.archive.scope.is_none_or(|id| owner == id) {
                self.archive_request(owner, Action::Load);
            }
        }
    }

    fn archive_request(&mut self, owner: Owner, action: Action) {
        let Some(env) = self
            .environments
            .iter()
            .find(|e| e.id == owner && e.status == Status::Connected && e.access.read)
        else {
            return;
        };
        let epoch = env.access.epoch;
        let a = &mut self.settings.archive;
        let current = a.servers.get(&owner).filter(|s| s.epoch == epoch);
        if current.is_some_and(|s| matches!(s.data, Ok(None))) {
            return;
        }
        if let Action::Unarchive(id) | Action::Delete(id) = &action
            && (!env.access.operate
                || a.selected
                    .as_ref()
                    .is_none_or(|(o, t)| *o != owner || t != id)
                || matches!(action, Action::Delete(_)) && !a.confirming
                || !current
                    .and_then(|s| s.data.as_ref().ok()?.as_ref())
                    .is_some_and(|groups| {
                        groups.iter().any(|g| g.items.iter().any(|i| i.id == *id))
                    })
                || env.rows.iter().any(|r| r.id == *id))
        {
            return;
        }
        a.collapse();
        let data = self
            .commands
            .try_send((owner, Command::Archive(Request { epoch, action })))
            .map(|_| None)
            .map_err(|_| ());
        a.servers.insert(owner, Server { epoch, data });
    }

    pub(in crate::app) fn archive_swiped(&mut self, (owner, id): &swipe::Key, delete: bool) {
        self.settings.archive.selected = Some((*owner, id.clone()));
        self.settings.archive.confirming = delete;
        if !delete {
            self.archive_request(*owner, Action::Unarchive(id.clone()));
        }
    }

    pub(in crate::app) fn receive_archive(
        &mut self,
        owner: Owner,
        reply: Reply,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = self
            .settings
            .archive
            .servers
            .get_mut(&owner)
            .filter(|s| s.epoch == reply.epoch && matches!(s.data, Ok(None)))
        else {
            return;
        };
        if matches!(reply.result, Ok(None)) {
            self.settings.archive.servers.remove(&owner);
            self.archive_request(owner, Action::Load);
        } else {
            server.data = reply.result;
        }
        cx.notify();
    }

    pub(super) fn archive_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let a = &self.settings.archive;
        let query = a
            .query
            .as_ref()
            .map(|input| input.read(cx).text().trim().to_lowercase())
            .unwrap_or_default();
        let mut body = panel().children(a.query.clone());
        let scope = self
            .environments
            .iter()
            .find(|e| Some(e.id) == a.scope)
            .map(name)
            .unwrap_or_else(|| self.local("All environments"));
        let order = self.local(if a.oldest {
            "Oldest first"
        } else {
            "Newest first"
        });
        let options = controls::expandable_row(
            "archive-options",
            self.local("Archived thread options"),
            div().child(scope),
            p.muted(order),
            a.options,
        )
        .on_click(cx.listener(|app, _, window, cx| {
            window.dismiss_virtual_keyboard();
            window.blur(cx);
            let a = &mut app.settings.archive;
            let open = !a.options;
            a.collapse();
            a.options = open;
            cx.notify();
        }));
        body = body.child(p.group().child(options));
        if a.options {
            let mut scopes = p.group();
            for (id, label) in std::iter::once((None, self.local("All environments")))
                .chain(self.environments.iter().map(|e| (Some(e.id), name(e))))
            {
                scopes = scopes.child(
                    p.choice(
                        format!("archive-filter-{id:?}"),
                        label,
                        "",
                        a.scope == id,
                        id.is_some(),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.settings.archive.scope = id;
                        app.settings.archive.collapse();
                        cx.notify();
                    })),
                );
            }
            let mut sort = p.group();
            for (oldest, title) in [(false, "Newest first"), (true, "Oldest first")] {
                sort = sort.child(
                    p.choice(
                        format!("archive-sort-{oldest}"),
                        self.local(title),
                        "",
                        a.oldest == oldest,
                        oldest,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.settings.archive.oldest = oldest;
                        app.settings.archive.collapse();
                        cx.notify();
                    })),
                );
            }
            body = body
                .child(p.section(self.local("Environment"), scopes))
                .child(p.section(self.local("Sort by archived date"), sort));
        }
        body = body.child(
            row_button(
                "archive-refresh",
                self.local("Refresh archived threads").into(),
            )
            .text_color(rgb(p.accent))
            .child(crate::icons::refresh(18., p.accent))
            .child(self.local("Refresh archived threads"))
            .on_click(cx.listener(|app, _, _, cx| {
                app.refresh_archive();
                cx.notify();
            })),
        );
        let mut groups = Vec::new();
        let mut incomplete = false;
        for e in self
            .environments
            .iter()
            .filter(|e| a.scope.is_none_or(|id| id == e.id))
        {
            let label = name(e);
            let status = if e.status != Status::Connected {
                "Disconnected"
            } else if !e.access.read {
                "This connection cannot read threads."
            } else {
                match a
                    .servers
                    .get(&e.id)
                    .filter(|s| s.epoch == e.access.epoch)
                    .map(|s| &s.data)
                {
                    Some(Ok(Some(data))) => {
                        groups.extend(matching_groups(data, e.id, &label, &query, a.oldest));
                        continue;
                    }
                    Some(Ok(None)) => "Loading…",
                    _ => "Could not load or confirm changes. Refresh archived threads.",
                }
            };
            incomplete = true;
            body = body.child(p.muted(format!("{label} · {}", self.local(status))));
        }
        groups.sort_by(|a1, b| {
            date_order(a1.items[0].time, b.items[0].time, a.oldest)
                .then_with(|| a1.group.title.cmp(&b.group.title))
                .then_with(|| (a1.owner, &a1.group.id).cmp(&(b.owner, &b.group.id)))
        });
        if groups.is_empty() && !incomplete {
            let filtered = a.scope.is_some() || !query.is_empty();
            return body
                .child(self.local(if filtered {
                    "No matching threads"
                } else {
                    "No archived threads"
                }))
                .child(p.muted(self.local(if filtered {
                    "Try another search or environment."
                } else {
                    "Threads you archive will appear here."
                })));
        }
        let mut remaining = a.pages * PAGE_SIZE;
        let now = now_ms();
        for Matches {
            owner,
            label,
            group,
            items,
        } in groups
        {
            let mut card = p.group();
            let can_edit = self
                .environments
                .iter()
                .any(|e| e.id == owner && e.access.operate);
            for (idx, item) in items.into_iter().enumerate() {
                if remaining == 0 {
                    if idx > 0 {
                        body = body.child(p.section(format!("{} · {label}", group.title), card));
                    }
                    return body.child(
                        row_button("archive-more", self.local("Show more").into())
                            .child(self.local("Show more"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.settings.archive.pages += 1;
                                cx.notify();
                            })),
                    );
                }
                remaining -= 1;
                let id = item.id.clone();
                let selected = a
                    .selected
                    .as_ref()
                    .is_some_and(|(o, t)| *o == owner && *t == id);
                let detail = if item.branch.is_empty() {
                    label.clone()
                } else {
                    format!("{label} · {}", item.branch)
                };
                let row = p
                    .row(
                        format!("archived-{owner}-{id}"),
                        item.title.clone(),
                        &detail,
                        Some(Icon::Rows.settings("archivebox.fill", p.muted)),
                    )
                    .when(idx > 0, |d| d.border_t_1().border_color(rgb(p.line)))
                    .child(p.muted(relative_time(Some(item.time), now)));
                if !can_edit {
                    card = card.child(row);
                    continue;
                }
                let target = id.clone();
                let row =
                    row.aria_expanded(selected)
                        .on_click(cx.listener(move |app, _, window, cx| {
                            if app.close_swipes(cx) {
                                return;
                            }
                            window.dismiss_virtual_keyboard();
                            window.blur(cx);
                            let a = &mut app.settings.archive;
                            a.selected = (!selected).then(|| (owner, target.clone()));
                            a.confirming = false;
                            cx.notify();
                        }));
                let actions = swipe::Actions {
                    primary: swipe::Act::Unarchive,
                    secondary: Some(swipe::Act::Delete),
                };
                let key = (owner, id.clone());
                card = card.child(self.swipe_row(key, Some(actions), false, p.panel, row, cx));
                if !selected {
                    continue;
                }
                if a.confirming {
                    card = card.child(
                        p.muted(format!(
                            "“{}” will be permanently deleted, including its terminal history.",
                            item.title
                        ))
                        .px(px(14.)),
                    );
                }
                let restore = id.clone();
                let cancel = a.confirming;
                let first = self.local(if cancel { "Cancel" } else { "Unarchive" });
                let delete = self.local("Delete");
                card = card.child(
                    div()
                        .flex()
                        .child(
                            row_button("archive-restore", first.clone().into())
                                .child(first)
                                .text_color(rgb(p.accent))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    if cancel {
                                        app.settings.archive.collapse();
                                    } else {
                                        app.archive_request(
                                            owner,
                                            Action::Unarchive(restore.clone()),
                                        );
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            row_button(
                                if cancel {
                                    "archive-confirm"
                                } else {
                                    "archive-delete"
                                },
                                delete.clone().into(),
                            )
                            .child(delete)
                            .text_color(rgb(0xff4545))
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    if cancel {
                                        app.archive_request(owner, Action::Delete(id.clone()));
                                    } else {
                                        app.settings.archive.confirming = true;
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                );
            }
            body = body.child(p.section(format!("{} · {label}", group.title), card));
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};

    #[gpui::test]
    fn archive_deletion_requires_confirmation_and_routes_to_the_selected_machine(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, rx) = async_channel::unbounded();
        let (_,ref mut cx)=cx.add_window_view(|window,cx|{
            window.resize(gpui::size(px(390.),px(800.)));
            let mut app=App::new(tx,window,cx);
            for id in [1,2]{
                let mut e=Environment::new(id,format!("https://server-{id}.test"));
                e.status=Status::Connected;
                e.access=Access{epoch:id,read:true,operate:id==2,..Default::default()};
                app.environments.push(e);
            }
            app.screen=Screen::SettingsPage(Page::Archive);
            app.open_archive(cx);
            for id in [1,2]{
                assert!(matches!(rx.try_recv(),Ok((owner,Command::Archive(Request{action:Action::Load,..}))) if owner==id));
                let groups=vec![Group{id:"project".into(),title:"Project".into(),root:"/project".into(),items:vec![Item{id:"same".into(),title:"Task".into(),branch:"main".into(),time:0,pull_requests:vec![]}]}];
                app.receive_archive(id,Reply{epoch:id,result:Ok(Some(groups))},cx);
            }
            app
        });
        draw(cx);
        tap(cx, "archived-2-same");
        tap(cx, "archive-delete");
        assert!(rx.is_empty());
        tap(cx, "archive-confirm");
        assert!(
            matches!(rx.try_recv(),Ok((2,Command::Archive(Request{epoch:2,action:Action::Delete(id)}))) if id=="same")
        );
    }
}
