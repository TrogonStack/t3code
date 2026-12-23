//! The open thread's source control: what its folder looks like and the actions its menu runs.
use super::*;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

const READ: Duration = Duration::from_secs(30);
const WRITE: Duration = Duration::from_secs(300);

/// What the host calls a request to merge a branch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Term {
    #[default]
    Pr,
    Mr,
    Cr,
}

impl Term {
    pub fn of_host(kind: Option<&str>) -> Self {
        match kind {
            Some("gitlab") => Self::Mr,
            None
            | Some(
                "github" | "bitbucket" | "azure-devops" | "forgejo" | "gitcafe" | "cursor-origin"
                | "tanstack-source",
            ) => Self::Pr,
            Some(_) => Self::Cr,
        }
    }

    pub fn of_url(url: &str) -> Self {
        if url.contains("/-/merge_requests/") {
            Self::Mr
        } else {
            Self::Pr
        }
    }

    pub fn pick(self, [pr, mr, cr]: [&'static str; 3]) -> &'static str {
        match self {
            Self::Pr => pr,
            Self::Mr => mr,
            Self::Cr => cr,
        }
    }

    pub fn short(self) -> &'static str {
        self.pick(["PR", "MR", "change request"])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publish {
    Commit,
    CommitPush,
    CommitPushPr,
    Push,
    CreatePr,
}

impl Publish {
    fn tag(self) -> &'static str {
        match self {
            Self::Commit => "commit",
            Self::CommitPush => "commit_push",
            Self::CommitPushPr => "commit_push_pr",
            Self::Push => "push",
            Self::CreatePr => "create_pr",
        }
    }

    fn commits(self) -> bool {
        matches!(self, Self::Commit | Self::CommitPush | Self::CommitPushPr)
    }

    /// Whether running it on the default branch asks first.
    pub fn leaves_machine(self) -> bool {
        self != Self::Commit
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Open,
    Pull,
    Run(Publish),
    Nothing,
}

/// The one step the menu suggests. `{shortLabel}` in the label is the host's term.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quick {
    pub act: Act,
    pub label: &'static str,
    pub hint: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRequest {
    pub number: u64,
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub insertions: u64,
    pub deletions: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub repo: bool,
    pub branch: Option<String>,
    pub term: Term,
    pub origin: bool,
    pub default_branch: bool,
    pub dirty: bool,
    pub changed: u64,
    pub insertions: u64,
    pub deletions: u64,
    /// `None` when the server left the list out.
    pub files: Option<Vec<ChangedFile>>,
    /// Stands for the branch and its uncommitted changes.
    pub tree: u64,
    pub upstream: bool,
    pub ahead: u64,
    pub behind: u64,
    pub ahead_of_default: Option<u64>,
    pub request: Option<OpenRequest>,
    /// The branch's request in any state.
    pub any_request: Option<u64>,
}

fn filled(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.trim().is_empty())
}

pub(super) fn web_address(value: &Value) -> Option<String> {
    let url = reqwest::Url::parse(value.as_str()?).ok()?;
    let safe = matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none();
    safe.then(|| url.into())
}

impl Status {
    fn read(local: &Value, remote: &Value) -> Self {
        let tree = &local["workingTree"];
        let count = |value: &Value, key: &str| value[key].as_u64().unwrap_or(0);
        let files: Vec<_> = tree["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| {
                Some(ChangedFile {
                    path: filled(&file["path"])?.to_owned(),
                    insertions: count(file, "insertions"),
                    deletions: count(file, "deletions"),
                })
            })
            .collect();
        let request = &remote["pr"];
        Self {
            repo: local["isRepo"] == true,
            branch: filled(&local["refName"]).map(str::to_owned),
            term: Term::of_host(local["sourceControlProvider"]["kind"].as_str()),
            origin: local["hasPrimaryRemote"] == true,
            default_branch: local["isDefaultRef"] == true,
            dirty: local["hasWorkingTreeChanges"] == true,
            changed: tree["fileCount"].as_u64().unwrap_or(files.len() as u64),
            insertions: count(tree, "insertions"),
            deletions: count(tree, "deletions"),
            files: (tree["filesOmitted"] != true).then_some(files),
            tree: {
                let mut hasher = DefaultHasher::new();
                (local["refName"].to_string(), tree.to_string()).hash(&mut hasher);
                hasher.finish()
            },
            upstream: remote["hasUpstream"] == true,
            ahead: count(remote, "aheadCount"),
            behind: count(remote, "behindCount"),
            ahead_of_default: remote["aheadOfDefaultCount"].as_u64(),
            request: (request["state"] == "open")
                .then(|| {
                    Some(OpenRequest {
                        number: request["number"].as_u64()?,
                        url: web_address(&request["url"]),
                    })
                })
                .flatten(),
            any_request: request["number"].as_u64(),
        }
    }

    pub fn quick(status: Option<&Self>, busy: bool) -> Quick {
        let commit = |hint| Quick {
            act: Act::Nothing,
            label: "Commit",
            hint: Some(hint),
        };
        let run = |publish, label| Quick {
            act: Act::Run(publish),
            label,
            hint: None,
        };
        let stuck = |label, hint| Quick {
            act: Act::Nothing,
            label,
            hint: Some(hint),
        };
        let view = Quick {
            act: Act::Open,
            label: "View {shortLabel}",
            hint: None,
        };
        if busy {
            return commit("Git action in progress.");
        }
        let Some(status) = status else {
            return commit("Git status is unavailable.");
        };
        if status.branch.is_none() {
            return commit(status.term.pick([
                "Create and checkout a branch before pushing or opening a PR.",
                "Create and checkout a branch before pushing or opening an MR.",
                "Create and checkout a branch before pushing or opening a change request.",
            ]));
        }
        let ahead = status.ahead > 0;
        let behind = status.behind > 0;
        let requested = status.request.is_some();
        let push_only = requested || status.default_branch;
        let push = if push_only {
            run(Publish::Push, "Push")
        } else {
            run(Publish::CreatePr, "Push & create {shortLabel}")
        };
        if status.dirty {
            return if behind || (!status.upstream && !status.origin) {
                run(Publish::Commit, "Commit")
            } else if push_only {
                run(Publish::CommitPush, "Commit & push")
            } else {
                run(Publish::CommitPushPr, "Commit, push & {shortLabel}")
            };
        }
        if !status.upstream {
            return match (status.origin, ahead) {
                (_, false) if requested => view,
                (false, _) => stuck(
                    "Push",
                    status.term.pick([
                        "Add an \"origin\" remote before pushing or creating a PR.",
                        "Add an \"origin\" remote before pushing or creating an MR.",
                        "Add an \"origin\" remote before pushing or creating a change request.",
                    ]),
                ),
                (true, false) => stuck("Push", "No local commits to push."),
                (true, true) => push,
            };
        }
        if ahead && behind {
            return stuck(
                "Sync branch",
                "Branch has diverged from upstream. Rebase/merge first.",
            );
        }
        if behind {
            return Quick {
                act: Act::Pull,
                label: "Pull",
                hint: None,
            };
        }
        if ahead {
            return push;
        }
        if requested {
            return view;
        }
        if status.ahead_of_default.unwrap_or(status.ahead) > 0 && !status.default_branch {
            return run(Publish::CreatePr, "Create {shortLabel}");
        }
        commit("Branch is up to date. No action needed.")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Pull,
    Publish {
        publish: Publish,
        /// The branch the person agreed to, so a checkout meanwhile cannot redirect the push.
        on: Option<String>,
        new_branch: bool,
        with: Contents,
    },
    Switch(String),
    Create(String),
    Worktree {
        base: String,
        name: String,
    },
}

/// What a commit takes; nothing set means every change under a written message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    pub message: Option<String>,
    pub files: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub epoch: u64,
    pub thread: String,
    pub cwd: String,
    /// The folder is a repository beside the thread's own, whose branch the thread never records.
    pub repository: bool,
    pub action: Action,
}

/// How much of a folder's status a screen reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Row,
    Whole,
    Files,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Watched {
    pub cwd: String,
    pub view: View,
}

/// Every folder the open Git sheets show; it replaces the last one sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Follow {
    pub epoch: u64,
    pub thread: String,
    pub folders: Vec<Watched>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    NewBranch,
    Phase(String),
    Hook(String),
    Output(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    UpToDate,
    Pulled(String),
    Published {
        title: String,
        description: Option<String>,
        url: Option<String>,
        committed: bool,
    },
    /// The folder changed branch, which the screen itself shows.
    Moved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The server's own words, or none.
    Action(String),
    /// The action stopped after it checked out a branch it had created.
    OnNewBranch {
        message: String,
        branch: String,
    },
    Branches(String),
    ThreadBranch,
}

pub enum News {
    Status(String, Option<Arc<Status>>),
    Folder(String, Watched, Result<Arc<Status>, String>),
    Step(String, Step),
    Ended(String, Result<Outcome, Fault>),
}

impl Request {
    pub(super) fn failed(self) -> News {
        News::Ended(self.thread, Err(Fault::Action(String::new())))
    }
}

macro_rules! method {
    ($name:ident, $tag:literal) => {
        struct $name;
        impl rpc::Method for $name {
            const TAG: &'static str = $tag;
            type Payload = Value;
            type Success = Value;
        }
    };
}
method!(Subscribe, "subscribeVcsStatus");
method!(Refresh, "vcs.refreshStatus");
method!(Pull, "vcs.pull");
method!(Run, "git.runStackedAction");
method!(CreateBranch, "vcs.createRef");
method!(SwitchBranch, "vcs.switchRef");
method!(CreateWorktree, "vcs.createWorktree");

struct Folder {
    watched: Watched,
    thread: String,
    /// Gone once the server ended the stream; it is not asked again on this connection.
    request: Option<String>,
    local: Value,
    remote: Value,
    status: Option<Arc<Status>>,
}

enum Stage {
    Pull,
    Run { phase: String },
    Names(Vec<String>),
    Create,
    Move,
    Record(Record),
}

/// What follows once the thread's record names its new branch.
enum Record {
    Run(Publish),
    Done(Outcome),
}

struct Job {
    request: Request,
    id: String,
    until: Instant,
    stage: Stage,
}

#[derive(Default)]
pub(super) struct Git {
    folder: Option<Folder>,
    followed: Vec<Folder>,
    stale: HashSet<String>,
    refreshes: HashSet<String>,
    jobs: Vec<Job>,
}

type Frame = (String, String);

/// A typed name as a branch, inside `feature/` unless it names its own folder.
pub fn feature_name(typed: &str) -> String {
    let edge = |letter: char| "./_-".contains(letter);
    let plain: String = typed
        .nfd()
        .filter(|letter| !is_combining_mark(*letter) && !"'\"`".contains(*letter))
        .collect::<String>()
        .trim()
        .to_lowercase();
    let mut name = String::new();
    for letter in plain
        .trim_matches(|letter: char| edge(letter) || letter.is_whitespace())
        .chars()
    {
        let letter = match letter {
            'a'..='z' | '0'..='9' | '_' | '/' => letter,
            _ => '-',
        };
        if !("/-".contains(letter) && name.ends_with(letter)) {
            name.push(letter);
        }
    }
    let name = name.trim_matches(edge);
    let name = name.get(..64).unwrap_or(name).trim_end_matches(edge);
    match name {
        "" => "feature/update".into(),
        name if name.contains('/') => name.into(),
        name => format!("feature/{name}"),
    }
}

fn feature_branch(names: &[String]) -> String {
    let known: HashSet<String> = names.iter().map(|name| name.to_lowercase()).collect();
    let within = |name: &str| {
        known.iter().any(|known| {
            known
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with('/'))
        })
    };
    let mut branch = String::new();
    for (part, last) in [("feature", false), ("update", true)] {
        let base = if branch.is_empty() {
            part.to_owned()
        } else {
            format!("{branch}/{part}")
        };
        let mut next = base.clone();
        let mut suffix = 2;
        while known.contains(&next) || (last && within(&next)) {
            next = format!("{base}-{suffix}");
            suffix += 1;
        }
        branch = next;
    }
    branch
}

