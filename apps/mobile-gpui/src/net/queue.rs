use super::requests::{Answer, Requests};
use super::*;
use std::sync::Arc;

#[derive(Default, Debug, PartialEq)]
pub struct State {
    pub rows: Vec<Row>,
    pub active: Option<String>,
    pub held: bool,
    pub continuation: Option<String>,
    pub blocked: bool,
    pub compacting: bool,
    pub stopping: bool,
    pub steer: bool,
    pub promote: bool,
    /// The provider is known to be unable to fork a turn.
    pub no_fork: bool,
    /// The conversation can move to another provider.
    pub hands_off: bool,
    pub started_at: Option<String>,
    pub requests: Requests,
    /// Set when the provider runs the thread on its own, so it takes no messages.
    pub subagent: Option<Subagent>,
    /// Set while nothing runs or waits in the thread.
    pub resting: Option<context_usage::Resting>,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Subagent {
    pub parent: Option<String>,
    pub instance: String,
    pub model: String,
    pub turn: Option<RootTurn>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RootTurn {
    pub status: String,
    pub started_ms: Option<i64>,
    pub completed_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub text: String,
    pub attachments: Vec<Value>,
    pub context: Value,
    pub model: Value,
    pub message_id: String,
    pub follows_thread: bool,
    pub own_turn: bool,
    pub editable: bool,
    pub sender: Option<transcript::Sender>,
}

#[derive(Default)]
pub(super) struct Projection {
    sequence: Option<u64>,
    runs: HashMap<String, Value>,
    latest: Option<Value>,
    pending: Vec<Value>,
    asked: HashMap<String, Value>,
    elsewhere: std::collections::HashSet<String>,
    messages: HashMap<String, Value>,
    provider_threads: HashMap<String, String>,
    sources: HashMap<String, (String, String)>,
    handoffs: HashMap<String, bool>,
    thread: Value,
    has_run: bool,
    sessions: HashMap<String, Value>,
    unforkable: std::collections::HashSet<String>,
    active_provider: Option<String>,
    latest_session: Option<String>,
    turns: HashMap<String, bool>,
    compacting: HashMap<String, bool>,
    stopping: HashMap<String, bool>,
    subagent: Option<Subagent>,
    roots: Vec<(String, RootTurn)>,
    usage: context_usage::Ledger,
    state: Option<Arc<State>>,
}

pub(super) fn array<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v[key].as_array().into_iter().flatten()
}

/// The status field of a card that only the web and desktop apps can complete.
fn external_status(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "secret_request" => "secretStatus",
        "link_request" => "linkStatus",
        "feedback_request" => "feedbackStatus",
        "handoff_request" => "handoffStatus",
        _ => return None,
    })
}

