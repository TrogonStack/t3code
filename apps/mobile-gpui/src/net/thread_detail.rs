//! The open thread's runs and agents, joined with what the thread list knows about it.
use super::*;
use crate::shell_model::open::{ChildShell, Facts};
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    Running,
    Waiting,
    Idle,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

impl Status {
    fn read(status: &str) -> Self {
        match status {
            "preparing" | "starting" | "queued" | "pending" => Self::Pending,
            "running" | "in_progress" => Self::Running,
            "waiting" | "blocked" => Self::Waiting,
            "completed" => Self::Completed,
            "failed" | "error" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "interrupted" | "rolled_back" => Self::Interrupted,
            _ => Self::Idle,
        }
    }

    pub fn active(self) -> bool {
        matches!(self, Self::Pending | Self::Running | Self::Waiting)
    }

    fn terminal(self) -> bool {
        !self.active() && self != Self::Idle
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Workflow {
        thread: String,
        subagent: String,
    },
    Subagent {
        thread: String,
        subagent: String,
        run: Option<String>,
        child: Option<String>,
    },
    Thread(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timing {
    pub started_ms: Option<i64>,
    pub completed_ms: Option<i64>,
}

impl Timing {
    pub fn elapsed(self, status: Status, now: i64) -> Option<i64> {
        let end = if status.active() {
            now
        } else {
            self.completed_ms?
        };
        Some((end - self.started_ms?).max(0)).filter(|&ms| ms > 0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub key: String,
    pub depth: usize,
    pub title: String,
    pub status: Status,
    pub child: Option<String>,
    pub runs_on: Option<String>,
    /// The machine and the thread there of an agent that works on another machine.
    pub remote: Option<(String, String)>,
    pub instance: String,
    pub driver: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub project: Option<String>,
    pub branch: Option<String>,
    pub folder: Option<String>,
    pub detail: Option<String>,
    pub timing: Timing,
    pub stop: Option<Stop>,
    pub workflow: Option<Workflow>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Workflow {
    pub name: String,
    pub phases: Vec<Phase>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PhaseTitle {
    Named(String),
    Number(u64),
    Agents,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Phase {
    pub key: Option<u64>,
    pub title: PhaseTitle,
    pub members: Vec<Member>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Queued,
    Working,
    Completed,
    Failed,
    Stopped,
}

impl Phase {
    pub fn tone(&self) -> Tone {
        let any = |f: fn(Status) -> bool| self.members.iter().any(|m| f(m.status));
        if self.members.iter().all(|m| m.status == Status::Pending) {
            Tone::Queued
        } else if any(|s| s.active() || s == Status::Idle) {
            Tone::Working
        } else if any(|s| s == Status::Failed) {
            Tone::Failed
        } else if self.members.iter().all(|m| m.status == Status::Completed) {
            Tone::Completed
        } else {
            Tone::Stopped
        }
    }

    pub fn completed(&self) -> usize {
        self.members
            .iter()
            .filter(|m| m.status == Status::Completed)
            .count()
    }
}

impl Workflow {
    /// The phase the header opens: the one at work, else a failed one, else the last one filled.
    pub fn current(&self) -> Option<Option<u64>> {
        let with = |tone| self.phases.iter().find(|phase| phase.tone() == tone);
        with(Tone::Working)
            .or_else(|| with(Tone::Failed))
            .or_else(|| self.phases.iter().rfind(|phase| !phase.members.is_empty()))
            .map(|phase| phase.key)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub key: String,
    pub title: String,
    pub status: Status,
    pub child: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub speed: Option<String>,
    pub prompt: Option<String>,
    pub error: Option<String>,
    pub timing: Timing,
    pub below: Vec<Agent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tally {
    pub live: usize,
    pub total: usize,
    pub settled: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunStop {
    pub run: String,
    pub unresponsive: bool,
    /// The run already ended and only its background work is left.
    pub background: bool,
}

/// A repository other than the thread's own folder that its turns changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub path: String,
    pub name: String,
    pub cwd: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detail {
    pub facts: Facts,
    /// The thread's own data has arrived, not only its row.
    pub loaded: bool,
    pub stop: Option<RunStop>,
    pub active_run: Option<String>,
    pub merge_run: Option<String>,
    /// The thread runs in a worktree that may not be ready yet.
    pub wants_worktree: bool,
    pub tally: Option<Tally>,
    pub agents: Vec<Agent>,
    /// The repository changed last comes first.
    pub changed: Vec<Changed>,
    pub turns: Arc<[turns::Turn]>,
}

struct Scope {
    id: String,
    /// The newest turn checkpoint, or -1.
    latest: i64,
    repository: Changed,
}

struct Run {
    ordinal: i64,
    status: String,
    started: bool,
    /// Set once the run prepared a workspace: whether that was a worktree.
    worktree: Option<bool>,
}

#[derive(Default)]
pub(super) struct Projection {
    loaded: bool,
    sequence: Option<u64>,
    runs: HashMap<String, Run>,
    agents: Vec<Value>,
    stops: Vec<Value>,
    scopes: Vec<Scope>,
    checkpoints: turns::Checkpoints,
    last: Option<Arc<Detail>>,
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key].as_str()
}

fn filled(value: &Value, key: &str) -> Option<String> {
    text(value, key)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

fn at(value: &Value, key: &str) -> Option<i64> {
    text(value, key).and_then(crate::shell_model::timestamp_ms)
}

fn list<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value[key].as_array().into_iter().flatten()
}

fn status(agent: &Value) -> Status {
    Status::read(text(agent, "status").unwrap_or_default())
}

fn order(agent: &Value) -> i64 {
    at(agent, "startedAt")
        .or_else(|| at(agent, "updatedAt"))
        .unwrap_or(0)
}

fn prompt_title(prompt: &str) -> String {
    if prompt.encode_utf16().count() <= 80 {
        return prompt.into();
    }
    let mut units = 0;
    let kept: String = prompt
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= 77
        })
        .collect();
    format!("{kept}...")
}

/// `Subagent: x` reads as `x`, and `/root/a/check_api` as `Check Api`.
pub fn display_title(title: &str) -> String {
    let title = match title.get(..9) {
        Some(prefix) if prefix.eq_ignore_ascii_case("subagent:") => title[9..].trim_start(),
        _ => title,
    };
    let Some(name) = title
        .strip_prefix("/root/")
        .and_then(|path| path.trim_end_matches('/').rsplit('/').next())
    else {
        return title.into();
    };
    let words: Vec<String> = name
        .split(|c: char| c == '_' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut letters = word.chars();
            let first = letters.next().map(|c| c.to_uppercase().to_string());
            format!("{}{}", first.unwrap_or_default(), letters.as_str())
        })
        .collect();
    if words.is_empty() {
        title.into()
    } else {
        words.join(" ")
    }
}

fn preview(text: Option<&str>) -> Option<String> {
    let text = text?.trim();
    if text
        .get(..29)
        .is_some_and(|start| start.eq_ignore_ascii_case("child task ended with status "))
    {
        return None;
    }
    let plain = activity::plain(text);
    let mut units = 0;
    let kept: String = plain
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= 280
        })
        .collect();
    let cut = kept.len() < plain.len();
    (!kept.is_empty()).then(|| {
        if cut {
            format!("{}…", kept.trim_end())
        } else {
            kept
        }
    })
}

fn option(selection: &Value, id: &str) -> Option<String> {
    list(selection, "options")
        .find(|option| option["id"] == id)
        .and_then(|option| filled(option, "value"))
}

fn folder_name(path: &str) -> Option<String> {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

fn stop(agent: &Value) -> Option<Stop> {
    if !status(agent).active() {
        return None;
    }
    let thread = text(agent, "threadId")?.to_owned();
    let subagent = text(agent, "id")?.to_owned();
    let native = agent["origin"] == "provider_native" && agent["driver"] == "claudeAgent";
    let task = &agent["nativeTaskRef"];
    if agent["workflow"].is_object() {
        let known = filled(task, "nativeId").is_some();
        return (native && known && status(agent) == Status::Running)
            .then_some(Stop::Workflow { thread, subagent });
    }
    let run = text(agent, "runId").map(str::to_owned);
    let child = text(agent, "childThreadId").map(str::to_owned);
    if agent["origin"] == "app_owned" && child.is_some() {
        return Some(Stop::Subagent {
            thread,
            subagent,
            run,
            child,
        });
    }
    let strong = task["strength"] == "strong" && !task["nativeId"].is_null();
    (native && run.is_some() && strong).then_some(Stop::Subagent {
        thread,
        subagent,
        run,
        child: None,
    })
}

fn shell_status(shell: &ChildShell) -> Status {
    Status::read(shell.activity.as_deref().unwrap_or(&shell.status))
}

struct Node {
    agent: Agent,
    below: Vec<Node>,
    active: bool,
    sort_ms: i64,
}

impl Node {
    fn sort(nodes: &mut [Node]) {
        nodes.sort_by(|a, b| {
            b.active
                .cmp(&a.active)
                .then_with(|| b.sort_ms.cmp(&a.sort_ms))
                .then_with(|| a.agent.key.cmp(&b.agent.key))
        });
    }

    fn flatten(nodes: Vec<Node>, into: &mut Vec<Agent>) {
        for node in nodes {
            into.push(node.agent);
            Node::flatten(node.below, into);
        }
    }
}

struct Tree<'a> {
    facts: &'a Facts,
    shells: HashMap<&'a str, &'a ChildShell>,
    below: HashMap<&'a str, Vec<&'a ChildShell>>,
    visited: HashSet<String>,
}

impl<'a> Tree<'a> {
    fn new(id: &str, facts: &'a Facts) -> Self {
        let mut below: HashMap<&str, Vec<&ChildShell>> = HashMap::new();
        for shell in &facts.children {
            below.entry(&shell.parent).or_default().push(shell);
        }
        Self {
            facts,
            shells: facts.children.iter().map(|s| (s.id.as_str(), s)).collect(),
            below,
            visited: HashSet::from([id.to_owned()]),
        }
    }

    fn nested(&mut self, parent: &str, depth: usize) -> Vec<Node> {
        let mut nodes = Vec::new();
        for shell in self.below.get(parent).cloned().unwrap_or_default() {
            if !self.visited.contains(&shell.id) {
                nodes.push(self.node(format!("thread:{}", shell.id), depth, Some(&shell.id), None));
            }
        }
        Node::sort(&mut nodes);
        nodes
    }

    fn node(
        &mut self,
        key: String,
        depth: usize,
        child: Option<&str>,
        agent: Option<&Value>,
    ) -> Node {
        if let Some(child) = child {
            self.visited.insert(child.into());
        }
        let shell = child.and_then(|child| self.shells.get(child).copied());
        let mut state = agent.map(status);
        let mut timing = agent.map_or(Timing::default(), |agent| Timing {
            started_ms: at(agent, "startedAt"),
            completed_ms: at(agent, "completedAt"),
        });
        let mut reopened = false;
        // A finished agent's thread can run again without the parent hearing of it.
        if let (Some(agent), Some(shell)) = (agent, shell)
            && !agent["workflow"].is_object()
            && !status(agent).active()
        {
            let seen = at(agent, "completedAt")
                .or_else(|| at(agent, "updatedAt"))
                .unwrap_or(0);
            let live = shell.activity.is_some() || shell.status == "queued";
            let latest = shell.requested_ms.max(shell.started_ms).unwrap_or(0);
            if live || latest > seen {
                reopened = true;
                state = Some(shell_status(shell));
                timing = Timing {
                    started_ms: if live {
                        shell.activity_started_ms
                    } else {
                        shell.started_ms
                    },
                    completed_ms: (!live).then_some(shell.completed_ms).flatten(),
                };
            }
        }
        let state = state
            .or_else(|| shell.map(shell_status))
            .unwrap_or(Status::Idle);
        if let (None, Some(shell)) = (agent, shell) {
            timing = Timing {
                started_ms: if state.active() {
                    shell.activity_started_ms
                } else {
                    shell.started_ms
                },
                completed_ms: shell.completed_ms,
            };
        }
        if state.active() {
            timing.completed_ms = None;
        }
        let below = child.map_or_else(Vec::new, |child| self.nested(child, depth + 1));
        let sort_ms = [
            timing.started_ms,
            timing.completed_ms,
            agent.and_then(|agent| at(agent, "updatedAt")),
            shell.and_then(|shell| shell.updated_ms),
        ]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(0);
        let stop = agent.and_then(stop).or_else(|| {
            let native = agent.is_some_and(|agent| agent["origin"] == "provider_native");
            shell
                .filter(|_| !native && state.active())
                .map(|shell| Stop::Thread(shell.id.clone()))
        });
        let workflow = agent
            .filter(|agent| agent["workflow"].is_object())
            .map(|agent| self.workflow(agent));
        let active = state.active()
            || below.iter().any(|node| node.active)
            || workflow.as_ref().is_some_and(|workflow| {
                workflow.phases.iter().flat_map(|p| &p.members).any(|m| {
                    m.below.iter().any(|agent| agent.status.active())
                        || m.child
                            .as_deref()
                            .and_then(|child| self.shells.get(child))
                            .is_some_and(|shell| shell_status(shell).active())
                })
            });
        Node {
            agent: self.agent(
                key, depth, child, agent, shell, state, timing, reopened, stop, workflow,
            ),
            active,
            below,
            sort_ms,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn agent(
        &self,
        key: String,
        depth: usize,
        child: Option<&str>,
        agent: Option<&Value>,
        shell: Option<&ChildShell>,
        status: Status,
        timing: Timing,
        reopened: bool,
        stop: Option<Stop>,
        workflow: Option<Workflow>,
    ) -> Agent {
        let title = match agent {
            Some(agent) => text(agent, "title").map_or_else(
                || prompt_title(text(agent, "prompt").unwrap_or_default()),
                str::to_owned,
            ),
            None => shell.map(|shell| shell.title.clone()).unwrap_or_default(),
        };
        let detail = agent.filter(|_| !reopened).and_then(|agent| {
            let (result, progress) = (text(agent, "result"), text(agent, "progress"));
            let filled = |text: Option<&'_ str>| text.is_some_and(|text| !text.trim().is_empty());
            let first = if status.terminal() { result } else { progress };
            preview(if filled(first) {
                first
            } else if status.terminal() {
                progress
            } else {
                result
            })
        });
        let selection = agent.map(|agent| &agent["modelSelection"]);
        let place = shell.filter(|shell| {
            let folder = shell.worktree.as_deref();
            folder.is_some() && folder != self.facts.workspace()
        });
        Agent {
            key,
            depth,
            title: display_title(&title),
            status,
            child: child.map(str::to_owned),
            runs_on: agent.and_then(|agent| filled(&agent["remoteChild"], "label")),
            remote: agent.and_then(|agent| super::subagents::remote(&agent["remoteChild"])),
            instance: agent
                .and_then(|agent| filled(agent, "providerInstanceId"))
                .or_else(|| shell.map(|shell| shell.instance.clone()))
                .unwrap_or_default(),
            driver: agent
                .filter(|agent| !agent["remoteChild"].is_object())
                .and_then(|agent| filled(agent, "driver")),
            model: agent
                .and_then(|agent| filled(agent, "model"))
                .or_else(|| selection.and_then(|selection| filled(selection, "model")))
                .or_else(|| shell.and_then(|s| (!s.model.is_empty()).then(|| s.model.clone()))),
            effort: selection.and_then(|selection| {
                option(selection, "effort").or_else(|| option(selection, "reasoningEffort"))
            }),
            project: shell
                .filter(|shell| shell.project != self.facts.project)
                .map(|shell| shell.project_title.clone())
                .filter(|title| !title.is_empty()),
            branch: place.and_then(|shell| shell.branch.clone()),
            folder: place
                .filter(|shell| shell.branch.is_none())
                .and_then(|shell| folder_name(shell.worktree.as_deref()?)),
            detail,
            timing,
            stop,
            workflow,
        }
    }

    fn workflow(&mut self, agent: &Value) -> Workflow {
        let flow = &agent["workflow"];
        let coordinator = status(agent);
        let mut titles: std::collections::BTreeMap<u64, Option<String>> = Default::default();
        let mut members = Vec::new();
        for item in list(flow, "agents") {
            let phase = item["phaseIndex"].as_u64();
            if let Some(phase) = phase {
                let title = titles.entry(phase).or_default();
                *title = filled(item, "phaseTitle").or(title.take());
            }
            members.push((phase, item["index"].as_u64().unwrap_or(0), item));
        }
        for phase in list(flow, "phases") {
            if let Some(index) = phase["index"].as_u64() {
                titles.insert(index, filled(phase, "title"));
            }
        }
        members.sort_by_key(|(_, index, _)| *index);
        for (_, _, item) in &members {
            if let Some(child) = text(item, "childThreadId") {
                self.visited.insert(child.into());
            }
        }
        let id = text(agent, "id").unwrap_or_default();
        let build = |tree: &mut Self, wanted: Option<u64>| -> Vec<Member> {
            let mut built = Vec::new();
            for (_, index, item) in members.iter().filter(|(phase, ..)| *phase == wanted) {
                let state = match text(item, "state") {
                    Some("queued" | "running") if coordinator.terminal() => coordinator,
                    state => Status::read(state.unwrap_or_default()),
                };
                let started_ms = item["startedAt"].as_i64();
                let completed_ms = state
                    .terminal()
                    .then(|| {
                        item["completedAt"]
                            .as_i64()
                            .or_else(|| Some(started_ms? + item["durationMs"].as_i64()?))
                            .or_else(|| at(agent, "completedAt"))
                    })
                    .flatten();
                let result = preview(text(item, "result"));
                let failed = state == Status::Failed;
                let child = filled(item, "childThreadId");
                let mut below = Vec::new();
                if let Some(child) = &child {
                    Node::flatten(tree.nested(child, 1), &mut below);
                }
                built.push(Member {
                    key: format!("{id}:agent:{index}"),
                    title: display_title(text(item, "label").unwrap_or_default()),
                    status: state,
                    child: child.filter(|child| tree.shells.contains_key(child.as_str())),
                    model: filled(item, "model"),
                    effort: filled(item, "effort"),
                    speed: filled(item, "speed"),
                    prompt: if failed {
                        preview(text(item, "prompt"))
                    } else {
                        result
                            .clone()
                            .filter(|_| state.terminal())
                            .or_else(|| preview(text(item, "prompt")))
                    },
                    error: result.filter(|_| failed),
                    timing: Timing {
                        started_ms,
                        completed_ms,
                    },
                    below,
                });
            }
            built
        };
        let mut phases: Vec<Phase> = Vec::new();
        for (index, title) in titles {
            phases.push(Phase {
                key: Some(index),
                title: title.map_or(PhaseTitle::Number(index + 1), PhaseTitle::Named),
                members: build(self, Some(index)),
            });
        }
        let rest = build(self, None);
        if !rest.is_empty() {
            phases.push(Phase {
                key: None,
                title: if phases.is_empty() {
                    PhaseTitle::Agents
                } else {
                    PhaseTitle::Other
                },
                members: rest,
            });
        }
        Workflow {
            name: filled(flow, "name").unwrap_or_else(|| {
                text(agent, "title").map_or_else(
                    || prompt_title(text(agent, "prompt").unwrap_or_default()),
                    str::to_owned,
                )
            }),
            phases,
        }
    }
}

impl Projection {
    fn run(&mut self, run: &Value) {
        let Some(id) = text(run, "id") else { return };
        self.runs.insert(
            id.into(),
            Run {
                ordinal: run["ordinal"].as_i64().unwrap_or(0),
                status: text(run, "status").unwrap_or_default().into(),
                started: !run["startedAt"].is_null(),
                worktree: text(&run["workspacePreparation"], "type").map(|kind| kind == "worktree"),
            },
        );
    }

    fn scope(&mut self, scope: &Value) -> bool {
        let Some((id, path, cwd)) = text(scope, "id")
            .and_then(|id| Some((id, filled(scope, "repositoryPath")?, filled(scope, "cwd")?)))
        else {
            return false;
        };
        let latest = self
            .scopes
            .iter()
            .find(|known| known.id == id)
            .map_or(-1, |s| s.latest);
        self.scopes.retain(|known| known.id != id);
        let name = text(scope, "label").map(str::to_owned);
        self.scopes.push(Scope {
            id: id.into(),
            latest,
            repository: Changed {
                name: name
                    .or_else(|| folder_name(&cwd))
                    .unwrap_or_else(|| cwd.clone()),
                path,
                cwd,
            },
        });
        self.scopes.sort_by_cached_key(|scope| {
            let Changed { name, path, .. } = &scope.repository;
            (name.to_lowercase(), path.clone())
        });
        true
    }

    fn checkpoint(&mut self, checkpoint: &Value) -> bool {
        let ordinal = checkpoint["ordinalWithinScope"]
            .as_i64()
            .filter(|_| !checkpoint["runId"].is_null());
        let scope = self
            .scopes
            .iter_mut()
            .find(|scope| text(checkpoint, "scopeId") == Some(&scope.id));
        match scope.zip(ordinal) {
            Some((scope, ordinal)) if ordinal > scope.latest => {
                scope.latest = ordinal;
                true
            }
            _ => false,
        }
    }

    fn changed(&self) -> Vec<Changed> {
        let mut scopes: Vec<&Scope> = self.scopes.iter().collect();
        scopes.sort_by_key(|scope| std::cmp::Reverse(scope.latest));
        scopes
            .into_iter()
            .map(|scope| scope.repository.clone())
            .collect()
    }

    fn upsert(items: &mut Vec<Value>, item: &Value) {
        match items.iter_mut().find(|known| known["id"] == item["id"]) {
            Some(known) => *known = item.clone(),
            None => items.push(item.clone()),
        }
    }

    fn interrupt(item: &Value) -> bool {
        matches!(
            text(item, "type"),
            Some("run_interrupt_request" | "run_interrupt_result")
        )
    }

    /// Returns whether anything this screen shows may have changed.
    pub(super) fn apply(&mut self, frame: &Value) -> bool {
        match text(frame, "kind") {
            Some("snapshot") => {
                let projection = &frame["projection"];
                *self = Self {
                    loaded: true,
                    sequence: frame["snapshotSequence"].as_u64(),
                    agents: list(projection, "subagents").cloned().collect(),
                    stops: list(projection, "turnItems")
                        .filter(|item| Self::interrupt(item))
                        .cloned()
                        .collect(),
                    checkpoints: turns::Checkpoints::load(projection),
                    last: self.last.take(),
                    ..Default::default()
                };
                for run in list(projection, "runs") {
                    self.run(run);
                }
                for scope in list(projection, "checkpointScopes") {
                    self.scope(scope);
                }
                for checkpoint in list(projection, "checkpoints") {
                    self.checkpoint(checkpoint);
                }
                true
            }
            Some("event") => {
                let sequence = frame["sequence"].as_u64();
                if sequence.is_some() && sequence <= self.sequence {
                    return false;
                }
                let payload = &frame["event"]["payload"];
                match text(&frame["event"], "type") {
                    Some("run.created" | "run.updated") => self.run(payload),
                    Some("subagent.updated") => Self::upsert(&mut self.agents, payload),
                    Some("turn-item.updated") if Self::interrupt(payload) => {
                        Self::upsert(&mut self.stops, payload);
                    }
                    Some(kind) if self.checkpoints.apply(kind, payload) => {
                        if kind == "checkpoint.captured" {
                            self.checkpoint(payload);
                        } else {
                            self.scope(payload);
                        }
                    }
                    _ => return false,
                }
                self.sequence = sequence.or(self.sequence);
                true
            }
            _ => false,
        }
    }

    fn latest(&self, wanted: impl Fn(&Run) -> bool) -> Option<(&String, &Run)> {
        self.runs
            .iter()
            .filter(|(_, run)| wanted(run))
            .max_by_key(|(_, run)| run.ordinal)
    }

    fn stop(&self) -> Option<RunStop> {
        let active =
            self.latest(|run| matches!(run.status.as_str(), "preparing" | "starting" | "running"));
        let (id, _) = active.or_else(|| self.latest(|run| run.status != "queued"))?;
        let mut items = self
            .stops
            .iter()
            .filter(|item| text(item, "runId") == Some(id) && item["status"] != "cancelled");
        if items
            .clone()
            .any(|item| item["type"] == "run_interrupt_result")
        {
            return None;
        }
        let unresponsive = items.next_back()?["unresponsiveAt"].is_string();
        (active.is_some() || unresponsive).then(|| RunStop {
            run: id.clone(),
            unresponsive,
            background: active.is_none(),
        })
    }

    fn rolled_back(&self, run: Option<&str>) -> bool {
        run.and_then(|run| self.runs.get(run))
            .is_some_and(|run| run.status == "rolled_back")
    }

    fn tally(&self) -> Option<Tally> {
        let eligible: Vec<&Value> = self
            .agents
            .iter()
            .filter(|agent| !self.rolled_back(text(agent, "runId")))
            .collect();
        let latest = eligible
            .iter()
            .rev()
            .max_by_key(|agent| at(agent, "updatedAt"))?;
        let active = self.latest(|run| {
            matches!(
                run.status.as_str(),
                "preparing" | "starting" | "running" | "waiting"
            )
        });
        let started = self
            .latest(|run| run.started && run.status != "rolled_back")
            .map(|(id, _)| id.as_str());
        let run = match active {
            Some((id, _)) => Some(id.as_str()),
            None => started
                .filter(|id| {
                    eligible
                        .iter()
                        .any(|agent| text(agent, "runId") == Some(id))
                })
                .or_else(|| text(latest, "runId")),
        };
        let shown: Vec<&&Value> = eligible
            .iter()
            .filter(|agent| {
                text(agent, "runId") == run
                    || status(agent).active()
                    || agent["workflow"].is_object()
            })
            .collect();
        let live = shown.iter().filter(|agent| status(agent).active()).count();
        let reachable = active.is_some()
            || run.is_none()
            || started.is_none()
            || run == started
            || live > 0
            || shown.iter().any(|agent| agent["workflow"].is_object());
        (reachable && !shown.is_empty()).then(|| Tally {
            live,
            total: shown.len(),
            settled: shown.iter().filter(|a| status(a).terminal()).count(),
        })
    }

    fn agents(&self, id: &str, facts: &Facts) -> Vec<Agent> {
        let mut tree = Tree::new(id, facts);
        let (mut children, mut remote, mut native): (Vec<&Value>, Vec<&Value>, Vec<&Value>) =
            Default::default();
        let mut dropped = HashSet::new();
        let threads = |agent: &Value| -> Vec<String> {
            text(agent, "childThreadId")
                .into_iter()
                .chain(list(&agent["workflow"], "agents").filter_map(|a| text(a, "childThreadId")))
                .map(str::to_owned)
                .collect()
        };
        for agent in &self.agents {
            if self.rolled_back(text(agent, "runId")) {
                dropped.extend(threads(agent));
                continue;
            }
            let rank = |agent: &Value| match status(agent) {
                Status::Running | Status::Waiting => 2,
                Status::Pending if agent["remoteChild"].is_object() => 1,
                _ => 0,
            };
            let keep = |group: &mut Vec<&'_ Value>, same: &dyn Fn(&Value) -> bool| match group
                .iter()
                .position(|known| same(known))
            {
                None => true,
                Some(at) => {
                    let old = group[at];
                    let newer = (rank(agent), order(agent)) >= (rank(old), order(old));
                    if newer {
                        group.remove(at);
                    }
                    newer
                }
            };
            if let Some(child) = text(agent, "childThreadId") {
                if keep(&mut children, &|known| {
                    text(known, "childThreadId") == Some(child)
                }) {
                    children.push(agent);
                }
            } else if agent["remoteChild"].is_object() {
                let far = &agent["remoteChild"];
                if keep(&mut remote, &|known| {
                    known["remoteChild"]["environmentId"] == far["environmentId"]
                        && known["remoteChild"]["threadId"] == far["threadId"]
                }) {
                    remote.push(agent);
                }
            } else {
                native.push(agent);
            }
        }
        for agent in children.iter().chain(&native) {
            for child in list(&agent["workflow"], "agents") {
                if let Some(child) = text(child, "childThreadId") {
                    tree.visited.insert(child.into());
                }
            }
            for thread in threads(agent) {
                dropped.remove(&thread);
            }
        }
        let mut nodes = Vec::new();
        for agent in children {
            let child = text(agent, "childThreadId").unwrap_or_default();
            if !tree.visited.contains(child) {
                nodes.push(tree.node(format!("thread:{child}"), 0, Some(child), Some(agent)));
            }
        }
        for shell in tree.below.get(id).cloned().unwrap_or_default() {
            if !tree.visited.contains(&shell.id) && !dropped.contains(&shell.id) {
                nodes.push(tree.node(format!("thread:{}", shell.id), 0, Some(&shell.id), None));
            }
        }
        for agent in remote.into_iter().chain(native) {
            let key = format!("subagent:{}", text(agent, "id").unwrap_or_default());
            nodes.push(tree.node(key, 0, None, Some(agent)));
        }
        Node::sort(&mut nodes);
        let mut agents = Vec::new();
        Node::flatten(nodes, &mut agents);
        agents
    }

    /// The screen's facts, when they differ from the last ones.
    pub(super) fn workspace(&self) -> Option<&str> {
        self.last.as_ref()?.facts.workspace()
    }

    pub(super) fn update(&mut self, id: &str, shell: &Shell) -> Option<Arc<Detail>> {
        let facts = shell.facts(id)?;
        let merge_run = self
            .latest(|run| matches!(run.status.as_str(), "waiting" | "completed"))
            .filter(|(_, run)| {
                !self.runs.values().any(|newer| {
                    newer.ordinal > run.ordinal
                        && matches!(newer.status.as_str(), "preparing" | "starting" | "running")
                })
            })
            .map(|(id, _)| id.clone());
        let detail = Detail {
            loaded: self.loaded,
            stop: self.stop(),
            active_run: self
                .latest(|run| {
                    matches!(
                        run.status.as_str(),
                        "preparing" | "starting" | "running" | "waiting"
                    )
                })
                .map(|(id, _)| id.clone()),
            merge_run,
            wants_worktree: !self.loaded
                || self
                    .latest(|run| run.worktree.is_some())
                    .is_some_and(|(_, run)| run.worktree == Some(true)),
            tally: self.tally(),
            agents: self.agents(id, &facts),
            changed: self.changed(),
            turns: self.checkpoints.turns(),
            facts,
        };
        if self.last.as_deref() == Some(&detail) {
            return None;
        }
        let detail = Arc::new(detail);
        self.last = Some(detail.clone());
        Some(detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(threads: Value) -> Shell {
        let mut shell = Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{
            "projects":[{"id":"p","title":"P","workspaceRoot":"/repo"}],"threads":threads}}));
        shell
    }

    fn snapshot(runs: Value, subagents: Value, items: Value) -> Value {
        json!({"kind":"snapshot","snapshotSequence":1,"projection":{
            "thread":{"id":"t"},"runs":runs,"subagents":subagents,"turnItems":items}})
    }

    #[test]
    fn a_stop_waits_until_the_agent_answers_and_outlives_the_run_only_when_ignored() {
        let shell = shell(json!([{"id":"t","projectId":"p","title":"T"}]));
        let mut projection = Projection::default();
        let request = |extra: Value| {
            let mut item = json!({"id":"i","type":"run_interrupt_request","runId":"r",
                "status":"running","startedAt":"2026-01-01T00:00:00Z"});
            if let (Some(item), Some(extra)) = (item.as_object_mut(), extra.as_object()) {
                item.extend(extra.clone());
            }
            item
        };
        let run = |status: &str| json!([{"id":"r","ordinal":1,"status":status,"startedAt":"x"}]);
        let mut stop = |runs: Value, items: Value| {
            projection.apply(&snapshot(runs, json!([]), items));
            projection.update("t", &shell);
            projection.stop()
        };
        let waiting = stop(run("running"), json!([request(json!({}))])).unwrap();
        assert!(!waiting.unresponsive && !waiting.background);
        assert_eq!(stop(run("completed"), json!([request(json!({}))])), None);
        let ignored = request(json!({"unresponsiveAt":"2026-01-01T00:01:00Z"}));
        let left = stop(run("completed"), json!([ignored.clone()])).unwrap();
        assert!(left.unresponsive && left.background);
        let answered =
            json!({"id":"j","type":"run_interrupt_result","runId":"r","status":"completed"});
        assert_eq!(stop(run("running"), json!([ignored, answered])), None);
    }

    #[test]
    fn agents_list_live_work_first_with_nested_threads_and_reach_their_stop() {
        let shell = shell(json!([
            {"id":"t","projectId":"p","title":"T"},
            {"id":"c","projectId":"p","title":"Child","status":"completed",
                "activityRunStatus":"running","activityRunStartedAt":"2026-01-01T02:00:00Z",
                "lineage":{"parentThreadId":"t","relationshipToParent":"subagent"}},
            {"id":"n","projectId":"p","title":"Nested","status":"completed",
                "lineage":{"parentThreadId":"c","relationshipToParent":"subagent"}},
        ]));
        let mut projection = Projection::default();
        projection.apply(&snapshot(
            json!([{"id":"r","ordinal":1,"status":"completed","startedAt":"x"},
                {"id":"old","ordinal":0,"status":"rolled_back","startedAt":"x"}]),
            json!([
                {"id":"s1","threadId":"t","runId":"r","origin":"app_owned","childThreadId":"c",
                    "title":"Subagent: Check","status":"completed","result":"**Done**",
                    "startedAt":"2026-01-01T00:00:00Z","completedAt":"2026-01-01T01:00:00Z",
                    "updatedAt":"2026-01-01T01:00:00Z"},
                {"id":"s2","threadId":"t","runId":"r","origin":"provider_native",
                    "childThreadId":null,"title":"/root/fix_api","status":"completed",
                    "result":"**All** good","startedAt":"2026-01-01T03:00:00Z",
                    "completedAt":"2026-01-01T03:00:09Z","updatedAt":"2026-01-01T03:00:09Z"},
                {"id":"s3","threadId":"t","runId":"old","childThreadId":null,"title":"Gone",
                    "status":"completed","updatedAt":"2026-01-01T03:00:09Z"},
            ]),
            json!([]),
        ));
        let detail = projection.update("t", &shell).unwrap();
        let rows: Vec<_> = detail
            .agents
            .iter()
            .map(|a| (a.title.as_str(), a.depth, a.status))
            .collect();
        assert_eq!(
            rows,
            [
                ("Check", 0, Status::Running),
                ("Nested", 1, Status::Completed),
                ("Fix Api", 0, Status::Completed),
            ]
        );
        assert_eq!(detail.agents[0].stop, Some(Stop::Thread("c".into())));
        assert_eq!(detail.agents[2].detail.as_deref(), Some("All good"));
        assert_eq!(
            detail.tally,
            Some(Tally {
                live: 0,
                total: 2,
                settled: 2
            })
        );
        assert!(projection.update("t", &shell).is_none());
    }

    #[test]
    fn a_workflow_opens_its_working_phase_and_keeps_undeclared_ones() {
        let shell = shell(json!([{"id":"t","projectId":"p","title":"T"}]));
        let mut projection = Projection::default();
        let agent = |index: u64, phase: Value, state: &str| json!({"index":index,"label":format!("A{index}"),"phaseIndex":phase,"state":state});
        projection.apply(&snapshot(
            json!([{"id":"r","ordinal":1,"status":"running","startedAt":"x"}]),
            json!([{"id":"w","threadId":"t","runId":"r","origin":"provider_native",
                "driver":"claudeAgent","nativeTaskRef":{"nativeId":"task","strength":"weak"},
                "childThreadId":null,"title":"Review","status":"running",
                "updatedAt":"2026-01-01T00:00:00Z",
                "workflow":{"name":"review","phases":[{"index":0,"title":"Find"}],"agents":[
                    agent(1, json!(1), "running"), agent(0, json!(0), "completed"),
                    agent(2, Value::Null, "queued")]}}]),
            json!([]),
        ));
        let detail = projection.update("t", &shell).unwrap();
        let agent = &detail.agents[0];
        let flow = agent.workflow.as_ref().unwrap();
        let phases: Vec<_> = flow.phases.iter().map(|p| (&p.title, p.tone())).collect();
        assert_eq!(
            phases,
            [
                (&PhaseTitle::Named("Find".into()), Tone::Completed),
                (&PhaseTitle::Number(2), Tone::Working),
                (&PhaseTitle::Other, Tone::Queued),
            ]
        );
        assert_eq!(flow.current(), Some(Some(1)));
        assert_eq!(
            agent.stop,
            Some(Stop::Workflow {
                thread: "t".into(),
                subagent: "w".into()
            })
        );
    }
}