impl Request {
    fn run(&self, rpc: &mut Session, publish: Publish) -> Option<Frame> {
        let mut payload = json!({"actionId": compose::new_id().ok()?, "cwd": self.cwd,
            "action": publish.tag(), "threadId": self.thread});
        if let Action::Publish {
            on,
            new_branch,
            with,
            ..
        } = &self.action
        {
            if let Some(message) = &with.message {
                payload["commitMessage"] = message.as_str().into();
            }
            if let Some(files) = &with.files {
                payload["filePaths"] = json!(files);
            }
            if let Some(branch) = on {
                payload["expectedBranch"] = branch.as_str().into();
            }
            if *new_branch && publish.commits() {
                payload["featureBranch"] = true.into();
            }
        }
        rpc.request::<Run>(&payload).ok()
    }

    fn names(&self, rpc: &mut Session, cursor: u64) -> Option<Frame> {
        rpc.request::<rpc::VcsListRefs>(&json!({"cwd": self.cwd, "refKind": "local",
            "limit": 100, "cursor": cursor, "refresh": cursor == 0}))
            .ok()
    }

    fn addressed(&self, shell: &Shell, mut payload: Value) -> Value {
        payload["cwd"] = self.cwd.as_str().into();
        if shell.worktree(&self.thread) == Some(self.cwd.as_str()) {
            payload["threadId"] = self.thread.as_str().into();
        }
        payload
    }

