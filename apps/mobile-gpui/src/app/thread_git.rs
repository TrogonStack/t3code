//! The open thread's Git controls menu, and what its actions report back.
use super::popup::Item;
use super::thread_sheet::{Kind, Look, button, fit, text};
use super::*;
use crate::icons;
use crate::net::thread_actions;
use crate::net::thread_git::{
    Act, Action, Contents, Fault, News, Outcome, Publish, Quick, Request, Status, Step, Term, View,
    Watched,
};
use crate::shell_model::PullRequestState;
use crate::shell_model::open::{Link, shorten_end, shorten_middle};
use gpui::{Div, Stateful, Task};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) const GIT: &str = "point.topleft.down.curvedto.point.bottomright.up";
const INLINE_LINKS: usize = 3;
const RESULT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct State {
    status: Option<(Owner, String, Arc<Status>)>,
    progress: HashMap<(Owner, String), Progress>,
    confirm: Option<(Publish, String)>,
    /// The repository the open sheets act on, when it is not the thread's own folder.
    pub(super) target: Option<Repository>,
    pub(super) overview: git_overview::State,
    pub(super) repositories: thread_repositories::State,
    pub(super) commit: git_commit::State,
    pub(super) branches: git_branches::State,
}

/// A repository beside the thread's own folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Repository {
    pub(super) key: String,
    pub(super) name: String,
    pub(super) cwd: String,
}

enum Progress {
    Running {
        first: &'static str,
        label: String,
        output: Option<String>,
        since: Instant,
        _tick: Task<()>,
    },
    Ended {
        failed: bool,
        title: String,
        description: Option<String>,
        url: Option<String>,
        _hide: Task<()>,
    },
}

impl State {
    pub(super) fn reopened(&mut self) {
        self.status = None;
        self.confirm = None;
        self.target = None;
        self.overview.reopened();
        self.repositories.reopened();
        self.commit.reopened();
        self.branches = Default::default();
    }
}

/// Open pull requests first, as the host's menu orders them.
fn inline_links(links: &[Link]) -> impl Iterator<Item = &Link> {
    let open = links.iter().filter(|link| link.open());
    let rest = links.iter().filter(|link| !link.open());
    open.chain(rest).take(INLINE_LINKS)
}

fn link_icon(state: &PullRequestState) -> &'static str {
    match state {
        PullRequestState::Merged => "arrow.triangle.merge",
        PullRequestState::Closed => "xmark.circle",
        PullRequestState::Draft => "pencil.circle",
        _ => "arrow.triangle.pull",
    }
}

fn quick_icon(act: Act) -> &'static str {
    match act {
        Act::Pull => "arrow.down.circle",
        Act::Run(Publish::Commit) => "checkmark.circle",
        Act::Run(Publish::Push | Publish::CommitPush) => "arrow.up.circle",
        _ => "arrow.up.right.circle",
    }
}

