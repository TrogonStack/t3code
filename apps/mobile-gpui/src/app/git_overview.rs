//! The Git overview sheet: a folder's branch, what can be done with it and where its other
//! sheets open from.
use super::thread_git::GIT;
use super::thread_sheet::{Kind, card, fit, text};
use super::*;
use crate::icons;
use crate::net::git_reads::{self, Data, Read, Reply};
use crate::net::thread_git::{Act, Action, Follow, Publish, Status, Term, View, Watched};
use gpui::{Div, Stateful};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct State {
    pub(super) refreshing: bool,
    /// What the server was last asked to keep sending.
    sent: Option<(Owner, Follow)>,
    pub(super) statuses: HashMap<Watched, Result<Arc<Status>, String>>,
}

impl State {
    pub(super) fn reopened(&mut self) {
        *self = Self {
            sent: self.sent.take(),
            ..Default::default()
        };
    }
}

#[derive(Default)]
pub(super) struct Row {
    pub(super) id: String,
    pub(super) icon: &'static str,
    pub(super) label: String,
    pub(super) description: Option<String>,
    pub(super) detail: Option<String>,
    pub(super) disabled: bool,
}

pub(super) fn list_row(row: Row, p: appearance::Palette) -> Stateful<Div> {
    let Row {
        id,
        icon,
        label,
        description,
        detail,
        disabled,
    } = row;
    let words = [Some(&label), description.as_ref(), detail.as_ref()];
    let words: Vec<&str> = words.into_iter().flatten().map(String::as_str).collect();
    let tall = if description.is_some() { 63. } else { 49. };
    div()
        .id(SharedString::from(id.clone()))
        .debug_selector(move || id)
        .role(gpui::Role::Button)
        .aria_label(words.join(", "))
        .min_h(px(fit(tall)))
        .px(px(fit(14.)))
        .py(px(fit(10.5)))
        .flex()
        .items_center()
        .gap(px(fit(10.5)))
        .when(disabled, |d| d.opacity(0.45))
        .when(!disabled, |d| d.active(move |d| d.bg(rgb(p.subtle))))
        .child(
            div()
                .flex_none()
                .size(px(fit(21.)))
                .flex()
                .items_center()
                .justify_center()
                .child(icons::feed(icon, fit(22.), p.text)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(fit(3.5)))
                .child(text(16., 23., p.text).child(label))
                .children(description.map(|words| text(13., 17., p.muted).child(words))),
        )
        .children(detail.map(|detail| {
            text(13., 17., p.muted)
                .flex_none()
                .max_w(gpui::relative(0.4))
                .truncate()
                .child(detail)
        }))
        .child(icons::Chevron::Disclosure.render(p.tertiary))
}

pub(super) fn list_section(title: Option<String>, p: appearance::Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(fit(7.)))
        .children(title.map(|title| {
            text(13., 17., p.muted)
                .px(px(fit(7.)))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(title)
        }))
}

pub(super) fn footnote(words: String, p: appearance::Palette) -> Div {
    text(13., 17., p.muted)
        .px(px(fit(14.)))
        .py(px(fit(10.5)))
        .child(words)
}