    fn create(&self, rpc: &mut Session, shell: &Shell, name: &str) -> Option<Frame> {
        let payload = self.addressed(shell, json!({"refName": name, "switchRef": true}));
        rpc.request::<CreateBranch>(&payload).ok()
    }

    fn switch(&self, rpc: &mut Session, shell: &Shell, name: &str) -> Option<Frame> {
        let payload = self.addressed(shell, json!({"refName": name}));
        rpc.request::<SwitchBranch>(&payload).ok()
    }

    /// The thread keeps its worktree unless `worktree` names the one it moves to.
    fn record(
        &self,
        rpc: &mut Session,
        shell: &Shell,
        branch: Option<&str>,
        worktree: Option<&str>,
    ) -> Option<Frame> {
        rpc.request::<rpc::OrchestrationDispatchCommand>(&json!({
            "type": "thread.metadata.update", "commandId": compose::new_id().ok()?,
            "threadId": self.thread, "branch": branch,
            "worktreePath": worktree.or_else(|| shell.worktree(&self.thread)),
        }))
        .ok()
    }
}

impl Request {
    /// Whether it writes the branch it ends on back to the thread.
    fn moves_thread(&self) -> bool {
        !self.repository
            && match &self.action {
                Action::Pull => false,
                Action::Publish { new_branch, .. } => *new_branch,
                Action::Switch(_) | Action::Create(_) | Action::Worktree { .. } => true,
            }
    }

