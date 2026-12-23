//! What an open thread's header, agents and working pill ask of its environment.
use super::thread_detail::Stop;
use super::*;
use crate::pull_request_link::Reference;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    MergeBack { run: String, target: String },
    Stop(Stop),
    ForceStop { run: String },
    OpenEditor { cwd: String },
    Goal { command: &'static str, queue: bool },
    LinkRequest(Reference),
    UnlinkRequest(Target),
    WatchRequest { target: Target, watching: bool },
}

/// The linked pull request an action is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub repository: String,
    pub number: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub epoch: u64,
    pub thread: String,
    /// The server ends a thread's turn and its background work in one command.
    pub ends_threads: bool,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Accepted,
    /// The turn ended but the agent process is still going down.
    Releasing,
    /// The turn ended and other threads keep the agent process alive.
    Shared(usize),
}

pub struct Reply {
    pub request: Request,
    pub result: Result<Done, String>,
}

struct StopWorkflow;
impl rpc::Method for StopWorkflow {
    const TAG: &'static str = "orchestration.stopWorkflow";
    type Payload = Value;
    type Success = Value;
}

struct ForceStop;
impl rpc::Method for ForceStop {
    const TAG: &'static str = "orchestration.forceStopThread";
    type Payload = Value;
    type Success = Value;
}

struct OpenInEditor;
impl rpc::Method for OpenInEditor {
    const TAG: &'static str = "shell.openInEditor";
    type Payload = Value;
    type Success = Value;
}

impl Request {
    pub(super) fn failed(self) -> Reply {
        Reply {
            request: self,
            result: Err(String::new()),
        }
    }

    fn stop_thread(&self, thread: &str, shell: &Shell, command: String) -> Option<Value> {
        if self.ends_threads {
            return Some(json!({"type":"thread.stop","commandId":command,"threadId":thread}));
        }
        let run = shell.active_run(thread)?;
        Some(
            json!({"type":"run.interrupt","commandId":command,"threadId":thread,
            "runId":run,"holdQueue":true}),
        )
    }
}

type Frame = (String, String);

fn dispatch(rpc: &mut Session, payload: &Value) -> Option<Frame> {
    rpc.request::<rpc::OrchestrationDispatchCommand>(payload)
        .ok()
}

#[derive(Default)]
pub(super) struct Calls(HashMap<String, (Instant, Request)>);

