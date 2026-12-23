//! The open thread's source control: what its folder looks like and the actions its menu runs.
use super::*;
use std::collections::HashSet;
use std::sync::Arc;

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
    fn of_host(kind: Option<&str>) -> Self {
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub repo: bool,
    pub branch: Option<String>,
    pub term: Term,
    pub origin: bool,
    pub default_branch: bool,
    pub dirty: bool,
    pub changed: u64,
    pub upstream: bool,
    pub ahead: u64,
    pub behind: u64,
    pub ahead_of_default: Option<u64>,
    pub request: Option<OpenRequest>,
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
        let files = tree["files"].as_array().map_or(0, Vec::len) as u64;
        let request = &remote["pr"];
        Self {
            repo: local["isRepo"] == true,
            branch: filled(&local["refName"]).map(str::to_owned),
            term: Term::of_host(local["sourceControlProvider"]["kind"].as_str()),
            origin: local["hasPrimaryRemote"] == true,
            default_branch: local["isDefaultRef"] == true,
            dirty: local["hasWorkingTreeChanges"] == true,
            changed: tree["fileCount"].as_u64().unwrap_or(files),
            upstream: remote["hasUpstream"] == true,
            ahead: remote["aheadCount"].as_u64().unwrap_or(0),
            behind: remote["behindCount"].as_u64().unwrap_or(0),
            ahead_of_default: remote["aheadOfDefaultCount"].as_u64(),
            request: (request["state"] == "open")
                .then(|| {
                    Some(OpenRequest {
                        number: request["number"].as_u64()?,
                        url: web_address(&request["url"]),
                    })
                })
                .flatten(),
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
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub epoch: u64,
    pub thread: String,
    pub cwd: String,
    pub action: Action,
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
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The server's own words, or none.
    Action(String),
    Branches(String),
    ThreadBranch,
}

pub enum News {
    Status(String, Option<Arc<Status>>),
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
method!(Watch, "subscribeVcsStatus");
method!(Refresh, "vcs.refreshStatus");
method!(Pull, "vcs.pull");
method!(Run, "git.runStackedAction");
method!(CreateBranch, "vcs.createRef");

struct Folder {
    thread: String,
    cwd: String,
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
    stale: bool,
    refreshes: HashSet<String>,
    jobs: Vec<Job>,
}

type Frame = (String, String);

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
        if let Action::Publish { on, new_branch, .. } = &self.action {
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

    fn create(&self, rpc: &mut Session, shell: &Shell, name: &str) -> Option<Frame> {
        let mut payload = json!({"cwd": self.cwd, "refName": name, "switchRef": true});
        if shell.worktree(&self.thread) == Some(self.cwd.as_str()) {
            payload["threadId"] = self.thread.as_str().into();
        }
        rpc.request::<CreateBranch>(&payload).ok()
    }

    fn record(&self, rpc: &mut Session, shell: &Shell, branch: &str) -> Option<Frame> {
        rpc.request::<rpc::OrchestrationDispatchCommand>(&json!({
            "type": "thread.metadata.update", "commandId": compose::new_id().ok()?,
            "threadId": self.thread, "branch": branch,
            "worktreePath": shell.worktree(&self.thread),
        }))
        .ok()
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
            .map(|folder| (folder.thread.as_str(), folder.cwd.as_str()));
        if current != open {
            if let Some(old) = self.folder.take().and_then(|folder| folder.request) {
                frames.push(rpc.interrupt(&old));
            }
            if let Some((thread, cwd)) = open {
                let watch = rpc
                    .request::<Watch>(
                        &json!({"cwd": cwd, "threadId": thread, "omitWorkingTreeFiles": true}),
                    )
                    .ok();
                let (request, frame) = watch.unzip();
                frames.extend(frame);
                self.folder = Some(Folder {
                    thread: thread.into(),
                    cwd: cwd.into(),
                    request,
                    local: Value::Null,
                    remote: Value::Null,
                    status: None,
                });
                self.stale = true;
            }
        }
        if std::mem::take(&mut self.stale)
            && let Some(folder) = &self.folder
            && let Ok((id, frame)) =
                rpc.request::<Refresh>(&json!({"cwd": folder.cwd, "omitResult": true}))
        {
            self.refreshes.insert(id);
            frames.push(frame);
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
            || (new_branch && !access.operate)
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
        self.stale = true;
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
            return Some((None, folder.apply(value)));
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
                self.jobs.swap_remove(index);
                self.stale = true;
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
    fn apply(&mut self, value: &Value) -> Option<News> {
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
        Some(News::Status(self.thread.clone(), Some(status)))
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
                        return (Some(failed(&message)), None);
                    }
                    Some("action_finished") => {
                        let result = &value["result"];
                        let outcome = published(&result["toast"]);
                        let created = filled(&result["branch"]["name"])
                            .filter(|_| result["branch"]["status"] == "created");
                        let next = match created {
                            None => Next::End(Ok(outcome)),
                            Some(_) if !access.operate => Next::End(Err(Fault::ThreadBranch)),
                            Some(branch) => match request.record(rpc, shell, branch) {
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
                    (Stage::Record(Record::Run(publish)), _) => match request.run(rpc, publish) {
                        Some(frame) => Next::Wait(
                            Stage::Run {
                                phase: String::new(),
                            },
                            frame,
                            Some(Step::Phase(String::new())),
                        ),
                        None => failed(""),
                    },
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
                    (Stage::Create, Action::Publish { publish, .. }) => {
                        let frame = filled(&value["refName"])
                            .and_then(|branch| request.record(rpc, shell, branch));
                        match frame {
                            Some(frame) => {
                                Next::Wait(Stage::Record(Record::Run(*publish)), frame, None)
                            }
                            None => failed(""),
                        }
                    }
                    (Stage::Create, Action::Pull) | (Stage::Run { .. }, _) => failed(""),
                };
                (Some(next), None)
            }
            _ => (None, None),
        }
    }
}

fn published(toast: &Value) -> Outcome {
    let cta = &toast["cta"];
    Outcome::Published {
        title: filled(&toast["title"]).unwrap_or_default().into(),
        description: filled(&toast["description"]).map(str::to_owned),
        url: (cta["kind"] == "open_pr")
            .then(|| web_address(&cta["url"]))
            .flatten(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            action: Action::Publish {
                publish: Publish::Push,
                on: None,
                new_branch: true,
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