    fn resume(&self, rpc: &mut Session, publish: Publish) -> Next {
        match self.run(rpc, publish) {
            Some(frame) => Next::Wait(
                Stage::Run {
                    phase: String::new(),
                },
                frame,
                Some(Step::Phase(String::new())),
            ),
            None => Next::End(Err(Fault::Action(String::new()))),
        }
    }
}

enum Next {
    Wait(Stage, Frame, Option<Step>),
    End(Result<Outcome, Fault>),
}

impl Git {
    /// Follows the folder of the open thread, asking only when it changes.
    pub(super) fn drive(
        &mut self,
        rpc: &mut Session,
        access: Access,
        open: Option<(&str, &str)>,
    ) -> Vec<String> {
        let open = open.filter(|_| access.read);
        let mut frames = Vec::new();
        let current = self
            .folder
            .as_ref()
            .map(|folder| (folder.thread.as_str(), folder.watched.cwd.as_str()));
        if current != open {
            if let Some(old) = self.folder.take().and_then(|folder| folder.request) {
                frames.push(rpc.interrupt(&old));
            }
            if let Some((thread, cwd)) = open {
                let watched = Watched {
                    cwd: cwd.into(),
                    view: View::Whole,
                };
                let (folder, frame) = Folder::watch(rpc, thread, watched, true);
                frames.extend(frame);
                self.folder = Some(folder);
                self.stale.insert(cwd.into());
            }
        }
        self.followed.retain(|folder| {
            let kept = open.is_some_and(|(thread, _)| thread == folder.thread);
            if !kept && let Some(id) = &folder.request {
                frames.push(rpc.interrupt(id));
            }
            kept
        });
        for cwd in std::mem::take(&mut self.stale) {
            if let Ok((id, frame)) =
                rpc.request::<Refresh>(&json!({"cwd": cwd, "omitResult": true}))
            {
                self.refreshes.insert(id);
                frames.push(frame);
            }
        }
        frames
    }