/// Why committing, pushing and the merge request cannot run now, in the order the sheet lists them.
fn steps(status: &Status, busy: bool) -> [(Act, Option<&'static str>); 3] {
    let blocked = |reasons: &[(bool, &'static str)]| {
        let running = (busy, "Git action in progress.");
        std::iter::once(&running)
            .chain(reasons)
            .find(|(applies, _)| *applies)
            .map(|(_, reason)| *reason)
    };
    let nowhere = !status.upstream && !status.origin;
    let commit = blocked(&[(
        !status.dirty,
        "Worktree is clean. Make changes before committing.",
    )]);
    let push = blocked(&[
        (
            status.branch.is_none(),
            "Detached HEAD: checkout a branch before pushing.",
        ),
        (
            status.dirty,
            "Commit or stash local changes before pushing.",
        ),
        (
            status.behind > 0,
            "Branch is behind upstream. Pull/rebase before pushing.",
        ),
        (nowhere, "Add an \"origin\" remote before pushing."),
        (status.ahead == 0, "No local commits to push."),
    ]);
    let request = if status.request.is_some() {
        (Act::Open, blocked(&[]))
    } else {
        let reasons = [
            (
                status.branch.is_none(),
                status.term.pick([
                    "Detached HEAD: checkout a branch before creating a PR.",
                    "Detached HEAD: checkout a branch before creating an MR.",
                    "Detached HEAD: checkout a branch before creating a change request.",
                ]),
            ),
            (
                nowhere,
                status.term.pick([
                    "Add an \"origin\" remote before creating a PR.",
                    "Add an \"origin\" remote before creating an MR.",
                    "Add an \"origin\" remote before creating a change request.",
                ]),
            ),
            (
                status.ahead_of_default.unwrap_or(status.ahead) == 0,
                status.term.pick([
                    "No local commits to include in a PR.",
                    "No local commits to include in an MR.",
                    "No local commits to include in a change request.",
                ]),
            ),
            (
                status.behind > 0,
                status.term.pick([
                    "Branch is behind upstream. Pull/rebase before creating a PR.",
                    "Branch is behind upstream. Pull/rebase before creating an MR.",
                    "Branch is behind upstream. Pull/rebase before creating a change request.",
                ]),
            ),
        ];
        (Act::Run(Publish::CreatePr), blocked(&reasons))
    };
    [
        (Act::Run(Publish::Commit), commit),
        (Act::Run(Publish::Push), push),
        request,
    ]
}

impl App {
    pub(super) fn open_git_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_thread.git.target = None;
        self.open_thread.git.repositories.folded();
        let worktree = self.thread_detail().and_then(|detail| {
            let facts = &detail.facts;
            facts.worktree.clone().filter(|_| facts.tracked_folders > 0)
        });
        if let Some(worktree) = worktree {
            self.read_git(worktree, Read::TaskFolder);
        }
        self.open_thread_sheet(Kind::GitOverview, window, cx);
    }

    /// The folder the open sheets act on.
    pub(super) fn sheet_folder(&self) -> Option<&str> {
        match &self.open_thread.git.target {
            Some(target) => Some(&target.cwd),
            None => self.thread_folder(),
        }
    }

    pub(super) fn read_git(&self, cwd: String, read: Read) -> bool {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return false;
        };
        let Some(env) = self.thread_env() else {
            return false;
        };
        let request = git_reads::Request {
            epoch: env.access.epoch,
            thread: id.clone(),
            cwd,
            read,
        };
        self.commands
            .try_send((*owner, Command::GitRead(request)))
            .is_ok()
    }

    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.sheet_folder().map(str::to_owned) else {
            return;
        };
        if !self.open_thread.git.overview.refreshing && self.read_git(cwd, Read::Refresh) {
            self.open_thread.git.overview.refreshing = true;
            cx.notify();
        }
    }

    fn git_follow(&self) -> Option<(Owner, Follow)> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        self.open_thread.sheet.as_ref()?;
        let env = self.thread_env()?;
        let watch = |cwd: &str, view| Watched {
            cwd: cwd.to_owned(),
            view,
        };
        let mut folders: Vec<Watched> = Vec::new();
        for kind in self.thread_sheets() {
            match (kind, &self.open_thread.git.target) {
                (Kind::GitOverview, Some(target)) => folders.push(watch(&target.cwd, View::Whole)),
                (Kind::GitOverview, None) => folders.extend(
                    self.repository_rows()
                        .iter()
                        .map(|row| watch(&row.cwd, View::Row)),
                ),
                (Kind::GitCommit, _) => {
                    folders.extend(self.sheet_folder().map(|cwd| watch(cwd, View::Files)))
                }
                _ => {}
            }
        }
        let follow = Follow {
            epoch: env.access.epoch,
            thread: id.clone(),
            folders,
        };
        (!follow.folders.is_empty()).then_some((*owner, follow))
    }

    /// Asks the server for the folders the open sheets show, and for nothing once they close.
    pub(super) fn follow_git(&mut self) {
        if self.open_thread.sheet.is_none() && self.open_thread.git.overview.sent.is_none() {
            return;
        }
        let connected = self.thread_env().is_some();
        let wanted = self.git_follow();
        let git = &mut self.open_thread.git;
        if !connected {
            git.overview.sent = None;
            git.overview.refreshing = false;
            git.repositories.disconnected();
            git.branches.disconnected();
            return;
        }
        if git.overview.sent == wanted {
            return;
        }
        let watched = wanted.as_ref().map(|(_, follow)| &follow.folders);
        git.overview
            .statuses
            .retain(|folder, _| watched.is_some_and(|watched| watched.contains(folder)));
        let last = std::mem::replace(&mut git.overview.sent, wanted.clone());
        let left = last
            .filter(|(owner, _)| wanted.as_ref().is_none_or(|(next, _)| next != owner))
            .map(|(owner, follow)| {
                let folders = Vec::new();
                (owner, Follow { folders, ..follow })
            });
        for (owner, follow) in left.into_iter().chain(wanted) {
            let sent = self.commands.try_send((owner, Command::GitWatch(follow)));
            if sent.is_err() {
                self.open_thread.git.overview.sent = None;
            }
        }
    }

    /// Starts the subscription for the files to commit over after it failed.
    pub(super) fn ask_for_files_again(&mut self) {
        let overview = &mut self.open_thread.git.overview;
        let Some((owner, follow)) = overview.sent.take() else {
            return;
        };
        overview
            .statuses
            .retain(|watched, _| watched.view != View::Files);
        let folders = Vec::new();
        let none = Follow { folders, ..follow };
        if self
            .commands
            .try_send((owner, Command::GitWatch(none)))
            .is_ok()
        {
            self.follow_git();
        }
    }

    pub(super) fn receive_folder(
        &mut self,
        owner: Owner,
        thread: &str,
        watched: Watched,
        status: Result<Arc<Status>, String>,
    ) {
        let overview = &mut self.open_thread.git.overview;
        let wanted = overview.sent.as_ref().is_some_and(|(known, follow)| {
            *known == owner && follow.thread == thread && follow.folders.contains(&watched)
        });
        if wanted {
            overview.statuses.insert(watched, status);
            self.follow_commit_branch();
        }
    }

    pub(super) fn receive_git_read(&mut self, owner: Owner, reply: Reply, cx: &mut Context<Self>) {
        let Reply { request, result } = reply;
        if !matches!(&self.screen, Screen::Thread { owner: known, id, .. }
            if *known == owner && *id == request.thread)
        {
            return;
        }
        match request.read {
            Read::Refresh => self.open_thread.git.overview.refreshing = false,
            Read::Branches { cursor } => self.open_thread.git.branches.receive(
                cursor,
                match result {
                    Ok(Data::Branches(page)) => Some(page),
                    _ => None,
                },
            ),
            Read::Folders { .. } | Read::TaskFolder | Read::AddRepository(_) => {
                self.receive_repositories(request.read, result, cx)
            }
        }
        cx.notify();
    }

    fn git_state(&self, status: Option<&Status>) -> String {
        let Some(status) = status else {
            return self.local("Loading branch status…");
        };
        if !status.repo {
            return self.local("Not a git repository");
        }
        let mut parts = vec![if status.dirty {
            self.local_count("{count} files changed", status.changed as i64)
        } else {
            self.local("Clean")
        }];
        if status.ahead > 0 {
            parts.push(self.local_count("{count} ahead", status.ahead as i64));
        }
        if status.behind > 0 {
            parts.push(self.local_count("{count} behind", status.behind as i64));
        }
        parts.extend(self.request_state(status));
        parts.join(" · ")
    }

    fn request_state(&self, status: &Status) -> Option<String> {
        let request = status.request.as_ref()?;
        let words = self.local(status.term.pick([
            "PR #{number} open",
            "MR #{number} open",
            "change request #{number} open",
        ]));
        Some(words.replace("{number}", &request.number.to_string()))
    }

    pub(super) fn git_heading(&self) -> (String, String) {
        let status = self.target_status().map(Arc::as_ref);
        let detached = || self.local("Detached HEAD");
        let branch = status.and_then(|status| status.branch.clone());
        if let Some(target) = &self.open_thread.git.target {
            let state = self.git_state(status);
            let subtitle = match status {
                Some(status) if status.repo => {
                    format!("{} · {state}", branch.unwrap_or_else(detached))
                }
                _ => state,
            };
            return (target.name.clone(), subtitle);
        }
        let Some(detail) = self.thread_detail() else {
            return (branch.unwrap_or_else(detached), self.git_state(status));
        };
        let facts = &detail.facts;
        let repo = status.is_none_or(|status| status.repo);
        if repo || facts.tracked_folders == 0 {
            let title = branch
                .or_else(|| facts.branch.clone())
                .unwrap_or_else(detached);
            return (title, self.git_state(status));
        }
        let folder = self.task_folder();
        let title = folder
            .and_then(|_| facts.branch.clone())
            .or_else(|| Some(facts.project_title.clone()).filter(|title| !title.is_empty()))
            .unwrap_or_else(|| self.local("Repositories"));
        let subtitle = match folder {
            Some(folder) => self.local_count(
                "{count} repository worktrees",
                folder.repositories.len() as i64,
            ),
            None => self.local_count("{count} repositories", facts.tracked_folders as i64),
        };
        (title, subtitle)
    }

    pub(super) fn git_refresh_button(
        &self,
        p: appearance::Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let ink = if p.light { 0x111111 } else { p.text };
        let label = self.local("Refresh repository status");
        let button = thread_settings::round_button("git-refresh", label, p)
            .size(px(42.))
            .top(px(18.7))
            .right(px(18.4))
            .child(icons::refresh(20., ink));
        if self.git_busy() || self.open_thread.git.overview.refreshing {
            return button.opacity(0.45);
        }
        button.on_click(cx.listener(|app, _, _, cx| app.refresh_git(cx)))
    }

    fn step_rows(&self, status: &Status, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        let p = self.settings.prefs.appearance.palette();
        let busy = self.git_busy();
        let writes = self.git_writes();
        let steps = if status.repo {
            steps(status, busy).to_vec()
        } else {
            vec![]
        };
        let mut rows: Vec<_> = steps
            .into_iter()
            .map(|(act, blocked)| {
                let blocked = if act == Act::Open || writes {
                    blocked
                } else {
                    Some("This connection cannot change source control.")
                };
                let (id, icon, label, detail) = match act {
                    Act::Run(Publish::Commit) => (
                        "git-step-commit",
                        "checkmark.circle",
                        "Commit",
                        Some(self.local_count("{count} files changed", status.changed as i64)),
                    ),
                    Act::Run(Publish::Push) => (
                        "git-step-push",
                        "arrow.up.circle",
                        "Push",
                        Some(self.local_count("{count} commits ahead", status.ahead as i64)),
                    ),
                    Act::Open => (
                        "git-step-request",
                        "arrow.up.right.circle",
                        "View {shortLabel}",
                        self.request_state(status),
                    ),
                    _ => (
                        "git-step-request",
                        "arrow.up.right.circle",
                        "Create {shortLabel}",
                        None,
                    ),
                };
                let disabled = blocked.is_some();
                let row = list_row(
                    Row {
                        id: id.into(),
                        icon,
                        label: self.term_label(status.term, label),
                        description: blocked.map(|reason| self.local(reason)).or(detail),
                        disabled,
                        ..Default::default()
                    },
                    p,
                );
                if disabled {
                    return row;
                }
                row.on_click(cx.listener(move |app, _, window, cx| match act {
                    Act::Run(Publish::Commit) => app.open_commit(window, cx),
                    Act::Run(publish) => app.publish(publish, window, cx),
                    _ => app.open_request(cx),
                }))
            })
            .collect();
        if status.behind > 0 {
            let disabled = !writes || busy || !status.repo;
            let row = list_row(
                Row {
                    id: "git-pull".into(),
                    icon: "arrow.down.circle",
                    label: self.local("Pull latest"),
                    description: Some(if writes {
                        self.local_count("{count} commits behind upstream", status.behind as i64)
                    } else {
                        self.local("This connection cannot change source control.")
                    }),
                    disabled,
                    ..Default::default()
                },
                p,
            );
            rows.push(if disabled {
                row
            } else {
                row.on_click(cx.listener(|app, _, _, cx| app.run_git(Action::Pull, cx)))
            });
        }
        rows
    }

    fn thread_rows(&self, repo: bool, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        let p = self.settings.prefs.appearance.palette();
        let tracked = self
            .thread_detail()
            .is_some_and(|detail| detail.facts.tracked_folders > 0);
        let review_disabled = self.git_busy() || !(repo || tracked);
        let review = list_row(
            Row {
                id: "git-overview-review".into(),
                icon: "text.bubble",
                label: self.local("Review changes"),
                description: Some(self.local(if tracked {
                    "Inspect turn diffs"
                } else {
                    "Inspect changes, uncommitted edits, and turn diffs"
                })),
                disabled: review_disabled,
                ..Default::default()
            },
            p,
        );
        let disabled = self.git_busy() || !repo;
        let branches = list_row(
            Row {
                id: "git-branches".into(),
                icon: GIT,
                label: self.local("Branches & worktrees"),
                description: Some(self.local(if self.git_writes() && self.operates_thread() {
                    "Switch branch, create branch, or move to a worktree"
                } else {
                    "View branches and worktrees"
                })),
                disabled,
                ..Default::default()
            },
            p,
        );
        let review = if review_disabled {
            review
        } else {
            review.on_click(cx.listener(|app, _, window, cx| {
                app.leave_thread_sheets(cx);
                app.open_review(window, cx);
            }))
        };
        let branches = if disabled {
            branches
        } else {
            branches.on_click(cx.listener(|app, _, window, cx| app.open_branches(window, cx)))
        };
        let mut rows = vec![review, branches];
        if self.edits_links() {
            rows.push(
                list_row(
                    Row {
                        id: "git-link-request".into(),
                        icon: "link",
                        label: self.link_request_label(),
                        description: Some(self.local(self.project_term().pick([
                            "Attach a pull request by URL or number",
                            "Attach a merge request by URL or number",
                            "Attach a change request by URL or number",
                        ]))),
                        ..Default::default()
                    },
                    p,
                )
                .on_click(cx.listener(|app, _, window, cx| app.ask_for_link(window, cx))),
            );
        }
        rows
    }

    pub(super) fn git_overview_body(&self, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let group = |title: Option<&str>, rows: Vec<gpui::AnyElement>| {
            (!rows.is_empty()).then(|| {
                list_section(title.map(|title| self.local(title)), p).child(card(p).children(rows))
            })
        };
        let any = |rows: Vec<Stateful<Div>>| rows.into_iter().map(|row| row.into_any_element());
        let status = self.target_status();
        let repo = status.is_none_or(|status| status.repo);
        let steps = status.map_or(vec![], |status| any(self.step_rows(status, cx)).collect());
        let body = div()
            .px(px(fit(20.)))
            .pt(px(fit(8.)))
            .flex()
            .flex_col()
            .gap(px(fit(14.)));
        if let Some(target) = &self.open_thread.git.target {
            return body.children(group(None, steps)).children(
                self.pins_repository(&target.key)
                    .then(|| group(None, vec![self.unpin_row(cx).into_any_element()]))
                    .flatten(),
            );
        }
        let term: Term = self.project_term();
        let worktree = self
            .thread_detail()
            .and_then(|detail| detail.facts.worktree.clone());
        body.children(group(
            Some(term.pick([
                "Linked pull requests",
                "Linked merge requests",
                "Linked change requests",
            ])),
            any(self.request_rows(p.panel, cx)).collect(),
        ))
        .children(group(None, steps))
        .children(group(
            Some("Repositories"),
            self.repository_section(!repo, cx),
        ))
        .children(group(None, any(self.thread_rows(repo, cx)).collect()))
        .children(worktree.and_then(|worktree| {
            let path = text(13., 17., p.muted).p(px(fit(14.))).child(worktree);
            group(Some("Worktree"), vec![path.into_any_element()])
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_says_the_first_thing_in_its_way() {
        let ready = Status {
            repo: true,
            branch: Some("topic".into()),
            origin: true,
            ahead: 2,
            ..Default::default()
        };
        let reasons = |status: &Status| steps(status, false).map(|(_, blocked)| blocked);
        let clean = Some("Worktree is clean. Make changes before committing.");
        assert_eq!(reasons(&ready), [clean, None, None]);
        assert_eq!(
            reasons(&Status {
                dirty: true,
                behind: 1,
                ahead_of_default: Some(0),
                term: Term::Mr,
                ..ready.clone()
            }),
            [
                None,
                Some("Commit or stash local changes before pushing."),
                Some("No local commits to include in an MR."),
            ]
        );
        assert_eq!(
            steps(&ready, true).map(|(_, blocked)| blocked),
            [Some("Git action in progress."); 3]
        );
    }
}