impl Calls {
    /// The frames to send; the last one's answer decides the reply.
    pub(super) fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        request: Request,
    ) -> Result<Vec<String>, Box<Reply>> {
        let busy = self.0.values().any(|(_, known)| *known == request);
        if busy
            || access.epoch != request.epoch
            || !access.read
            || !access.operate
            || !shell.has_live_thread(&request.thread)
        {
            return Err(Box::new(request.failed()));
        }
        let Some(frames) = Self::frames(rpc, shell, &request) else {
            return Err(Box::new(request.failed()));
        };
        let Some((id, _)) = frames.last() else {
            return Err(Box::new(Reply {
                request,
                result: Ok(Done::Accepted),
            }));
        };
        self.0.insert(
            id.clone(),
            (Instant::now() + Duration::from_secs(30), request),
        );
        Ok(frames.into_iter().map(|(_, frame)| frame).collect())
    }

    fn frames(rpc: &mut Session, shell: &Shell, request: &Request) -> Option<Vec<Frame>> {
        let command = || compose::new_id().ok();
        let frame = match &request.action {
            Action::MergeBack { run, target } => dispatch(
                rpc,
                &json!({"type":"thread.merge_back","commandId":command()?,"createdBy":"user",
                    "creationSource":"mobile","sourceThreadId":request.thread,
                    "targetThreadId":target,"sourcePoint":{"type":"run","runId":run}}),
            ),
            Action::Stop(Stop::Workflow { thread, subagent }) => rpc
                .request::<StopWorkflow>(&json!({"threadId":thread,"subagentId":subagent}))
                .ok(),
            Action::Stop(Stop::Subagent {
                thread,
                subagent,
                run,
                child,
            }) => {
                let mut frames = Vec::new();
                if let Some(run) = run {
                    frames.push(dispatch(
                        rpc,
                        &json!({"type":"subagent.stop","commandId":command()?,"threadId":thread,
                            "runId":run,"subagentId":subagent}),
                    )?);
                }
                if let Some(child) = child
                    && let Some(stop) = request.stop_thread(child, shell, command()?)
                {
                    frames.push(dispatch(rpc, &stop)?);
                }
                return Some(frames);
            }
            Action::Stop(Stop::Thread(thread)) => {
                let Some(stop) = request.stop_thread(thread, shell, command()?) else {
                    return Some(Vec::new());
                };
                dispatch(rpc, &stop)
            }
            Action::ForceStop { run } => rpc
                .request::<ForceStop>(&json!({"threadId":request.thread,"runId":run}))
                .ok(),
            Action::OpenEditor { cwd } => rpc
                .request::<OpenInEditor>(&json!({"cwd":cwd,"editor":"devin"}))
                .ok(),
            Action::Goal { command, queue } => {
                let running = shell.message_running(&request.thread)?;
                let plan = compose::reply(&request.thread, running, *queue, command).ok()?;
                dispatch(rpc, &plan.payload)
            }
            Action::LinkRequest(link) => dispatch(
                rpc,
                &json!({"type":"thread.pull-request.link","commandId":command()?,
                    "threadId":request.thread,"host":link.host,"repository":link.repository,
                    "number":link.number,"url":link.url,"source":"manual"}),
            ),
            Action::UnlinkRequest(target) => dispatch(
                rpc,
                &json!({"type":"thread.pull-request.unlink","commandId":command()?,
                    "threadId":request.thread,"host":target.host,
                    "repository":target.repository,"number":target.number}),
            ),
            Action::WatchRequest { target, watching } => dispatch(
                rpc,
                &json!({"type":"thread.pull-request.watch","commandId":command()?,
                    "threadId":request.thread,"host":target.host,
                    "repository":target.repository,"number":target.number,"watching":watching}),
            ),
        };
        Some(vec![frame?])
    }

    pub(super) fn expire(&mut self, now: Instant) -> Option<(String, Reply)> {
        let id = self
            .0
            .iter()
            .find(|(_, (deadline, _))| now >= *deadline)?
            .0
            .clone();
        let (_, request) = self.0.remove(&id)?;
        Some((id, request.failed()))
    }

    pub(super) fn receive(&mut self, event: &Event) -> Option<Reply> {
        let (id, result) = match event {
            Event::Done { request_id, value } => (
                request_id,
                Ok(match value["outcome"].as_str() {
                    Some("releasing") => Done::Releasing,
                    Some("shared") => {
                        Done::Shared(value["sharedWithThreadIds"].as_array().map_or(0, Vec::len))
                    }
                    _ => Done::Accepted,
                }),
            ),
            Event::Failed {
                request_id,
                message,
                ..
            } => (request_id, Err(message.clone())),
            _ => return None,
        };
        let (_, request) = self.0.remove(id)?;
        Some(Reply { request, result })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_an_agent_tells_its_parent_and_ends_its_thread() {
        let mut rpc = Session::new();
        let mut shell = Shell::default();
        shell.apply(
            &json!({"kind":"snapshot","snapshot":{"projects":[],"threads":[
                {"id":"t","title":"T","projectId":"p"},
                {"id":"c","title":"C","projectId":"p","activeRunId":"cr",
                    "lineage":{"parentThreadId":"t","relationshipToParent":"subagent"}}
            ]}}),
        );
        let access = Access {
            read: true,
            operate: true,
            epoch: 2,
            ..Default::default()
        };
        let request = |ends_threads, child: Option<&str>| Request {
            epoch: 2,
            thread: "t".into(),
            ends_threads,
            action: Action::Stop(Stop::Subagent {
                thread: "t".into(),
                subagent: "s".into(),
                run: Some("r".into()),
                child: child.map(str::to_owned),
            }),
        };
        let mut calls = Calls::default();
        let mut start = |request| -> Vec<Value> {
            calls
                .start(&mut rpc, access, &shell, request)
                .ok()
                .into_iter()
                .flatten()
                .map(|frame| serde_json::from_str::<Value>(&frame).unwrap()["payload"].take())
                .collect()
        };
        let old = start(request(false, Some("c")));
        assert_eq!(old[0]["type"], "subagent.stop");
        assert_eq!(old[1]["type"], "run.interrupt");
        assert_eq!(old[1]["runId"], "cr");
        assert_eq!(old[1]["holdQueue"], true);
        let new = start(request(true, Some("c")));
        assert_eq!(new[1]["type"], "thread.stop");
        assert_eq!(new[1]["threadId"], "c");
        assert_eq!(start(request(true, None)).len(), 1);
        assert!(start(request(true, None)).is_empty());
    }
}