    /// Subscribes to the folders `follow` adds and drops the ones it leaves out.
    pub(super) fn follow(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        follow: Follow,
    ) -> Vec<String> {
        let mut frames = Vec::new();
        if access.epoch != follow.epoch || !access.read {
            return frames;
        }
        self.followed.retain(|folder| {
            let kept = folder.thread == follow.thread && follow.folders.contains(&folder.watched);
            if !kept && let Some(id) = &folder.request {
                frames.push(rpc.interrupt(id));
            }
            kept
        });
        for watched in follow.folders {
            if self.followed.iter().any(|folder| folder.watched == watched) {
                continue;
            }
            let own = shell.worktree(&follow.thread) == Some(watched.cwd.as_str());
            let (folder, frame) = Folder::watch(rpc, &follow.thread, watched, own);
            frames.extend(frame);
            self.followed.push(folder);
        }
        frames
    }

    pub(super) fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        request: Request,
    ) -> Result<String, News> {
        let new_branch = matches!(request.action, Action::Publish { new_branch, .. } if new_branch);
        if access.epoch != request.epoch
            || !access.read
            || !access.git_write
            || (request.moves_thread() && !access.operate)
            || !shell.has_live_thread(&request.thread)
            || self.jobs.iter().any(|job| job.request.cwd == request.cwd)
        {
            return Err(request.failed());
        }
        let started = match &request.action {
            Action::Pull => rpc
                .request::<Pull>(&json!({"cwd": request.cwd}))
                .ok()
                .map(|frame| (Stage::Pull, frame)),
            Action::Publish { publish, .. } if new_branch && !publish.commits() => request
                .names(rpc, 0)
                .map(|frame| (Stage::Names(Vec::new()), frame)),
            Action::Publish { publish, .. } => request.run(rpc, *publish).map(|frame| {
                let phase = String::new();
                (Stage::Run { phase }, frame)
            }),
            Action::Switch(name) => request
                .switch(rpc, shell, name)
                .map(|frame| (Stage::Move, frame)),
            Action::Create(name) => request
                .create(rpc, shell, name)
                .map(|frame| (Stage::Move, frame)),
            Action::Worktree { base, name } => rpc
                .request::<CreateWorktree>(&json!({"cwd": request.cwd, "refName": base,
                    "newRefName": name, "path": null}))
                .ok()
                .map(|frame| (Stage::Move, frame)),
        };
        let Some((stage, (id, frame))) = started else {
            return Err(request.failed());
        };
        self.jobs.push(Job {
            request,
            id,
            until: Instant::now() + WRITE,
            stage,
        });
        Ok(frame)
    }

    pub(super) fn expire(&mut self, now: Instant) -> Option<(String, News)> {
        let index = self.jobs.iter().position(|job| now >= job.until)?;
        let job = self.jobs.swap_remove(index);
        self.stale.insert(job.request.cwd.clone());
        Some((job.id, job.request.failed()))
    }

    /// `None` when the event belongs to something else.
    pub(super) fn receive(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        event: &Event,
    ) -> Option<(Option<String>, Option<News>)> {
        let (Event::Item { request_id, .. }
        | Event::Done { request_id, .. }
        | Event::Failed { request_id, .. }) = event
        else {
            return None;
        };
        if let Some(folder) = self
            .folder
            .as_mut()
            .filter(|folder| folder.request.as_ref() == Some(request_id))
        {
            let Event::Item { value, .. } = event else {
                folder.request = None;
                folder.status = None;
                return Some((None, Some(News::Status(folder.thread.clone(), None))));
            };
            let news = folder
                .apply(value)
                .map(|status| News::Status(folder.thread.clone(), Some(status)));
            return Some((None, news));
        }
        if let Some(folder) = self
            .followed
            .iter_mut()
            .find(|folder| folder.request.as_ref() == Some(request_id))
        {
            let read = match event {
                Event::Item { value, .. } => folder.apply(value).map(Ok),
                Event::Failed { message, .. } => Some(Err(message.clone())),
                _ => None,
            };
            if !matches!(event, Event::Item { .. }) {
                folder.request = None;
            }
            let news =
                read.map(|read| News::Folder(folder.thread.clone(), folder.watched.clone(), read));
            return Some((None, news));
        }
        if self.refreshes.contains(request_id) {
            if !matches!(event, Event::Item { .. }) {
                self.refreshes.remove(request_id);
            }
            return Some((None, None));
        }
        let index = self.jobs.iter().position(|job| job.id == *request_id)?;
        let (next, step) = self.jobs[index].advance(rpc, access, shell, event);
        let thread = self.jobs[index].request.thread.clone();
        match next {
            None => Some((None, step.map(|step| News::Step(thread, step)))),
            Some(Next::End(result)) => {
                let job = self.jobs.swap_remove(index);
                self.stale.insert(job.request.cwd);
                Some((None, Some(News::Ended(thread, result))))
            }
            Some(Next::Wait(stage, (id, frame), step)) => {
                let job = &mut self.jobs[index];
                job.until = Instant::now()
                    + if matches!(stage, Stage::Names(_) | Stage::Record(_)) {
                        READ
                    } else {
                        WRITE
                    };
                job.stage = stage;
                job.id = id;
                Some((Some(frame), step.map(|step| News::Step(thread, step))))
            }
        }
    }
}