impl App {
    pub(super) fn git_status(&self) -> Option<&Arc<Status>> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        let (known, thread, status) = self.open_thread.git.status.as_ref()?;
        (known == owner && thread == id).then_some(status)
    }

    fn git_progress(&self) -> Option<&Progress> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        self.open_thread.git.progress.get(&(*owner, id.clone()))
    }

    /// The status of what the open sheets act on.
    pub(super) fn target_status(&self) -> Option<&Arc<Status>> {
        let Some(target) = &self.open_thread.git.target else {
            return self.git_status();
        };
        let watched = Watched {
            cwd: target.cwd.clone(),
            view: View::Whole,
        };
        let status = self.open_thread.git.overview.statuses.get(&watched)?;
        status.as_ref().ok()
    }

    pub(super) fn git_busy(&self) -> bool {
        matches!(self.git_progress(), Some(Progress::Running { .. }))
    }

    pub(super) fn git_writes(&self) -> bool {
        self.thread_env().is_some_and(|env| env.access.git_write)
    }

    fn git_quick(&self) -> Quick {
        let quick = Status::quick(self.git_status().map(Arc::as_ref), self.git_busy());
        match quick.act {
            Act::Pull | Act::Run(_) if !self.git_writes() => Quick {
                act: Act::Nothing,
                hint: Some("This connection cannot change source control."),
                ..quick
            },
            Act::Nothing if quick.hint.is_none() => Quick {
                hint: Some("This action is unavailable."),
                ..quick
            },
            _ => quick,
        }
    }

    fn git_term(&self) -> Term {
        self.git_status()
            .map(|status| status.term)
            .unwrap_or_default()
    }

    pub(super) fn term_label(&self, term: Term, label: &'static str) -> String {
        self.local(label)
            .replace("{shortLabel}", &self.local(term.short()))
    }

    fn git_summary(&self) -> String {
        let Some(status) = self.git_status() else {
            return self.local("Checking status");
        };
        if !status.repo {
            return self.local("Not a repo");
        }
        let mut parts = Vec::new();
        if status.dirty {
            parts.push(self.local_count("{count} changed", status.changed as i64));
        } else if status.ahead == 0 && status.behind == 0 {
            parts.push(self.local("Clean"));
        }
        if status.ahead > 0 {
            parts.push(self.local_count("{count} ahead", status.ahead as i64));
        }
        if status.behind > 0 {
            parts.push(self.local_count("{count} behind", status.behind as i64));
        }
        if let Some(request) = &status.request {
            let term = self.local(status.term.short());
            parts.push(format!("{term} #{}", request.number));
        }
        parts.join(" · ")
    }

    fn merge_back(&self) -> Option<thread_actions::Action> {
        let detail = self.thread_detail()?;
        Some(thread_actions::Action::MergeBack {
            run: detail.merge_run.clone()?,
            target: detail.facts.merge_target.clone()?,
        })
    }

    fn link_item(&self, index: usize, link: &Link) -> Item {
        let term = self.local(Term::of_url(&link.url).short());
        let state = match link.state {
            PullRequestState::Unknown => None,
            PullRequestState::Open => Some("Open"),
            PullRequestState::Draft => Some("Draft"),
            PullRequestState::Merged => Some("Merged"),
            PullRequestState::Closed => Some("Closed"),
        };
        Item {
            id: format!("git-linked-{index}"),
            label: format!("{term} #{}", link.number),
            detail: Some(match state {
                None => self.local("Waiting for host state"),
                Some(state) => shorten_end(&format!("{} · {}", self.local(state), link.title), 44),
            }),
            icon: Some(link_icon(&link.state)),
            ..Default::default()
        }
    }

    pub(super) fn git_items(&self) -> Vec<Item> {
        let status = self.git_status();
        let facts = self.thread_detail().map(|detail| &detail.facts);
        let branch = status
            .and_then(|status| status.branch.clone())
            .or_else(|| facts.and_then(|facts| facts.branch.clone()));
        let repo = status.is_none_or(|status| status.repo);
        let folders = !repo && facts.is_some_and(|facts| facts.tracked_folders > 0);
        let mut items = Vec::new();
        if !folders || branch.is_some() {
            let label = branch.unwrap_or_else(|| self.local("Detached HEAD"));
            items.push(Item {
                id: "git-status".into(),
                label: shorten_middle(&label, 24),
                detail: Some(if folders {
                    self.local("Repository worktrees")
                } else {
                    self.git_summary()
                }),
                icon: Some(GIT),
                disabled: true,
                ..Default::default()
            });
        }
        let links = facts.map(|facts| facts.links.as_slice()).unwrap_or(&[]);
        items.extend(
            inline_links(links)
                .enumerate()
                .map(|(index, link)| self.link_item(index, link)),
        );
        if links.len() > INLINE_LINKS {
            items.push(Item {
                id: "git-linked-all".into(),
                label: self.local(self.project_term().pick([
                    "Linked pull requests",
                    "Linked merge requests",
                    "Linked change requests",
                ])),
                detail: Some(self.linked_counts(links)),
                icon: Some("square.3.layers.3d"),
                ..Default::default()
            });
        }
        let quick = self.git_quick();
        let shown = quick.act == Act::Open
            && status
                .and_then(|status| status.request.as_ref()?.url.as_ref())
                .is_some_and(|url| inline_links(links).any(|link| link.url == *url));
        if !folders && !shown {
            items.push(if repo {
                Item {
                    id: "git-quick".into(),
                    label: self.term_label(self.git_term(), quick.label),
                    detail: quick.hint.map(|hint| self.local(hint)),
                    icon: Some(quick_icon(quick.act)),
                    disabled: quick.act == Act::Nothing,
                    ..Default::default()
                }
            } else {
                Item {
                    id: "git-quick".into(),
                    label: self.local("Git unavailable"),
                    detail: Some(self.local("This workspace is not a git repository.")),
                    icon: Some("arrow.up.right.circle"),
                    disabled: true,
                    ..Default::default()
                }
            });
        }
        items.push(Item {
            id: "git-review".into(),
            label: self.local("Review changes"),
            detail: Some(self.local(if folders {
                "Turn diffs"
            } else {
                "Turn diffs and worktree changes"
            })),
            icon: Some("text.bubble"),
            disabled: !repo && !folders,
            ..Default::default()
        });
        if self.merge_back().is_some() && self.operates_thread() {
            items.push(Item {
                id: "git-merge-back".into(),
                label: self.local("Merge back to source"),
                detail: Some(self.local("Bring this thread's latest turn into its source")),
                icon: Some("arrow.triangle.merge"),
                ..Default::default()
            });
        }
        let tracks = facts.is_some_and(|facts| facts.tracked_folders > 0);
        items.push(Item {
            id: "git-more".into(),
            label: self.local("More"),
            detail: Some(self.local(match (folders, tracks) {
                (true, _) => "Repositories",
                (false, true) => "Commit, branches, repositories",
                (false, false) => "Commit, files, branches",
            })),
            icon: Some("ellipsis"),
            ..Default::default()
        });
        items
    }

    pub(super) fn choose_git(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if id == "git-merge-back" {
            let waits =
                self.waits_for(|action| matches!(action, thread_actions::Action::MergeBack { .. }));
            if let Some(action) = self.merge_back().filter(|_| !waits) {
                self.ask_thread(action, cx);
            }
            return;
        }
        if id == "git-more" {
            return self.open_git_overview(window, cx);
        }
        if id == "git-linked-all" {
            return self.open_thread_sheet(Kind::PullRequests, window, cx);
        }
        if id == "git-review" {
            self.open_review(window, cx);
            return;
        }
        if id == "git-quick" {
            self.open_thread.git.target = None;
            match self.git_quick().act {
                Act::Open => self.open_request(cx),
                Act::Pull => self.run_git(Action::Pull, cx),
                Act::Run(publish) => self.publish(publish, window, cx),
                Act::Nothing => {}
            }
            return;
        }
        let url = id
            .strip_prefix("git-linked-")
            .and_then(|index| index.parse().ok())
            .and_then(|index| {
                let links = &self.thread_detail()?.facts.links;
                Some(inline_links(links).nth(index)?.url.clone())
            });
        if let Some(url) = url {
            cx.open_url(&url);
        }
    }

    pub(super) fn open_request(&mut self, cx: &mut Context<Self>) {
        let Some(status) = self.target_status() else {
            return;
        };
        match status.request.as_ref().and_then(|r| r.url.as_ref()) {
            Some(url) => cx.open_url(url),
            None => {
                let title =
                    status
                        .term
                        .pick(["No open PR", "No open MR", "No open change request"]);
                let message = status.term.pick([
                    "This branch does not have an open pull request.",
                    "This branch does not have an open merge request.",
                    "This branch does not have an open change request.",
                ]);
                self.report(self.local(title), self.local(message), cx);
            }
        }
    }

    pub(super) fn publish(
        &mut self,
        publish: Publish,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let guarded = self
            .target_status()
            .filter(|status| status.default_branch && publish.leaves_machine())
            .and_then(|status| status.branch.clone());
        if let Some(branch) = guarded {
            self.open_thread.git.confirm = Some((publish, branch));
            self.open_thread_sheet(Kind::GitConfirm, window, cx);
        } else {
            self.run_git(
                Action::Publish {
                    publish,
                    on: None,
                    new_branch: false,
                    with: Contents::default(),
                },
                cx,
            );
            self.leave_thread_sheets(cx);
        }
    }

    pub(super) fn run_git(&mut self, action: Action, cx: &mut Context<Self>) {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        let key = (*owner, id.clone());
        let ready = self.git_writes() && !self.git_busy();
        let target = self.open_thread.git.target.as_ref();
        let cwd = match (&action, target) {
            (Action::Worktree { .. }, _) => self
                .thread_detail()
                .and_then(|detail| detail.facts.root.as_deref()),
            (_, Some(target)) => Some(target.cwd.as_str()),
            (_, None) => self.thread_folder(),
        };
        let request = self
            .thread_env()
            .filter(|_| ready)
            .zip(cwd)
            .map(|(env, cwd)| Request {
                epoch: env.access.epoch,
                thread: key.1.clone(),
                cwd: cwd.to_owned(),
                repository: target.is_some(),
                action,
            });
        let Some(request) = request else {
            return;
        };
        let first = match request.action {
            Action::Pull => "Pulling latest changes",
            Action::Publish { .. } => "Running source control action",
            Action::Switch(_) => "Switching branch",
            Action::Create(_) => "Creating branch",
            Action::Worktree { .. } => "Creating worktree",
        };
        if self
            .commands
            .try_send((key.0, Command::ThreadGit(request)))
            .is_err()
        {
            return self.end_git(key, Err(Fault::Action(String::new())), cx);
        }
        let running = key.clone();
        let progress = Progress::Running {
            first,
            label: self.local(first),
            output: None,
            since: cx.background_executor().now(),
            _tick: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let shown = this.update(cx, |app, cx| {
                        if matches!(&app.screen, Screen::Thread { owner, id, .. }
                            if *owner == running.0 && *id == running.1)
                        {
                            cx.notify();
                        }
                    });
                    if shown.is_err() {
                        return;
                    }
                }
            }),
        };
        self.open_thread.git.progress.insert(key, progress);
        cx.notify();
    }

    fn end_git(
        &mut self,
        key: (Owner, String),
        result: Result<Outcome, Fault>,
        cx: &mut Context<Self>,
    ) {
        self.settle_commit(&key, &result, cx);
        self.settle_branches(&key, result.is_ok(), cx);
        let failed = result.is_err();
        let words = |message: String, fallback: &str| {
            Some(if message.trim().is_empty() {
                self.local(fallback)
            } else {
                message
            })
        };
        let (title, description, url) = match result {
            Ok(Outcome::UpToDate) => (self.local("Already up to date"), None, None),
            Ok(Outcome::Pulled(branch)) => (
                self.local("Pulled latest on {branch}")
                    .replace("{branch}", &branch),
                None,
                None,
            ),
            Ok(Outcome::Published {
                title,
                description,
                url,
                ..
            }) => (title, description, url),
            Ok(Outcome::Moved) => {
                self.open_thread.git.progress.remove(&key);
                return cx.notify();
            }
            Err(fault) => (
                self.local("Git action failed"),
                match fault {
                    Fault::Action(message) | Fault::OnNewBranch { message, .. } => {
                        words(message, "Git action failed.")
                    }
                    Fault::Branches(message) => words(message, "Failed to refresh branches."),
                    Fault::ThreadBranch => {
                        Some(self.local("This connection cannot update the thread's branch."))
                    }
                },
                None,
            ),
        };
        crate::phone::outcome(!failed);
        let done = key.clone();
        let hide = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESULT).await;
            let _ = this.update(cx, |app, cx| {
                app.open_thread.git.progress.remove(&done);
                cx.notify();
            });
        });
        self.open_thread.git.progress.insert(
            key,
            Progress::Ended {
                failed,
                title,
                description,
                url,
                _hide: hide,
            },
        );
        cx.notify();
    }

    /// The server may still finish these, but this connection can no longer say so.
    pub(super) fn lose_git(&mut self, owner: Owner, cx: &mut Context<Self>) {
        let lost: Vec<_> = self
            .open_thread
            .git
            .progress
            .iter()
            .filter(|((known, _), progress)| {
                *known == owner && matches!(progress, Progress::Running { .. })
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in lost {
            self.end_git(key, Err(Fault::Action(String::new())), cx);
        }
    }

    pub(super) fn receive_thread_git(&mut self, owner: Owner, news: News, cx: &mut Context<Self>) {
        match news {
            News::Status(thread, status) => {
                if matches!(&self.screen, Screen::Thread { owner: known, id, .. }
                    if *known == owner && *id == thread)
                {
                    self.open_thread.git.status = status.map(|status| (owner, thread, status));
                    self.follow_commit_branch();
                    self.follow_review(cx);
                }
            }
            News::Folder(thread, watched, status) => {
                self.receive_folder(owner, &thread, watched, status)
            }
            News::Step(thread, step) => {
                let words = match &step {
                    Step::NewBranch => Some(self.local("Creating branch")),
                    Step::Phase(phase) if !phase.is_empty() => Some(phase.clone()),
                    Step::Hook(hook) => {
                        Some(self.local("Running {hook}...").replace("{hook}", hook))
                    }
                    _ => None,
                };
                let Some(Progress::Running { first, .. }) =
                    self.open_thread.git.progress.get(&(owner, thread.clone()))
                else {
                    return;
                };
                let words = words.unwrap_or_else(|| self.local(first));
                if let Some(Progress::Running { label, output, .. }) =
                    self.open_thread.git.progress.get_mut(&(owner, thread))
                {
                    if let Step::Output(line) = step {
                        *output = Some(line);
                    } else {
                        *label = words;
                        *output = None;
                    }
                }
            }
            News::Ended(thread, result) => self.end_git((owner, thread), result, cx),
        }
    }

    /// What the running or just finished action says, under the header.
    pub(super) fn git_progress_view(
        &self,
        top: gpui::Pixels,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let progress = self.git_progress()?;
        let p = self.settings.prefs.appearance.palette();
        let (mark, title, description, url) = match progress {
            Progress::Running {
                label,
                output,
                since,
                ..
            } => {
                let elapsed = cx
                    .background_executor()
                    .now()
                    .saturating_duration_since(*since)
                    .as_secs();
                let waited = (elapsed >= 2).then(|| {
                    self.local("Running for {elapsed}s")
                        .replace("{elapsed}", &elapsed.to_string())
                });
                (
                    self.spinner(20., p.muted, cx),
                    label,
                    output.clone().or(waited),
                    None,
                )
            }
            Progress::Ended {
                failed,
                title,
                description,
                url,
                ..
            } => (
                if *failed {
                    icons::feed("exclamationmark.triangle", 20., p.danger)
                } else {
                    icons::feed("checkmark.circle", 20., p.accent)
                },
                title,
                description.clone(),
                url.clone(),
            ),
        };
        let words = match description {
            Some(description) => format!("{title}: {description}"),
            None => title.clone(),
        };
        Some(
            div()
                .id("git-progress")
                .debug_selector(|| "git-progress".into())
                .role(gpui::Role::Status)
                .aria_label(words.clone())
                .absolute()
                .top(top + px(8.))
                .left(px(10.5))
                .right(px(10.5))
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(10.5))
                .p(px(7.))
                .min_h(px(49.))
                .when(url.is_some(), |d| d.pl(px(17.5)))
                .rounded(px(28.))
                .bg(rgb(if p.light { 0xffffff } else { 0x292929 }))
                .border_1()
                .border_color(rgb(if p.light { 0xe4e4e7 } else { 0x3c3c3d }))
                .shadow(vec![gpui::BoxShadow {
                    color: appearance::tint(0, if p.light { 0.08 } else { 0.22 }).into(),
                    offset: gpui::point(px(0.), px(2.)),
                    blur_radius: px(8.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .child(mark)
                .child(
                    div()
                        .min_w_0()
                        .when(url.is_some(), |d| d.flex_1())
                        .truncate()
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(p.text))
                        .child(words),
                )
                .children(url.map(|url| {
                    div()
                        .id("git-view-request")
                        .debug_selector(|| "git-view-request".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("View"))
                        .flex_none()
                        .min_h(px(35.))
                        .px(px(17.5))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .bg(rgb(p.accent))
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .font_weight(crate::MEDIUM)
                        .text_color(rgb(p.on_primary))
                        .child(self.local("View"))
                        .on_click(move |_, _, cx| cx.open_url(&url))
                })),
        )
    }

    fn confirm_words(&self, publish: Publish, branch: &str) -> [String; 3] {
        let term = self
            .target_status()
            .map(|status| status.term)
            .unwrap_or_default();
        let [title, message, accept] = match publish {
            Publish::Commit | Publish::CommitPush => [
                "Commit & push to default branch?",
                "This action will commit and push changes on \"{branch}\". You can continue on this branch or create a feature branch and run the same action there.",
                "Commit & push to {branch}",
            ],
            Publish::Push => [
                "Push to default branch?",
                "This action will push local commits on \"{branch}\". You can continue on this branch or create a feature branch and run the same action there.",
                "Push to {branch}",
            ],
            Publish::CommitPushPr => [
                "Commit, push & create {shortLabel} from default branch?",
                term.pick([
                    "This action will commit, push, and create a PR on \"{branch}\". You can continue on this branch or create a feature branch and run the same action there.",
                    "This action will commit, push, and create an MR on \"{branch}\". You can continue on this branch or create a feature branch and run the same action there.",
                    "This action will commit, push, and create a change request on \"{branch}\". You can continue on this branch or create a feature branch and run the same action there.",
                ]),
                "Commit, push & create {shortLabel}",
            ],
            Publish::CreatePr => [
                "Push & create {shortLabel} from default branch?",
                term.pick([
                    "This action will push local commits and create a PR on \"{branch}\". You can continue on this branch or create a feature branch and run the same action there.",
                    "This action will push local commits and create an MR on \"{branch}\". You can continue on this branch or create a feature branch and run the same action there.",
                    "This action will push local commits and create a change request on \"{branch}\". You can continue on this branch or create a feature branch and run the same action there.",
                ]),
                "Push & create {shortLabel}",
            ],
        };
        [title, message, accept]
            .map(|label| self.term_label(term, label).replace("{branch}", branch))
    }

    pub(super) fn confirm_body(&self, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let Some((publish, branch)) = self.open_thread.git.confirm.clone() else {
            return div();
        };
        let [title, message, accept] = self.confirm_words(publish, &branch);
        let answer = |button: Stateful<Div>, new_branch: bool| {
            let on = (!new_branch).then(|| branch.clone());
            button.on_click(cx.listener(move |app, _, _, cx| {
                app.run_git(
                    Action::Publish {
                        publish,
                        on: on.clone(),
                        new_branch,
                        with: Contents::default(),
                    },
                    cx,
                );
                app.leave_thread_sheets(cx);
            }))
        };
        let stay = self.git_writes();
        let leave = stay && (self.open_thread.git.target.is_some() || self.operates_thread());
        div()
            .px(px(fit(14.)))
            .flex()
            .flex_col()
            .gap(px(fit(14.)))
            .child(
                div()
                    .pt(px(fit(7.)))
                    .pb(px(fit(3.5)))
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .gap(px(fit(3.5)))
                    .child(
                        text(13., 17., p.muted)
                            .font_weight(FontWeight::BOLD)
                            .child(self.local("Confirm").to_uppercase()),
                    )
                    .child(
                        text(30., 36., p.text)
                            .w_full()
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(
                        text(14., 19., p.secondary_label())
                            .w_full()
                            .font_weight(crate::MEDIUM)
                            .child(message),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(fit(10.5)))
                    .child({
                        let look = if stay { Look::Secondary } else { Look::Off };
                        let button = button(
                            "git-confirm-continue",
                            accept,
                            Some("arrow.right.circle"),
                            look,
                            p,
                        );
                        if stay { answer(button, false) } else { button }
                    })
                    .child({
                        let look = if leave { Look::Primary } else { Look::Off };
                        let button = button(
                            "git-confirm-branch",
                            self.local("Feature branch & continue"),
                            Some("arrow.branch"),
                            look,
                            p,
                        );
                        if leave { answer(button, true) } else { button }
                    }),
            )
    }
}