impl Projection {
    /// An answer stands on its own request, so unrelated thread changes do not make it stale.
    fn state_for(&self, request: &Request) -> Option<&Arc<State>> {
        self.state.as_ref().filter(|state| {
            matches!(request.action, Action::Answer(..) | Action::Model(_))
                || Arc::ptr_eq(state, &request.state)
        })
    }
    pub(super) fn accepts(&self, request: &Request) -> bool {
        self.state_for(request).is_some()
    }
    fn insert(&mut self, kind: &str, v: &Value, live: bool) -> bool {
        let Some(id) = v["id"].as_str().or(v["providerSessionId"].as_str()) else {
            return false;
        };
        match kind {
            "run.created" | "run.updated" => {
                self.has_run = true;
                if matches!(
                    v["status"].as_str(),
                    Some("preparing" | "starting" | "running" | "waiting" | "queued")
                ) {
                    self.runs.insert(id.into(), v.clone());
                } else {
                    self.runs.remove(id);
                    if !(v["status"] == "cancelled" && v["startedAt"].is_null())
                        && self.latest.as_ref().is_none_or(|old| {
                            (old["completedAt"].as_str(), old["ordinal"].as_u64())
                                <= (v["completedAt"].as_str(), v["ordinal"].as_u64())
                        })
                    {
                        self.latest = Some(v.clone());
                    }
                    if let Some(m) = v["userMessageId"].as_str() {
                        self.messages.remove(m);
                    }
                }
            }
            "runtime-request.updated" => {
                if v["status"] != "pending" {
                    self.pending.retain(|request| request["id"] != id);
                    if let Some(request) = v["id"].as_str() {
                        self.asked.remove(request);
                    }
                } else if let Some(old) = self.pending.iter_mut().find(|r| r["id"] == id) {
                    *old = v.clone();
                } else {
                    self.pending.push(v.clone());
                }
            }
            "message.updated" => {
                if v["role"] != "user" {
                    return false;
                }
                self.messages.insert(id.into(), v.clone());
            }
            "provider-thread.updated" | "provider-thread.created" => {
                let source = |key: &str| v[key].as_str().unwrap_or_default().to_owned();
                let placeholder = v["status"] == "not_loaded"
                    && ["firstRunOrdinal", "nativeThreadRef", "providerSessionId"]
                        .iter()
                        .all(|key| v[key].is_null());
                if live && !placeholder && v["appThreadId"] == self.thread["id"] {
                    self.active_provider = Some(id.into());
                }
                self.sources.insert(
                    id.into(),
                    (source("appThreadId"), source("providerInstanceId")),
                );
                if let Some(session) = v["providerSessionId"].as_str() {
                    self.provider_threads.insert(id.into(), session.into());
                } else {
                    self.provider_threads.remove(id);
                }
            }
            "provider-session.attached" | "provider-session.updated" => {
                self.handoffs.insert(
                    id.into(),
                    v["capabilities"]["sessions"]["supportsProviderSwitchingViaHandoff"] == true,
                );
                if matches!(v["status"].as_str(), Some("stopped" | "error")) {
                    self.sessions.remove(id);
                } else {
                    self.latest_session = Some(id.into());
                    let can = &v["capabilities"];
                    let native = can["threads"]["canForkThread"] == true
                        && can["threads"]["canForkFromTurn"] == true
                        && can["identity"]["nativeThreadIds"] == "strong";
                    if native
                        || can["threads"].is_null()
                        || can["context"]["supportsFullThreadHandoff"] == true
                    {
                        self.unforkable.remove(id);
                    } else {
                        self.unforkable.insert(id.into());
                    }
                    self.sessions.insert(id.into(), can["turns"].clone());
                }
            }
            "node.updated" => {
                if self.subagent.is_none() || v["kind"] != "root_turn" || !v["runId"].is_null() {
                    return false;
                }
                let turn = RootTurn {
                    status: v["status"].as_str().unwrap_or_default().into(),
                    started_ms: crate::shell_model::at(v, "startedAt"),
                    completed_ms: crate::shell_model::at(v, "completedAt"),
                };
                match self.roots.iter_mut().find(|(known, _)| known == id) {
                    Some((_, old)) => *old = turn,
                    None => self.roots.push((id.into(), turn)),
                }
            }
            "thread.model-selection-updated" | "thread.provider-switched" => self.follow(v),
            "provider-session.detached" => {
                self.sessions.remove(id);
                self.handoffs.remove(id);
            }
            "provider-turn.updated" => {
                let Some(attempt) = v["runAttemptId"].as_str() else {
                    return false;
                };
                self.turns.insert(attempt.into(), v["status"] == "running");
            }
            "turn-item.updated" => {
                if matches!(
                    v["type"].as_str(),
                    Some("approval_request" | "user_input_request")
                ) {
                    let Some(request) = v["requestId"].as_str() else {
                        return false;
                    };
                    self.asked.insert(request.into(), v.clone());
                    return true;
                }
                if let Some(status) = v["type"].as_str().and_then(external_status) {
                    if v[status] == "pending" {
                        self.elsewhere.insert(id.into());
                    } else {
                        self.elsewhere.remove(id);
                    }
                    return true;
                }
                let Some(run) = v["runId"].as_str() else {
                    return false;
                };
                match v["type"].as_str() {
                    Some("compaction") => {
                        self.compacting.insert(run.into(), v["status"] == "running");
                    }
                    Some("run_interrupt_request") => {
                        self.stopping.insert(run.into(), v["status"] != "cancelled");
                    }
                    _ => return false,
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn apply(&mut self, frame: &Value) -> Option<Arc<State>> {
        match frame["kind"].as_str()? {
            "snapshot" => {
                let sequence = frame["snapshotSequence"].as_u64()?;
                *self = Self {
                    sequence: Some(sequence),
                    ..Default::default()
                };
                let p = &frame["projection"];
                let thread = &p["thread"];
                self.usage = context_usage::Ledger::open(p);
                self.subagent = compose::is_provider_subagent(thread).then(|| {
                    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
                    Subagent {
                        parent: thread["lineage"]["parentThreadId"]
                            .as_str()
                            .map(str::to_owned),
                        instance: text(&thread["modelSelection"]["instanceId"]),
                        model: text(&thread["modelSelection"]["model"]),
                        turn: None,
                    }
                });
                self.follow(thread);
                for (field, event) in [
                    ("nodes", "node.updated"),
                    ("runs", "run.updated"),
                    ("runtimeRequests", "runtime-request.updated"),
                    ("providerThreads", "provider-thread.updated"),
                    ("providerSessions", "provider-session.updated"),
                    ("providerTurns", "provider-turn.updated"),
                    ("turnItems", "turn-item.updated"),
                ] {
                    for v in array(p, field) {
                        self.insert(event, v, false);
                        self.usage.observe(event, v);
                    }
                }
                for row in array(p, "visibleTurnItems") {
                    let external = row["item"]["type"]
                        .as_str()
                        .is_some_and(|kind| external_status(kind).is_some());
                    if !external || row["visibility"] == "local" {
                        self.insert("turn-item.updated", &row["item"], false);
                    }
                    self.usage.observe("turn-item.updated", &row["item"]);
                }
                self.usage.activate(thread);
                let pending = &self.pending;
                self.asked
                    .retain(|id, _| pending.iter().any(|request| request["id"] == id.as_str()));
                let wanted: std::collections::HashSet<_> = self
                    .runs
                    .values()
                    .filter_map(|r| r["userMessageId"].as_str().map(String::from))
                    .collect();
                for m in array(p, "messages") {
                    if m["id"].as_str().is_some_and(|id| wanted.contains(id)) {
                        self.insert("message.updated", m, false);
                    }
                }
            }
            "event" => {
                let sequence = frame["sequence"].as_u64()?;
                if sequence <= self.sequence? {
                    return None;
                }
                self.sequence = Some(sequence);
                let e = &frame["event"];
                let kind = e["type"].as_str()?;
                let used = self.usage.observe(kind, &e["payload"]);
                if !self.insert(kind, &e["payload"], true) && !used {
                    return None;
                }
            }
            _ => return None,
        }
        let next = self.derive();
        if self.state.as_deref() == Some(&next) {
            return None;
        }
        self.state = Some(Arc::new(next));
        self.state.clone()
    }

    fn follow(&mut self, thread: &Value) {
        self.active_provider = thread["activeProviderThreadId"].as_str().map(String::from);
        self.thread = json!({
            "id":thread["id"],
            "imported":thread["historyOrigin"] == "v1_import",
            "instance":thread["modelSelection"]["instanceId"]
        });
    }

    fn hands_off(&self) -> bool {
        let run = self
            .runs
            .values()
            .filter(|run| run["status"] != "queued")
            .max_by_key(|run| run["ordinal"].as_u64());
        let own = self.thread["id"].as_str().unwrap_or_default();
        let attached = run
            .and_then(|run| run["providerThreadId"].as_str())
            .or(self.active_provider.as_deref())
            .filter(|id| self.sources.contains_key(*id))
            .or_else(|| {
                let mut threads = self.provider_threads.keys();
                threads
                    .find(|id| self.sources.get(*id).is_some_and(|(app, _)| app == own))
                    .map(String::as_str)
            });
        let session = match attached.and_then(|id| self.provider_threads.get(id)) {
            Some(session) => Some(session),
            None => self
                .latest_session
                .as_ref()
                .filter(|id| self.sessions.contains_key(*id)),
        };
        if let Some(can) = session.and_then(|id| self.handoffs.get(id)) {
            return *can;
        }
        run.is_none()
            && (self.thread["imported"] == true
                || !self.has_run
                || self
                    .active_provider
                    .as_ref()
                    .and_then(|id| self.sources.get(id))
                    .is_some_and(|(app, instance)| {
                        app == own && self.thread["instance"] == instance.as_str()
                    }))
    }

    fn derive(&self) -> State {
        let mut state = State {
            hands_off: self.hands_off(),
            requests: Requests::read(self.pending.iter(), &self.asked, !self.elsewhere.is_empty()),
            subagent: self.subagent.clone().map(|subagent| Subagent {
                turn: self.roots.last().map(|(_, turn)| turn.clone()),
                ..subagent
            }),
            ..State::default()
        };
        let mut queued: Vec<_> = self
            .runs
            .values()
            .filter(|v| v["status"] == "queued")
            .collect();
        queued.sort_by_key(|r| {
            (
                r["queuePosition"].as_u64().or(r["ordinal"].as_u64()),
                r["ordinal"].as_u64(),
            )
        });
        let message = |r: &Value| {
            r["userMessageId"]
                .as_str()
                .and_then(|m| self.messages.get(m))
        };
        state.no_fork = self
            .active_provider
            .as_ref()
            .and_then(|p| self.provider_threads.get(p))
            .or(self.latest_session.as_ref())
            .is_some_and(|session| self.unforkable.contains(session));
        for r in queued {
            state.held |= r["queueHeld"] == true;
            let Some(m) = message(r) else { continue };
            if m.get("delegatedCompletion").is_some() || m.get("notification").is_some() {
                continue;
            }
            let guest = m.pointer("/context/guest/text").and_then(Value::as_str);
            state.rows.push(Row {
                id: r["id"].as_str().unwrap().into(),
                text: guest
                    .or_else(|| m["text"].as_str())
                    .unwrap_or_default()
                    .into(),
                attachments: array(m, "attachments").cloned().collect(),
                context: m["context"].clone(),
                model: r["modelSelection"].clone(),
                message_id: m["id"].as_str().unwrap().into(),
                follows_thread: m["followsThreadSelection"] == true,
                own_turn: r["freshContext"] == true || !r["outputSchema"].is_null(),
                editable: guest.is_none() && m["createdBy"] != "agent",
                sender: transcript::Sender::read(m),
            });
        }
        if let Some(r) = self
            .runs
            .values()
            .filter(|r| r["status"] != "queued")
            .max_by_key(|r| r["ordinal"].as_u64())
        {
            let id = r["id"].as_str().unwrap();
            state.active = Some(id.into());
            state.started_at = r["startedAt"].as_str().map(String::from);
            state.stopping = self.stopping.get(id) == Some(&true);
            let explicit = message(r).is_some_and(|m| {
                array(m, "attachments").next().is_none()
                    && m["text"]
                        .as_str()
                        .and_then(|s| s.split_whitespace().next())
                        .is_some_and(|s| s.eq_ignore_ascii_case("/compact"))
            });
            state.compacting = explicit || self.compacting.get(id) == Some(&true);
            let cap = r["providerThreadId"]
                .as_str()
                .or(self.active_provider.as_deref())
                .and_then(|p| self.provider_threads.get(p))
                .or(self.latest_session.as_ref())
                .and_then(|s| self.sessions.get(s));
            let preparing = matches!(r["status"].as_str(), Some("preparing" | "starting"));
            let running = r["status"] == "running"
                && r["activeAttemptId"]
                    .as_str()
                    .and_then(|a| self.turns.get(a))
                    == Some(&true);
            let supported = cap.is_some_and(|c| {
                c["supportsActiveSteering"] == true
                    || (c["supportsInterrupt"] == true
                        && c["supportsSteeringByInterruptRestart"] == true)
            });
            state.steer = !state.stopping
                && !explicit
                && (!state.compacting
                    || cap.is_some_and(|c| c["activeSteeringDuringCompaction"] == true))
                && ((preparing && (cap.is_none() || supported)) || (running && supported));
            state.promote = explicit || state.steer;
        } else if let Some(run) = self
            .latest
            .as_ref()
            .filter(|r| r["status"] == "interrupted")
        {
            let session = run["providerThreadId"]
                .as_str()
                .and_then(|p| self.provider_threads.get(p))
                .or(self.latest_session.as_ref());
            if session
                .and_then(|s| self.sessions.get(s))
                .is_none_or(|cap| cap["supportsNativeResume"] != false)
            {
                state.continuation = run["id"].as_str().map(String::from);
                state.blocked = !self.pending.is_empty();
            }
        }
        if self.runs.is_empty() && self.pending.is_empty() {
            state.resting = self.usage.resting();
        }
        state
    }
}

#[derive(Clone)]
pub enum Action {
    Stop,
    Resume,
    Start(String),
    Promote(String),
    Remove(String),
    Edit(Edit),
    Answer(String, Answer),
    Model(compose::Model),
}
#[derive(Clone, Default)]
pub struct Edit {
    pub id: String,
    pub text: String,
    pub model: Option<compose::Model>,
    pub removed: Vec<String>,
    pub files: uploads::Files,
    pub uploaded: Vec<Value>,
}

impl Row {
    fn records(&self, text: &str) -> Vec<Value> {
        let all = self.context["records"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut records = crate::composer_context::retained(text, all);
        let screenshots: std::collections::HashSet<String> = records
            .iter()
            .filter_map(|r| r["screenshotContextId"].as_str().map(String::from))
            .collect();
        if !screenshots.is_empty() {
            for r in all {
                if r["contextId"]
                    .as_str()
                    .is_some_and(|id| screenshots.contains(id))
                    && !records.contains(r)
                {
                    records.push(r.clone());
                }
            }
        }
        records
    }

    pub fn edited(&self, edit: &Edit) -> Option<Value> {
        let text = edit.text.trim();
        if !self.editable
            || self.id != edit.id
            || text.encode_utf16().count() > 120_000
            || matches!(text.split_whitespace().next(), Some("/side" | "/btw"))
        {
            return None;
        }
        let mut records = self.records(text);
        let started = self.records(&self.text);
        let mut attachments: Vec<_> = self
            .attachments
            .iter()
            .filter(|file| {
                let Some(id) = file["id"].as_str() else {
                    return false;
                };
                if edit.removed.iter().any(|removed| removed == id) {
                    return false;
                }
                file["type"] != "file"
                    || !started.iter().any(|record| record["attachmentId"] == id)
                    || records.iter().any(|record| record["attachmentId"] == id)
            })
            .collect();
        let total = attachments.len() + edit.files.len().max(edit.uploaded.len());
        attachments.extend(&edit.uploaded);
        if total > 100 || (total == 0 && (text.is_empty() || text == uploads::ONLY_FILES)) {
            return None;
        }
        let text = if text.is_empty() {
            uploads::ONLY_FILES
        } else {
            text
        };
        let mut payload =
            json!({"type":"queued-run.edit","runId":self.id,"text":text,"attachments":attachments});
        if !self.context.is_null() {
            records.retain(|record| {
                record["attachmentId"].is_null()
                    || attachments
                        .iter()
                        .any(|file| file["id"] == record["attachmentId"])
            });
            let bound: std::collections::HashSet<_> = records
                .iter()
                .filter_map(|r| r["contextId"].as_str().map(String::from))
                .collect();
            for record in &mut records {
                if record["screenshotContextId"]
                    .as_str()
                    .is_some_and(|id| !bound.contains(id))
                    && let Some(obj) = record.as_object_mut()
                {
                    obj.remove("screenshotContextId");
                }
            }
            payload["context"] = json!({"version":1,"records":records});
        }
        if let Some(model) = &edit.model {
            payload["modelSelection"] = model.selection();
        } else if !self.follows_thread && !self.model.is_null() {
            payload["modelSelection"] = self.model.clone();
        }
        Some(payload)
    }
}

impl State {
    pub fn command(&self, thread: &str, action: Action) -> Option<Value> {
        let row = |id: &String| self.rows.iter().find(|r| r.id == *id);
        let mut body = match action {
            Action::Stop if !self.stopping => {
                json!({"type":"run.interrupt","runId":self.active.as_deref()?,"holdQueue":true})
            }
            Action::Resume
                if self.continuation.is_some() && !self.blocked && self.active.is_none() =>
            {
                json!({
                    "type":"message.dispatch","createdBy":"user","creationSource":"mobile","messageId":compose::new_id().ok()?,
                    "manualContinuationOfRunId":self.continuation,"text":"Continue where you left off.",
                    "attachments":[],"dispatchMode":{"type":"start_immediately"}
                })
            }
            Action::Resume if self.held && self.active.is_none() && self.continuation.is_none() => {
                json!({"type":"queue.resume"})
            }
            Action::Start(id) if self.active.is_none() && row(&id).is_some() => {
                json!({"type":"queued-run.start","runId":id})
            }
            Action::Promote(id) if self.promote && !row(&id)?.own_turn => {
                json!({"type":"queued-message.promote-to-steer","queuedRunId":id,"targetRunId":self.active.as_deref()?})
            }
            Action::Remove(id) if row(&id).is_some() => {
                json!({"type":"queued-run.cancel","runId":id})
            }
            Action::Edit(edit) => row(&edit.id)?.edited(&edit)?,
            Action::Answer(id, answer) => self.requests.command(&id, answer)?,
            Action::Model(model) => json!({
                "type":"thread.model-selection.set",
                "modelSelection":model.selection()
            }),
            _ => return None,
        };
        body["threadId"] = json!(thread);
        body["commandId"] = json!(compose::new_id().ok()?);
        Some(body)
    }
}
pub struct Request {
    pub epoch: u64,
    pub thread: String,
    pub state: Arc<State>,
    pub action: Action,
    pub reply: Sender<bool>,
}

impl OpenThread {
    pub(super) fn control(
        &self,
        rpc: &mut Session,
        shell: &Shell,
        access: Access,
        request: &Request,
    ) -> Option<(String, String)> {
        if self.id != request.thread
            || !access.read
            || !access.operate
            || access.epoch != request.epoch
        {
            return None;
        }
        shell.message_running(&self.id)?;
        let state = self.queue.state_for(request)?;
        let payload = state.command(&self.id, request.action.clone())?;
        rpc.request::<rpc::OrchestrationDispatchCommand>(&payload)
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Value {
        json!({"kind":"snapshot","snapshotSequence":2,"projection":{
            "runs":[
                {"id":"a","userMessageId":"u","ordinal":1,"activeAttemptId":"attempt","status":"running"},
                {"id":"b","userMessageId":"v","ordinal":2,"queuePosition":2,"status":"queued"},
                {"id":"c","userMessageId":"w","ordinal":3,"queuePosition":1,"status":"queued"},
                {"id":"d","userMessageId":"x","ordinal":4,"status":"queued","queueHeld":true}
            ],
            "providerSessions":[{"id":"s","capabilities":{"turns":{"supportsActiveSteering":true}}}],
            "providerTurns":[{"id":"t","status":"running","runAttemptId":"attempt"}],
            "messages":[{"id":"u","role":"user","text":"current"},{"id":"v","role":"user","text":"second","attachments":[{"id":"file"}]},{"id":"w","role":"user","text":"first"},{"id":"x","role":"user","notification":{}}]
        }})
    }

    #[test]
    fn server_queue_preserves_order_filters_automations_and_tracks_compaction() {
        let mut projection = Projection::default();
        let state = projection.apply(&snapshot()).unwrap();
        assert!(state.held && state.promote);
        assert_eq!(state.rows.len(), 2);
        assert_eq!(state.rows[0].text, "first");
        assert!(state.command("t", Action::Start("b".into())).is_none());
        assert_eq!(
            state.command("t", Action::Promote("b".into())).unwrap()["targetRunId"],
            "a"
        );
        assert_eq!(state.command("t", Action::Stop).unwrap()["holdQueue"], true);
        let edited = state
            .command(
                "t",
                Action::Edit(Edit {
                    id: "b".into(),
                    text: "new".into(),
                    ..Default::default()
                }),
            )
            .unwrap();
        assert_eq!(edited["attachments"][0]["id"], "file");
        let event = |sequence, kind: &str, payload: Value| json!({"kind":"event","sequence":sequence,"event":{"type":kind,"payload":payload}});
        let compact = projection
            .apply(&event(
                3,
                "turn-item.updated",
                json!({"type":"compaction","id":"z","runId":"a","status":"running"}),
            ))
            .unwrap();
        assert!(compact.compacting && !compact.steer);
        assert!(
            projection
                .apply(&event(
                    2,
                    "run.updated",
                    json!({"id":"b","status":"cancelled"})
                ))
                .is_none()
        );
        let held = projection
            .apply(&event(
                4,
                "run.updated",
                json!({"id":"a","status":"completed"}),
            ))
            .unwrap();
        assert_eq!(
            held.command("t", Action::Start("b".into())).unwrap()["type"],
            "queued-run.start"
        );
        assert_eq!(
            held.command("t", Action::Resume).unwrap()["type"],
            "queue.resume"
        );
    }

    #[test]
    fn interrupted_turn_resumes_before_held_queue_and_waits_for_input() {
        let mut projection = Projection::default();
        let mut frame = snapshot();
        frame["projection"]["runs"][0]["status"] = json!("interrupted");
        frame["projection"]["runtimeRequests"] = json!([{"id":"q","status":"pending"}]);
        let pending = projection.apply(&frame).unwrap();
        assert!(pending.command("t", Action::Resume).is_none());
        let ready=projection.apply(&json!({"kind":"event","sequence":3,"event":{"type":"runtime-request.updated","payload":{"id":"q","status":"resolved"}}})).unwrap();
        let cmd = ready.command("t", Action::Resume).unwrap();
        assert_eq!(cmd["manualContinuationOfRunId"], "a");
        assert_eq!(cmd["dispatchMode"]["type"], "start_immediately");
    }

    #[test]
    fn queue_transport_rejects_stale_rows_epochs_and_read_only_connections() {
        let mut thread = OpenThread {
            id: "t".into(),
            request_id: "sub".into(),
            state: ThreadState::default(),
            queue: Projection::default(),
            detail: Default::default(),
        };
        let mut rpc = Session::default();
        let mut shell = Shell::default();
        shell.apply(
            &json!({"kind":"snapshot","snapshot":{"threads":[{"id":"t","activeRunId":"a"}]}}),
        );
        let request = Request {
            epoch: 2,
            thread: "t".into(),
            state: thread.queue.apply(&snapshot()).unwrap(),
            action: Action::Remove("c".into()),
            reply: async_channel::bounded(1).0,
        };
        let access = Access {
            read: true,
            operate: true,
            epoch: 2,
            ..Default::default()
        };
        assert!(
            thread
                .control(
                    &mut rpc,
                    &shell,
                    Access {
                        operate: false,
                        ..access
                    },
                    &request
                )
                .is_none()
        );
        assert!(
            thread
                .control(&mut rpc, &shell, Access { epoch: 3, ..access }, &request)
                .is_none()
        );
        let (_, frame) = thread.control(&mut rpc, &shell, access, &request).unwrap();
        let value: Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(value["payload"]["type"], "queued-run.cancel");
        assert_eq!(value["payload"]["threadId"], "t");
        assert_eq!(value["payload"]["runId"], "c");
        thread.queue.apply(&json!({"kind":"event","sequence":3,"event":{"type":"message.updated","payload":{"id":"w","role":"user","text":"revised"}}}));
        assert!(thread.control(&mut rpc, &shell, access, &request).is_none());
    }

    #[test]
    fn answers_reach_a_pending_request_until_it_is_settled_elsewhere() {
        let mut thread = OpenThread {
            id: "t".into(),
            request_id: "sub".into(),
            state: ThreadState::default(),
            queue: Projection::default(),
            detail: Default::default(),
        };
        let mut rpc = Session::default();
        let mut shell = Shell::default();
        shell.apply(
            &json!({"kind":"snapshot","snapshot":{"threads":[{"id":"t","activeRunId":"a"}]}}),
        );
        let access = Access {
            read: true,
            operate: true,
            epoch: 2,
            ..Default::default()
        };
        let mut frame = snapshot();
        let live = json!({"type":"live","supportsFeedback":true});
        frame["projection"]["runtimeRequests"] = json!([
            {"id":"run","kind":"command","status":"pending","responseCapability":live},
            {"id":"gone","kind":"command","status":"pending","responseCapability":{"type":"not_resumable"}},
            {"id":"ask","kind":"user_input","status":"pending","responseCapability":{"type":"message"}},
            {"id":"old","kind":"command","status":"resolved","responseCapability":live}
        ]);
        frame["projection"]["turnItems"] = json!([
            {"id":"1","type":"approval_request","requestId":"run","prompt":"rm build","options":[{"decision":"acceptAlways","label":"Always"}]},
            {"id":"2","type":"user_input_request","requestId":"ask","questions":[{"id":"q","question":"Which?","options":[]}]}
        ]);
        frame["projection"]["visibleTurnItems"] = json!([
            {"visibility":"inherited","item":{"id":"3","type":"secret_request","secretStatus":"pending"}}
        ]);
        let state = thread.queue.apply(&frame).unwrap();
        assert_eq!(
            state
                .requests
                .approvals
                .iter()
                .map(|a| (a.id.as_str(), a.live))
                .collect::<Vec<_>>(),
            [("run", true), ("gone", false)]
        );
        assert_eq!(
            state.requests.approvals[0].detail.as_deref(),
            Some("rm build")
        );
        assert!(!state.requests.elsewhere);
        let event = |sequence, kind: &str, payload: Value| json!({"kind":"event","sequence":sequence,"event":{"type":kind,"payload":payload}});
        assert!(
            thread
                .queue
                .apply(&event(
                    3,
                    "turn-item.updated",
                    json!({"id":"4","type":"link_request","linkStatus":"pending"})
                ))
                .unwrap()
                .requests
                .elsewhere
        );
        let mut send = |thread: &OpenThread, access, id: &str, answer| {
            let request = Request {
                epoch: 2,
                thread: "t".into(),
                state: state.clone(),
                action: Action::Answer(id.into(), answer),
                reply: async_channel::bounded(1).0,
            };
            let (_, frame) = thread.control(&mut rpc, &shell, access, &request)?;
            let mut payload = serde_json::from_str::<Value>(&frame).unwrap()["payload"].take();
            assert!(
                payload
                    .as_object_mut()
                    .unwrap()
                    .remove("commandId")
                    .is_some()
            );
            Some(payload)
        };
        let decide = |decision: &str, feedback: Option<&str>| Answer::Decide {
            decision: decision.into(),
            feedback: feedback.map(String::from),
        };
        assert_eq!(
            send(&thread, access, "run", decide("acceptForSession", None)),
            Some(
                json!({"type":"runtime-request.respond","threadId":"t","requestId":"run","decision":"acceptForSession"})
            )
        );
        assert_eq!(
            send(&thread, access, "run", decide("decline", Some("Use make"))),
            Some(
                json!({"type":"runtime-request.respond","threadId":"t","requestId":"run","decision":"decline","feedback":"Use make"})
            )
        );
        assert_eq!(
            send(
                &thread,
                access,
                "ask",
                Answer::Submit(requests::Submission {
                    answers: json!({"q":["a"]}),
                    ..Default::default()
                })
            ),
            Some(
                json!({"type":"runtime-request.respond","threadId":"t","requestId":"ask","answers":{"q":["a"]}})
            )
        );
        assert_eq!(
            send(&thread, access, "ask", Answer::Dismiss),
            Some(json!({"type":"thread.user-input.dismiss","threadId":"t","requestId":"ask"}))
        );
        assert!(send(&thread, access, "gone", decide("accept", None)).is_none());
        let read_only = Access {
            operate: false,
            ..access
        };
        assert!(send(&thread, read_only, "run", decide("accept", None)).is_none());
        thread.queue.apply(&event(
            4,
            "runtime-request.updated",
            json!({"id":"run","kind":"command","status":"resolved"}),
        ));
        assert!(send(&thread, access, "run", decide("accept", None)).is_none());
    }

    #[test]
    fn editing_retains_context_and_model_options_until_explicitly_replaced() {
        let mut frame = snapshot();
        let model =
            json!({"instanceId":"old","model":"first","options":{"reasoningEffort":"high"}});
        frame["projection"]["runs"][1]["modelSelection"] = model.clone();
        let m = &mut frame["projection"]["messages"][1];
        m["text"] = json!("[data](t3-context://v1/file/ref) [log](t3-context://v1/terminal/log)");
        m["context"] = json!({"version":1,"records":[
            {"contextId":"ref","kind":"file","attachmentId":"file"},
            {"contextId":"log","kind":"terminal","text":"kept"}
        ]});
        m["attachments"] = json!([{"id":"file","type":"file","name":"x.txt"},{"id":"img","type":"image","name":"sample.png"},{"id":"other","type":"file","name":"other.txt"}]);
        let state = Projection::default().apply(&frame).unwrap();
        let row = &state.rows[1];
        let mut edit = Edit {
            id: row.id.clone(),
            text: row.text.clone(),
            ..Default::default()
        };
        let preserved = row.edited(&edit).unwrap();
        assert_eq!(preserved["modelSelection"], model);
        assert_eq!(
            preserved["attachments"],
            frame["projection"]["messages"][1]["attachments"]
        );
        assert_eq!(
            preserved["context"],
            frame["projection"]["messages"][1]["context"]
        );
        edit.text = "updated [log](t3-context://v1/terminal/log)".into();
        edit.removed.push("img".into());
        edit.model = Some(compose::Model {
            instance_id: "new".into(),
            slug: "second".into(),
            options: vec![],
            label: "Second".into(),
        });
        edit.uploaded = vec![json!({"type":"file","id":"new"})];
        let changed = row.edited(&edit).unwrap();
        assert_eq!(
            changed["modelSelection"],
            json!({"instanceId":"new","model":"second"})
        );
        assert_eq!(
            changed["attachments"],
            json!([row.attachments[2], edit.uploaded[0]])
        );
        assert_eq!(
            changed["context"]["records"],
            json!([row.context["records"][1]])
        );
        edit.text.clear();
        assert_eq!(row.edited(&edit).unwrap()["text"], uploads::ONLY_FILES);
        edit.uploaded.clear();
        edit.removed.push("other".into());
        assert!(row.edited(&edit).is_none());
        edit.uploaded = vec![Value::Null; 101];
        assert!(row.edited(&edit).is_none());
    }

    #[test]
    fn following_thread_model_is_not_pinned_by_an_unrelated_edit() {
        let mut frame = snapshot();
        frame["projection"]["runs"][1]["modelSelection"] =
            json!({"instanceId":"old","model":"first"});
        frame["projection"]["messages"][1]["followsThreadSelection"] = json!(true);
        let state = Projection::default().apply(&frame).unwrap();
        let row = &state.rows[1];
        let edit = Edit {
            id: row.id.clone(),
            text: "revised".into(),
            ..Default::default()
        };
        assert!(row.edited(&edit).unwrap().get("modelSelection").is_none());
    }
    #[test]
    fn a_provider_subagent_reports_its_newest_turn_outside_a_run() {
        let node = |id: &str, kind: &str, run: Value, status: &str| json!({"id":id,"kind":kind,"runId":run,"status":status,"startedAt":"2026-06-20T00:00:00.000Z"});
        let mut frame = json!({"kind":"snapshot","snapshotSequence":1,"projection":{
        "thread":{"creationSource":"provider","modelSelection":{"instanceId":"claude","model":"opus"},
            "lineage":{"relationshipToParent":"subagent","parentThreadId":"main"}},
        "nodes":[
            node("one", "root_turn", Value::Null, "completed"),
            node("two", "root_turn", Value::Null, "running"),
            node("three", "root_turn", json!("run"), "failed"),
            node("four", "tool", Value::Null, "failed")
        ]}});
        let mut projection = Projection::default();
        let agent = projection.apply(&frame).unwrap().subagent.clone().unwrap();
        assert_eq!(agent.parent.as_deref(), Some("main"));
        assert_eq!(agent.turn.unwrap().status, "running");

        let done = json!({"kind":"event","sequence":2,"event":{
            "type":"node.updated","payload":node("two", "root_turn", Value::Null, "completed")}});
        let agent = projection.apply(&done).unwrap().subagent.clone().unwrap();
        assert_eq!(agent.turn.unwrap().status, "completed");

        frame["projection"]["thread"]["creationSource"] = json!("user");
        let state = Projection::default().apply(&frame).unwrap();
        assert!(state.subagent.is_none());
    }
}
