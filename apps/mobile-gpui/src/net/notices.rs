//! What the open thread's banners and sheets show, read from the shell and the thread feed.
use super::requests::Approval;
use super::*;
use crate::shell_model::open_thread::{Child, SideChat, subagent_title};
use crate::shell_model::{Shell, ThreadRow, timestamp_ms};
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub known: bool,
    /// The provider has a session for this thread.
    pub started: bool,
    pub row: ThreadRow,
    pub parent: Option<String>,
    pub snoozed_until: Option<String>,
    pub latest_run: Option<String>,
    pub active_run: Option<String>,
    pub handoff: Option<Handoff>,
    /// Where a moved thread came from while it still has limited access here.
    pub adopt: Option<String>,
    pub limit: Option<Limit>,
    pub recovery: Option<Recovery>,
    pub tasks: Vec<Task>,
    pub side_chats: Vec<SideChat>,
    pub asking: Vec<Child>,
    pub approvals: Vec<ChildApprovals>,
    pub extensions: Vec<String>,
    pub guest: Option<Guest>,
    pub missing: Option<Missing>,
    pub subagent: Option<Subagent>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Handoff {
    pub id: String,
    pub environment: String,
    pub label: String,
    pub stage: Stage,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    Pending,
    Departing,
    Departed { thread: String },
    Failed { error: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub run: String,
    pub reset_at: Option<String>,
    pub ended_ms: Option<i64>,
    pub code: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recovery {
    pub run: String,
    pub reset_at: String,
    pub auto_resume: bool,
    pub snooze: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TaskKind {
    Subagent,
    Command,
    Monitor,
    Background,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub id: String,
    pub kind: TaskKind,
    pub label: Option<String>,
    pub command: Option<String>,
    pub awaited: bool,
    pub child: Option<ChildTarget>,
    /// The thread and turn item whose output can be watched.
    pub output: Option<(String, String)>,
    pub evidence: Option<Evidence>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChildTarget {
    /// Set when the child runs in another environment.
    pub environment: Option<String>,
    pub thread: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Evidence {
    pub quiet: bool,
    pub state: &'static str,
    pub label: Option<String>,
    pub at_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChildApprovals {
    pub thread: String,
    pub title: String,
    pub requests: Vec<Approval>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Guest {
    pub id: String,
    pub expires_ms: Option<i64>,
    pub name: Option<String>,
    pub waiting: Vec<GuestMessage>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuestMessage {
    pub id: String,
    pub text: String,
    pub files: Vec<super::transcript::File>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Missing {
    pub path: String,
    pub key: String,
    /// The missing folder is the project's own, not a worktree.
    pub project: bool,
    pub movable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Subagent {
    pub status: Option<String>,
    pub started_ms: Option<i64>,
    pub completed_ms: Option<i64>,
    pub selection: Value,
    pub reported: Value,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn time(value: &Value, key: &str) -> Option<i64> {
    value[key].as_str().and_then(timestamp_ms)
}

fn list<'a>(value: &'a Value, key: &str) -> impl DoubleEndedIterator<Item = &'a Value> {
    value[key].as_array().into_iter().flatten()
}

fn missing_path(error: &str) -> Option<&str> {
    let path = error
        .strip_prefix("This thread's workspace folder no longer exists or is not a directory: ")?;
    Some(
        path.strip_suffix(". Restore the folder at this path before retrying.")
            .unwrap_or(path),
    )
}

impl Handoff {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            id: text(value, "handoffId")?,
            environment: text(value, "environmentId")?,
            label: text(value, "label").unwrap_or_default(),
            stage: match value["state"].as_str()? {
                "pending" => Stage::Pending,
                "departing" => Stage::Departing,
                "departed" => Stage::Departed {
                    thread: text(value, "threadId")?,
                },
                "failed" => Stage::Failed {
                    error: text(value, "lastError").unwrap_or_default(),
                },
                _ => return None,
            },
        })
    }

    /// The conversation has left, so this copy takes no more messages.
    pub fn read_only(&self) -> bool {
        matches!(self.stage, Stage::Departing | Stage::Departed { .. })
    }
}

impl Guest {
    pub fn read(share: &Value) -> Option<Self> {
        Some(Self {
            id: text(share, "id")?,
            expires_ms: time(share, "expiresAt"),
            name: text(share, "guestName"),
            waiting: list(share, "messages")
                .filter(|message| message["status"] == "pending")
                .filter_map(|message| {
                    Some(GuestMessage {
                        id: text(message, "id")?,
                        text: text(message, "text").unwrap_or_default(),
                        files: list(message, "attachments")
                            .filter_map(super::transcript::File::read)
                            .collect(),
                    })
                })
                .collect(),
        })
    }
}

/// The guest link of one thread, read from that thread's own feed.
#[derive(Default)]
pub struct GuestFeed(Detail);

impl GuestFeed {
    /// What the frame says about the link, if anything.
    pub fn read(&mut self, frame: &Value) -> Option<Option<Guest>> {
        self.0.read(frame).then(|| self.0.guest())
    }
}

impl Evidence {
    fn read(row: &Value) -> Option<Self> {
        let activity = &row["activity"];
        if matches!(
            row["status"].as_str(),
            Some("completed" | "failed" | "cancelled" | "interrupted")
        ) {
            return None;
        }
        let quiet = activity["state"] == "quiet";
        Some(Self {
            quiet,
            state: match activity["state"].as_str()? {
                "active" => "Active",
                "quiet" => "Quiet",
                _ => match activity["reason"].as_str() {
                    Some("command") => "Waiting on a command",
                    Some("background_task") => "Waiting on a background task",
                    Some("child_task") => "Waiting on a subtask",
                    Some("question") => "Waiting on a question",
                    Some("approval") => "Waiting on an approval",
                    _ => "Waiting",
                },
            },
            label: activity["label"]
                .as_str()
                .map(|label| label.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|label| !label.is_empty()),
            at_ms: time(row, "lastProgressAt").or_else(|| time(activity, "since"))?,
        })
    }
}

/// The parts of the open thread's feed that the shell does not carry.
#[derive(Default)]
struct Detail {
    guest: Value,
    provider_threads: HashMap<String, Value>,
    sessions: Vec<Value>,
    roots: Vec<Value>,
    subagents: Vec<Value>,
    items: Vec<Value>,
}

fn upsert(rows: &mut Vec<Value>, row: Value) {
    match rows.iter_mut().find(|old| old["id"] == row["id"]) {
        Some(old) => *old = row,
        None => rows.push(row),
    }
}

fn pick(value: &Value, keys: &[&str]) -> Value {
    let mut picked = json!({});
    for key in keys {
        if let Some(field) = value.get(key) {
            picked[key] = field.clone();
        }
    }
    picked
}

impl Detail {
    fn insert(&mut self, kind: &str, v: &Value) -> bool {
        match kind {
            "provider-thread.updated" | "provider-thread.created" => {
                let Some(id) = text(v, "id") else {
                    return false;
                };
                let kept = pick(
                    v,
                    &["providerInstanceId", "providerSessionId", "nativeMetadata"],
                );
                self.provider_threads.insert(id, kept.clone()) != Some(kept)
            }
            "provider-session.attached" | "provider-session.updated" => {
                let kept = pick(
                    v,
                    &["id", "providerInstanceId", "status", "extensionStatuses"],
                );
                if self.sessions.contains(&kept) {
                    return false;
                }
                upsert(&mut self.sessions, kept);
                true
            }
            "provider-session.detached" => {
                let before = self.sessions.len();
                self.sessions
                    .retain(|session| session["id"] != v["providerSessionId"]);
                before != self.sessions.len()
            }
            "node.updated" => {
                if v["kind"] != "root_turn" || !v["runId"].is_null() {
                    return false;
                }
                upsert(
                    &mut self.roots,
                    pick(v, &["id", "status", "startedAt", "completedAt"]),
                );
                true
            }
            "subagent.updated" => {
                upsert(
                    &mut self.subagents,
                    pick(
                        v,
                        &[
                            "id",
                            "childThreadId",
                            "status",
                            "activity",
                            "lastProgressAt",
                        ],
                    ),
                );
                true
            }
            "turn-item.updated" => {
                let running = v["type"] == "command_execution" && v["status"] == "running";
                if !running && v["type"] != "subagent" {
                    let before = self.items.len();
                    self.items.retain(|item| item["id"] != v["id"]);
                    return before != self.items.len();
                }
                upsert(
                    &mut self.items,
                    pick(
                        v,
                        &[
                            "id",
                            "type",
                            "status",
                            "nativeItemRef",
                            "threadId",
                            "input",
                            "subagentId",
                            "remoteChild",
                        ],
                    ),
                );
                true
            }
            _ if v.get("modelSelection").is_some() && v.get("lineage").is_some() => {
                if self.guest == v["guestShare"] {
                    return false;
                }
                self.guest = v["guestShare"].clone();
                true
            }
            _ => false,
        }
    }

    fn read(&mut self, frame: &Value) -> bool {
        match frame["kind"].as_str() {
            Some("snapshot") => {
                *self = Self::default();
                let p = &frame["projection"];
                self.guest = p["thread"]["guestShare"].clone();
                for (field, event) in [
                    ("providerThreads", "provider-thread.updated"),
                    ("providerSessions", "provider-session.updated"),
                    ("nodes", "node.updated"),
                    ("subagents", "subagent.updated"),
                    ("turnItems", "turn-item.updated"),
                ] {
                    for v in list(p, field) {
                        self.insert(event, v);
                    }
                }
                true
            }
            Some("event") => {
                let event = &frame["event"];
                event["type"]
                    .as_str()
                    .is_some_and(|kind| self.insert(kind, &event["payload"]))
            }
            _ => false,
        }
    }

    fn task(&self, thread: &str, task: &Value) -> Option<Task> {
        let id = text(task, "taskId")?;
        let kind = match task["kind"].as_str() {
            Some("subagent") => TaskKind::Subagent,
            Some("command") => TaskKind::Command,
            Some("monitor") => TaskKind::Monitor,
            _ => TaskKind::Background,
        };
        let key = text(task, "nativeItemId").unwrap_or_else(|| id.clone());
        let item = self.items.iter().rev().find(|item| {
            if task["itemId"].is_null() {
                text(&item["nativeItemRef"], "nativeId")
                    .or_else(|| text(item, "id"))
                    .is_some_and(|native| native == key)
            } else {
                item["id"] == task["itemId"]
            }
        });
        let child_thread = text(task, "childThreadId").filter(|_| kind == TaskKind::Subagent);
        let of_kind = |kind: &str| item.filter(|item| item["type"] == kind);
        let agent = of_kind("subagent").and_then(|item| text(item, "subagentId"));
        let row = agent
            .and_then(|id| {
                self.subagents
                    .iter()
                    .rev()
                    .find(|row| row["id"] == id.as_str())
            })
            .or_else(|| {
                let child = child_thread.as_deref()?;
                self.subagents
                    .iter()
                    .rev()
                    .find(|row| row["childThreadId"] == child)
            });
        let execution = of_kind("command_execution");
        Some(Task {
            label: task["description"]
                .as_str()
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(|label| match kind {
                    TaskKind::Subagent => subagent_title(label),
                    TaskKind::Command | TaskKind::Monitor => activity::command::display(label),
                    TaskKind::Background => label.into(),
                }),
            command: text(task, "command")
                .or_else(|| execution.and_then(|item| text(item, "input"))),
            awaited: task["awaited"] == true,
            child: child_thread
                .map(|thread| ChildTarget {
                    environment: None,
                    thread,
                })
                .or_else(|| {
                    let remote =
                        &of_kind("subagent").filter(|_| kind == TaskKind::Subagent)?["remoteChild"];
                    Some(ChildTarget {
                        environment: Some(text(remote, "environmentId")?),
                        thread: text(remote, "threadId")?,
                    })
                }),
            output: item
                .filter(|item| item["status"] == "running")
                .and_then(|item| {
                    let id = text(task, "itemId")
                        .or_else(|| execution.and_then(|item| text(item, "id")))?;
                    let owner = text(task, "sourceThreadId")
                        .or_else(|| text(item, "threadId"))
                        .unwrap_or_else(|| thread.into());
                    Some((owner, id))
                }),
            evidence: row.and_then(Evidence::read),
            id,
            kind,
        })
    }

    fn extensions(&self, thread: &Value) -> Vec<String> {
        let instance = &thread["modelSelection"]["instanceId"];
        let active = thread["activeProviderThreadId"]
            .as_str()
            .and_then(|id| self.provider_threads.get(id));
        if active.is_some_and(|active| active["providerInstanceId"] != *instance) {
            return vec![];
        }
        self.sessions
            .iter()
            .rfind(|session| {
                session["providerInstanceId"] == *instance
                    && active.is_none_or(|active| active["providerSessionId"] == session["id"])
            })
            .filter(|session| session["status"] != "stopped")
            .into_iter()
            .flat_map(|session| list(session, "extensionStatuses"))
            .filter_map(|status| text(status, "text"))
            .collect()
    }

    fn guest(&self) -> Option<Guest> {
        Guest::read(&self.guest)
    }

    fn state(&self, shell: &Shell, id: &str) -> State {
        let mut state = State {
            guest: self.guest(),
            ..State::default()
        };
        let Some(thread) = shell.thread(id) else {
            return state;
        };
        state.known = true;
        state.started = thread["activeProviderThreadId"].is_string();
        state.row = shell.thread_row(id).unwrap_or_default();
        state.snoozed_until = text(thread, "snoozedUntil");
        state.parent = text(&thread["lineage"], "parentThreadId");
        state.active_run = text(thread, "activeRunId");
        state.handoff = Handoff::read(&thread["handoff"]);
        let latest = text(thread, "latestRunId");
        state.latest_run = latest.clone();
        let origin = &thread["linkOrigin"];
        state.adopt = text(origin, "label").filter(|_| {
            id.starts_with("thread:import:")
                && origin["access"] != "full-access"
                && origin["adopted"] != true
        });
        state.tasks = list(thread, "pendingBackgroundTasks")
            .filter_map(|task| self.task(id, task))
            .collect();
        state.tasks.sort_by_key(|task| task.kind);
        let code = text(thread, "lastErrorCode");
        if thread["status"] == "failed"
            && (thread["lastErrorClass"] == "usage_limit" || code.as_deref().is_some_and(chatgpt))
        {
            state.limit = latest.clone().map(|run| Limit {
                run,
                reset_at: text(thread, "usageLimitResetAt"),
                ended_ms: if thread.get("latestRunCompletedAt").is_some() {
                    time(thread, "latestRunCompletedAt")
                } else {
                    None
                }
                .or_else(|| time(thread, "updatedAt")),
                code,
            });
        }
        let recovery = &thread["limitRecovery"];
        state.recovery =
            text(recovery, "runId")
                .zip(text(recovery, "resetAt"))
                .map(|(run, reset_at)| Recovery {
                    run,
                    reset_at,
                    auto_resume: recovery["autoResume"] == true,
                    snooze: recovery["snooze"] == true,
                });
        state.side_chats = shell.side_chats(id);
        state.asking = shell.asking_below(id);
        state.extensions = self.extensions(thread);
        let project = shell.project(thread["projectId"].as_str().unwrap_or_default());
        let worktree = text(thread, "worktreePath");
        state.missing = thread["lastError"]
            .as_str()
            .and_then(missing_path)
            .filter(|path| {
                worktree
                    .as_deref()
                    .or(project.map(|project| project.root.as_str()))
                    == Some(*path)
            })
            .map(|path| Missing {
                path: path.into(),
                key: text(thread, "lastErrorSource")
                    .or(latest)
                    .unwrap_or_else(|| id.into()),
                project: worktree.is_none() && project.is_some_and(|project| !project.scratch),
                movable: thread["lineage"]["relationshipToParent"] != "subagent"
                    && state
                        .handoff
                        .as_ref()
                        .is_none_or(|handoff| matches!(handoff.stage, Stage::Failed { .. })),
            });
        if thread["lineage"]["relationshipToParent"] == "subagent"
            && thread["creationSource"] == "provider"
        {
            let root = self.roots.last();
            let selection = &thread["modelSelection"];
            let reported = thread["activeProviderThreadId"]
                .as_str()
                .and_then(|id| self.provider_threads.get(id))
                .filter(|provider| provider["providerInstanceId"] == selection["instanceId"])
                .map(|provider| provider["nativeMetadata"]["modelSelection"].clone());
            state.subagent = Some(Subagent {
                status: root.and_then(|root| text(root, "status")),
                started_ms: root.and_then(|root| time(root, "startedAt")),
                completed_ms: root.and_then(|root| time(root, "completedAt")),
                selection: selection.clone(),
                reported: reported.unwrap_or_default(),
            });
        }
        state
    }
}

pub const CHATGPT_LIMIT: &str = "subscription_sharing_usage_limit_exceeded";
pub const CHATGPT_WORKSPACE_LIMIT: &str =
    "subscription_sharing_workplace_individual_usage_limit_exceeded";

pub fn chatgpt(code: &str) -> bool {
    matches!(code, CHATGPT_LIMIT | CHATGPT_WORKSPACE_LIMIT)
}

struct ChildFeed {
    request: String,
    queue: queue::Projection,
    approvals: Vec<Approval>,
}

#[derive(Default)]
pub(super) struct Watch {
    thread: Option<String>,
    dirty: bool,
    detail: Detail,
    children: HashMap<String, ChildFeed>,
    state: Arc<State>,
}

impl Watch {
    pub(super) fn shell_changed(&mut self) {
        self.dirty = true;
    }

    pub(super) fn read(&mut self, frame: &Value) {
        self.dirty |= self.detail.read(frame);
    }

    /// Settles the state after a round of events and subscribes to children that ask for approval.
    pub(super) fn drive(
        &mut self,
        rpc: &mut Session,
        shell: &Shell,
        access: Access,
        want: Option<&str>,
    ) -> (Vec<String>, Option<(String, Arc<State>)>) {
        let mut frames = Vec::new();
        if self.thread.as_deref() != want {
            frames.extend(
                self.children
                    .values()
                    .map(|feed| rpc.interrupt(&feed.request)),
            );
            *self = Self {
                thread: want.map(str::to_owned),
                dirty: true,
                ..Self::default()
            };
        }
        let Some(id) = self.thread.clone().filter(|_| self.dirty && access.read) else {
            return (frames, None);
        };
        self.dirty = false;
        let mut state = self.detail.state(shell, &id);
        self.children.retain(|child, feed| {
            let asks = state
                .asking
                .iter()
                .any(|asking| asking.approval && asking.id == *child);
            if !asks {
                frames.push(rpc.interrupt(&feed.request));
            }
            asks
        });
        for child in state.asking.iter().filter(|child| child.approval) {
            if let Some(feed) = self.children.get(&child.id) {
                if !feed.approvals.is_empty() {
                    state.approvals.push(ChildApprovals {
                        thread: child.id.clone(),
                        title: child.title.clone(),
                        requests: feed.approvals.clone(),
                    });
                }
                continue;
            }
            let payload = SubscribeThreadPayload {
                accept_bounded_snapshot: Some(true),
                accept_compact_ids: None,
                accept_compact_item_bodies: None,
                accept_compact_turn_items: None,
                accept_deduped_bodies: None,
                accept_deferred_turns: None,
                accept_deferred_work: None,
                accept_history_gap: None,
                accept_pruned_off_window_messages: None,
                accept_text_deltas: None,
                after_sequence: None,
                event_log_id: None,
                request_completion_marker: None,
                thread_id: child.id.clone(),
            };
            if let Ok((request, frame)) = rpc.request::<SubscribeThread>(&payload) {
                frames.push(frame);
                self.children.insert(
                    child.id.clone(),
                    ChildFeed {
                        request,
                        queue: Default::default(),
                        approvals: vec![],
                    },
                );
            }
        }
        if *self.state == state {
            return (frames, None);
        }
        self.state = Arc::new(state);
        (frames, Some((id, self.state.clone())))
    }

    pub(super) fn receive(&mut self, event: &Event) -> bool {
        let (Event::Item { request_id, .. }
        | Event::Done { request_id, .. }
        | Event::Failed { request_id, .. }) = event
        else {
            return false;
        };
        let Some(feed) = self
            .children
            .values_mut()
            .find(|feed| feed.request == *request_id)
        else {
            return false;
        };
        let approvals = match event {
            Event::Item { value, .. } => match feed.queue.apply(value) {
                Some(state) => state.requests.approvals.clone(),
                None => return true,
            },
            _ => vec![],
        };
        if feed.approvals != approvals {
            feed.approvals = approvals;
            self.dirty = true;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_asking_child_is_followed_only_while_it_waits() {
        let access = Access {
            read: true,
            ..Access::default()
        };
        let child = |request: Value| {
            json!({"id":"b","title":"Subagent: /root/fix_tests","status":"running","createdAt":"1",
                "pendingRuntimeRequest":request,
                "lineage":{"parentThreadId":"a","relationshipToParent":"subagent"}})
        };
        let mut shell = Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{"threads":[
            {"id":"a","title":"A","status":"idle"}, child(json!({"kind":"command"}))]}}));
        let (mut rpc, mut watch) = (Session::new(), Watch::default());
        let (frames, state) = watch.drive(&mut rpc, &shell, access, Some("a"));
        assert_eq!(frames.len(), 1);
        assert_eq!(state.unwrap().1.asking[0].title, "Fix Tests");
        assert!(
            watch
                .drive(&mut rpc, &shell, access, Some("a"))
                .0
                .is_empty()
        );

        let request_id = watch.children["b"].request.clone();
        let snapshot = json!({"kind":"snapshot","snapshotSequence":1,"projection":{
            "thread":{},"runtimeRequests":[{"id":"r","kind":"command","status":"pending",
            "responseCapability":{"type":"live"}}]}});
        assert!(watch.receive(&Event::Item {
            request_id,
            value: snapshot
        }));
        let (_, state) = watch.drive(&mut rpc, &shell, access, Some("a"));
        assert_eq!(state.unwrap().1.approvals[0].requests[0].id, "r");

        let mut shell = Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{"threads":[
            {"id":"a","title":"A","status":"idle"}, child(Value::Null)]}}));
        watch.shell_changed();
        let (frames, state) = watch.drive(&mut rpc, &shell, access, Some("a"));
        assert_eq!(frames.len(), 1);
        assert!(state.unwrap().1.approvals.is_empty());
    }

    #[test]
    fn a_missing_folder_counts_only_when_it_is_the_one_the_thread_uses() {
        let mut shell = Shell::default();
        let error = |path: &str| {
            format!("This thread's workspace folder no longer exists or is not a directory: {path}")
        };
        shell.apply(&json!({"kind":"snapshot","snapshot":{
            "projects":[{"id":"p","title":"P","workspaceRoot":"/p"}],
            "threads":[
                {"id":"a","title":"A","status":"failed","projectId":"p","latestRunId":"r","lastError":error("/p")},
                {"id":"b","title":"B","status":"failed","projectId":"p","latestRunId":"r","worktreePath":"/w","lastError":error("/p")}
            ]}}));
        let detail = Detail::default();
        let missing = detail.state(&shell, "a").missing.unwrap();
        assert!((missing.path.as_str(), missing.project, missing.movable) == ("/p", true, true));
        assert_eq!(detail.state(&shell, "b").missing, None);
    }
}