impl Folder {
    fn watch(
        rpc: &mut Session,
        thread: &str,
        watched: Watched,
        own: bool,
    ) -> (Self, Option<String>) {
        let mut payload = json!({"cwd": watched.cwd,
            "omitWorkingTreeFiles": watched.view != View::Files});
        if own {
            payload["threadId"] = thread.into();
        }
        if watched.view == View::Row {
            payload["includeRemote"] = false.into();
        }
        let (request, frame) = rpc.request::<Subscribe>(&payload).ok().unzip();
        let folder = Self {
            watched,
            thread: thread.into(),
            request,
            local: Value::Null,
            remote: Value::Null,
            status: None,
        };
        (folder, frame)
    }

    fn apply(&mut self, value: &Value) -> Option<Arc<Status>> {
        match value["_tag"].as_str()? {
            "snapshot" => {
                self.local = value["local"].clone();
                self.remote = value["remote"].clone();
            }
            "localUpdated" => self.local = value["local"].clone(),
            "remoteUpdated" => self.remote = value["remote"].clone(),
            _ => return None,
        }
        if !self.local.is_object() {
            return None;
        }
        let status = Status::read(&self.local, &self.remote);
        if self.status.as_deref() == Some(&status) {
            return None;
        }
        let status = Arc::new(status);
        self.status = Some(status.clone());
        Some(status)
    }
}

impl Job {
    fn advance(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        event: &Event,
    ) -> (Option<Next>, Option<Step>) {
        let failed = |message: &str| Next::End(Err(Fault::Action(message.into())));
        let request = &self.request;
        match event {
            Event::Failed { message, .. } => {
                let fault = match self.stage {
                    Stage::Names(_) => Fault::Branches(message.clone()),
                    _ => Fault::Action(message.clone()),
                };
                (Some(Next::End(Err(fault))), None)
            }
            Event::Item { value, .. } => {
                let Stage::Run { phase } = &mut self.stage else {
                    return (None, None);
                };
                let text = |key: &str| filled(&value[key]).map(str::to_owned);
                let step = match value["kind"].as_str() {
                    Some("phase_started") => {
                        let label = text("label");
                        if let Some(label) = &label {
                            phase.clone_from(label);
                        }
                        label.map(Step::Phase)
                    }
                    Some("hook_started") => text("hookName").map(Step::Hook),
                    Some("hook_output") => text("text").map(Step::Output),
                    Some("hook_finished") => Some(Step::Phase(phase.clone())),
                    Some("action_failed") => {
                        let message = text("message").unwrap_or_default();
                        let fault = match text("createdBranch") {
                            Some(branch) => Fault::OnNewBranch { message, branch },
                            None => Fault::Action(message),
                        };
                        return (Some(Next::End(Err(fault))), None);
                    }
                    Some("action_finished") => {
                        let result = &value["result"];
                        let outcome = published(result);
                        let created = filled(&result["branch"]["name"]).filter(|_| {
                            result["branch"]["status"] == "created" && !request.repository
                        });
                        let next = match created {
                            None => Next::End(Ok(outcome)),
                            Some(_) if !access.operate => Next::End(Err(Fault::ThreadBranch)),
                            Some(branch) => match request.record(rpc, shell, Some(branch), None) {
                                Some(frame) => {
                                    Next::Wait(Stage::Record(Record::Done(outcome)), frame, None)
                                }
                                None => failed(""),
                            },
                        };
                        return (Some(next), None);
                    }
                    _ => None,
                };
                (None, step)
            }
            Event::Done { value, .. } => {
                let stage = std::mem::replace(&mut self.stage, Stage::Create);
                let next = match (stage, &request.action) {
                    (Stage::Pull, _) => Next::End(Ok(if value["status"] == "skipped_up_to_date" {
                        Outcome::UpToDate
                    } else {
                        Outcome::Pulled(filled(&value["refName"]).unwrap_or_default().into())
                    })),
                    (Stage::Record(Record::Done(outcome)), _) => Next::End(Ok(outcome)),
                    (Stage::Record(Record::Run(publish)), _) => request.resume(rpc, publish),
                    (Stage::Names(mut names), _) => {
                        names.extend(
                            value["refs"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|branch| filled(&branch["name"]))
                                .map(str::to_owned),
                        );
                        let more = value["nextCursor"]
                            .as_u64()
                            .filter(|cursor| *cursor >= names.len() as u64);
                        let step =
                            match more {
                                Some(cursor) => request
                                    .names(rpc, cursor)
                                    .map(|frame| Next::Wait(Stage::Names(names), frame, None)),
                                None => request.create(rpc, shell, &feature_branch(&names)).map(
                                    |frame| Next::Wait(Stage::Create, frame, Some(Step::NewBranch)),
                                ),
                            };
                        step.unwrap_or_else(|| failed(""))
                    }
                    (Stage::Create, Action::Publish { publish, .. }) if request.repository => {
                        request.resume(rpc, *publish)
                    }
                    (Stage::Create, Action::Publish { publish, .. }) => {
                        let frame = filled(&value["refName"])
                            .and_then(|branch| request.record(rpc, shell, Some(branch), None));
                        match frame {
                            Some(frame) => {
                                Next::Wait(Stage::Record(Record::Run(*publish)), frame, None)
                            }
                            None => failed(""),
                        }
                    }
                    (Stage::Move, _) => {
                        let tree = &value["worktree"];
                        let branch = filled(&tree["refName"])
                            .or_else(|| filled(&value["refName"]))
                            .or_else(|| shell.branch(&request.thread));
                        match request.record(rpc, shell, branch, filled(&tree["path"])) {
                            Some(frame) => {
                                Next::Wait(Stage::Record(Record::Done(Outcome::Moved)), frame, None)
                            }
                            None => failed(""),
                        }
                    }
                    (Stage::Create, _) | (Stage::Run { .. }, _) => failed(""),
                };
                (Some(next), None)
            }
            _ => (None, None),
        }
    }
}

fn published(result: &Value) -> Outcome {
    let toast = &result["toast"];
    let cta = &toast["cta"];
    Outcome::Published {
        title: filled(&toast["title"]).unwrap_or_default().into(),
        description: filled(&toast["description"]).map(str::to_owned),
        url: (cta["kind"] == "open_pr")
            .then(|| web_address(&cta["url"]))
            .flatten(),
        committed: result["commit"]["status"] == "created",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_name_becomes_a_branch_git_accepts() {
        for (typed, branch) in [
            ("  Añadir: menú's  fix! ", "feature/anadir-menus-fix"),
            ("Fix//Login--Page/", "fix/login-page"),
            ("...", "feature/update"),
            (&"a".repeat(80), &format!("feature/{}", "a".repeat(64))),
        ] {
            assert_eq!(feature_name(typed), branch);
        }
    }

    fn status(change: impl FnOnce(&mut Status)) -> Status {
        let mut status = Status {
            repo: true,
            branch: Some("feat/x".into()),
            origin: true,
            upstream: true,
            ..Default::default()
        };
        change(&mut status);
        status
    }

    #[test]
    fn the_suggested_step_follows_the_branch() {
        let quick = |change: fn(&mut Status)| {
            let quick = Status::quick(Some(&status(change)), false);
            (quick.act, quick.label)
        };
        let request = || {
            Some(OpenRequest {
                number: 7,
                url: None,
            })
        };
        assert_eq!(
            quick(|s| s.dirty = true),
            (
                Act::Run(Publish::CommitPushPr),
                "Commit, push & {shortLabel}"
            )
        );
        assert_eq!(
            quick(|s| (s.dirty, s.behind) = (true, 1)),
            (Act::Run(Publish::Commit), "Commit")
        );
        assert_eq!(
            quick(|s| (s.dirty, s.default_branch) = (true, true)),
            (Act::Run(Publish::CommitPush), "Commit & push")
        );
        assert_eq!(
            quick(|s| (s.upstream, s.origin, s.ahead) = (false, false, 2)),
            (Act::Nothing, "Push")
        );
        assert_eq!(
            quick(|s| (s.ahead, s.behind) = (1, 1)),
            (Act::Nothing, "Sync branch")
        );
        assert_eq!(quick(|s| s.behind = 1), (Act::Pull, "Pull"));
        assert_eq!(
            quick(|s| s.ahead_of_default = Some(3)),
            (Act::Run(Publish::CreatePr), "Create {shortLabel}")
        );
        let requested = status(|s| s.request = request());
        assert_eq!(Status::quick(Some(&requested), false).act, Act::Open);
        assert_eq!(
            Status::quick(Some(&requested), true).hint,
            Some("Git action in progress.")
        );
    }

    #[test]
    fn a_new_branch_avoids_names_in_use() {
        let names = |names: &[&str]| {
            feature_branch(&names.iter().map(|&n| n.to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(names(&["main"]), "feature/update");
        assert_eq!(names(&["Feature/Update"]), "feature/update-2");
        assert_eq!(names(&["feature/update/x"]), "feature/update-2");
        assert_eq!(names(&["feature"]), "feature-2/update");
    }

    #[test]
    fn pushing_from_a_new_branch_records_it_on_the_thread_first() {
        let mut rpc = Session::new();
        let mut shell = Shell::default();
        shell.apply(
            &json!({"kind":"snapshot","snapshot":{"projects":[],"threads":[
                {"id":"t","title":"T","projectId":"p","worktreePath":"/w"}
            ]}}),
        );
        let access = Access {
            read: true,
            operate: true,
            git_write: true,
            epoch: 2,
            ..Default::default()
        };
        let mut git = Git::default();
        let read = |frame: &str| serde_json::from_str::<Value>(frame).unwrap();
        let request = Request {
            epoch: 2,
            thread: "t".into(),
            cwd: "/w".into(),
            repository: false,
            action: Action::Publish {
                publish: Publish::Push,
                on: None,
                new_branch: true,
                with: Contents::default(),
            },
        };
        let first = git.start(&mut rpc, access, &shell, request).ok().unwrap();
        let mut sent = read(&first);
        let mut seen = Vec::new();
        for answer in [
            json!({"refs":[{"name":"main"},{"name":"feature/update"}],"nextCursor":null}),
            json!({"refName":"feature/update-2"}),
            json!({}),
        ] {
            let event = Event::Done {
                request_id: sent["id"].as_str().unwrap().into(),
                value: answer,
            };
            let (frame, _) = git.receive(&mut rpc, access, &shell, &event).unwrap();
            sent = read(&frame.unwrap());
            seen.push(sent["payload"].clone());
        }
        assert_eq!(seen[0]["refName"], "feature/update-2");
        assert_eq!(seen[0]["threadId"], "t");
        assert_eq!(seen[1]["branch"], "feature/update-2");
        assert_eq!(seen[1]["worktreePath"], "/w");
        assert_eq!(seen[2]["action"], "push");
        let finished = Event::Item {
            request_id: sent["id"].as_str().unwrap().into(),
            value: json!({"kind":"action_finished","result":{
                "branch":{"status":"skipped_not_requested"},
                "toast":{"title":"Pushed","cta":{"kind":"none"}}}}),
        };
        let (_, news) = git.receive(&mut rpc, access, &shell, &finished).unwrap();
        assert!(matches!(
            news,
            Some(News::Ended(_, Ok(Outcome::Published { title, .. }))) if title == "Pushed"
        ));
    }
}
