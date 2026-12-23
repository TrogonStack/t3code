//! Calls that rows of the conversation make for themselves, such as following a command's output.

use super::{Access, Event, Session, compose, rpc};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub enum Ask {
    /// Follows how the thread's worktree is being prepared.
    Setup {
        thread: String,
    },
    CancelSetup {
        thread: String,
    },
    /// Prepares the workspace of a turn again after that failed.
    Prepare {
        thread: String,
        run: String,
    },
    /// Follows what a command prints.
    Output {
        thread: String,
        item: String,
    },
    Save {
        folder: String,
        path: String,
        text: String,
    },
    /// Follows what the parent thread knows about the workflow that a thread runs.
    Workflow {
        parent: String,
        child: String,
    },
    /// The scheduled tasks, for as long as somebody listens.
    Tasks,
    /// Signs a server of the agent in, or ends that with the address the browser landed on.
    SignIn {
        thread: String,
        target: super::activity::SignIn,
        callback: Option<String>,
    },
    /// The servers whose sign-in notices never show again.
    DismissSignIns {
        servers: Vec<String>,
    },
    /// The agents' own servers that T3's sessions skip.
    TurnOffServers {
        servers: Vec<String>,
    },
}

#[derive(Debug, PartialEq)]
pub enum Answer {
    Item(Value),
    Done(Value),
    Failed(String),
}

pub struct Request {
    pub epoch: u64,
    pub ask: Ask,
    pub reply: async_channel::Sender<Answer>,
}

struct SubscribeSetup;
impl rpc::Method for SubscribeSetup {
    const TAG: &'static str = "subscribeWorktreeSetup";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

struct SubscribeParent;
impl rpc::Method for SubscribeParent {
    const TAG: &'static str = <rpc::SubscribeThread as rpc::Method>::TAG;
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

struct CancelSetup;
impl rpc::Method for CancelSetup {
    const TAG: &'static str = "worktreeSetup.cancel";
    type Payload = Value;
    type Success = Value;
}

struct SubscribeOutput;
impl rpc::Method for SubscribeOutput {
    const TAG: &'static str = "orchestration.subscribeCommandOutput";
    const STREAMING: bool = true;
    type Payload = Value;
    type Success = Value;
}

struct WriteFile;
impl rpc::Method for WriteFile {
    const TAG: &'static str = "projects.writeFile";
    type Payload = Value;
    type Success = Value;
}

struct StartSignIn;
impl rpc::Method for StartSignIn {
    const TAG: &'static str = "provider.mcpSignIn.start";
    type Payload = Value;
    type Success = Value;
}

struct CompleteSignIn;
impl rpc::Method for CompleteSignIn {
    const TAG: &'static str = "provider.mcpSignIn.complete";
    type Payload = Value;
    type Success = Value;
}

struct Call {
    reply: async_channel::Sender<Answer>,
    /// None for a subscription, which lasts until its reader is gone.
    deadline: Option<Instant>,
    /// Passes on only what a thread's frames say about the agent working in this thread.
    child: Option<String>,
}

impl Call {
    fn item(&self, value: &Value) -> Option<Value> {
        let Some(child) = &self.child else {
            return Some(value.clone());
        };
        let agent = match value["kind"].as_str()? {
            "snapshot" => value["projection"]["subagents"]
                .as_array()?
                .iter()
                .find(|agent| agent["childThreadId"] == **child)?,
            _ => {
                let event = &value["event"];
                (event["type"] == "subagent.updated").then_some(&event["payload"])?
            }
        };
        (agent["childThreadId"] == **child).then(|| agent.clone())
    }
}

#[derive(Default)]
pub(super) struct Calls(HashMap<String, Call>);

impl Calls {
    pub fn start(&mut self, rpc: &mut Session, access: Access, request: Request) -> Option<String> {
        let Request { epoch, ask, reply } = request;
        let allowed = access.epoch == epoch
            && match ask {
                Ask::Setup { .. } | Ask::Output { .. } | Ask::Tasks | Ask::Workflow { .. } => {
                    access.read
                }
                Ask::CancelSetup { .. } | Ask::Prepare { .. } => access.operate,
                Ask::Save { .. } => access.files_write,
                Ask::SignIn { .. } => access.providers_manage,
                Ask::DismissSignIns { .. } | Ask::TurnOffServers { .. } => access.settings_write,
            };
        let streaming = matches!(
            ask,
            Ask::Setup { .. } | Ask::Output { .. } | Ask::Tasks | Ask::Workflow { .. }
        );
        let child = match &ask {
            Ask::Workflow { child, .. } => Some(child.clone()),
            _ => None,
        };
        let patience = if matches!(ask, Ask::SignIn { .. }) {
            120
        } else {
            30
        };
        let made = if !allowed {
            Err("Reconnect and try again.".into())
        } else {
            match ask {
                Ask::Setup { thread } => {
                    rpc.request::<SubscribeSetup>(&json!({"threadId": thread}))
                }
                Ask::Tasks => rpc.request::<rpc::SubscribeScheduledTasks>(&json!({})),
                Ask::Workflow { parent, .. } => rpc.request::<SubscribeParent>(
                    &json!({"threadId": parent, "acceptBoundedSnapshot": true}),
                ),
                Ask::CancelSetup { thread } => {
                    rpc.request::<CancelSetup>(&json!({"threadId": thread}))
                }
                Ask::Output { thread, item } => {
                    rpc.request::<SubscribeOutput>(&json!({"threadId": thread, "itemId": item}))
                }
                Ask::Prepare { thread, run } => compose::new_id().and_then(|command| {
                    rpc.request::<rpc::OrchestrationDispatchCommand>(&json!({
                        "type": "prepared-run.retry", "commandId": command,
                        "threadId": thread, "runId": run,
                    }))
                }),
                Ask::Save { folder, path, text } => rpc.request::<WriteFile>(
                    &json!({"cwd": folder, "relativePath": path, "contents": text}),
                ),
                Ask::SignIn {
                    thread,
                    target,
                    callback,
                } => {
                    let mut input = json!({"threadId": thread,
                        "providerThreadId": target.provider_thread, "server": target.server});
                    if let Some(callback) = callback {
                        input["callbackUrl"] = callback.into();
                        rpc.request::<CompleteSignIn>(&input)
                    } else {
                        rpc.request::<StartSignIn>(&input)
                    }
                }
                Ask::DismissSignIns { servers } => rpc.request::<rpc::ServerUpdateSettings>(
                    &json!({"patch": {"dismissedMcpSignIns": servers}}),
                ),
                Ask::TurnOffServers { servers } => rpc.request::<rpc::ServerUpdateSettings>(
                    &json!({"patch": {"disabledAgentMcpServers": servers}}),
                ),
            }
        };
        match made {
            Ok((id, frame)) => {
                let deadline = (!streaming).then(|| Instant::now() + Duration::from_secs(patience));
                self.0.insert(
                    id,
                    Call {
                        reply,
                        deadline,
                        child,
                    },
                );
                Some(frame)
            }
            Err(error) => {
                let _ = reply.try_send(Answer::Failed(error));
                None
            }
        }
    }

    /// The calls to interrupt: nobody reads them any more, or the server never answered.
    pub fn expire(&mut self, now: Instant) -> Vec<String> {
        self.0
            .extract_if(|_, call| {
                call.reply.is_closed() || call.deadline.is_some_and(|deadline| now >= deadline)
            })
            .map(|(id, call)| {
                let _ = call
                    .reply
                    .try_send(Answer::Failed("The server did not answer.".into()));
                id
            })
            .collect()
    }

    pub fn receive(&mut self, event: &Event) -> bool {
        let (id, answer) = match event {
            Event::Item { request_id, value } => {
                let Some(call) = self.0.get(request_id) else {
                    return false;
                };
                if let Some(value) = call.item(value) {
                    let _ = call.reply.try_send(Answer::Item(value));
                }
                return true;
            }
            Event::Done { request_id, value } => (request_id, Answer::Done(value.clone())),
            Event::Failed {
                request_id,
                message,
                ..
            } => (request_id, Answer::Failed(message.clone())),
            _ => return false,
        };
        let Some(call) = self.0.remove(id) else {
            return false;
        };
        let _ = call.reply.try_send(answer);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subscription_ends_with_its_reader_and_writing_needs_permission() {
        let (mut rpc, mut calls) = (Session::new(), Calls::default());
        let access = Access {
            epoch: 3,
            read: true,
            ..Default::default()
        };
        let (reply, answers) = async_channel::unbounded();
        let mut start = |calls: &mut Calls, access, ask| {
            let reply = reply.clone();
            let frame = calls.start(
                &mut rpc,
                access,
                Request {
                    epoch: 3,
                    ask,
                    reply,
                },
            )?;
            serde_json::from_str::<Value>(&frame).ok()
        };
        let save = || Ask::Save {
            folder: "/work".into(),
            path: "plan.md".into(),
            text: "# Plan\n".into(),
        };
        assert!(start(&mut calls, access, save()).is_none());
        assert!(matches!(answers.try_recv(), Ok(Answer::Failed(_))));
        let writer = Access {
            files_write: true,
            ..access
        };
        let frame = start(&mut calls, writer, save()).unwrap();
        assert_eq!(frame["tag"], "projects.writeFile");
        assert_eq!(frame["payload"]["relativePath"], "plan.md");
        assert!(calls.receive(&Event::Done {
            request_id: frame["id"].as_str().unwrap().into(),
            value: json!({"relativePath": "plan.md"}),
        }));
        assert!(matches!(answers.try_recv(), Ok(Answer::Done(_))));

        let setup = Ask::Setup { thread: "a".into() };
        let id = start(&mut calls, access, setup).unwrap()["id"].clone();
        let late = Instant::now() + Duration::from_secs(600);
        assert!(calls.expire(late).is_empty());
        assert!(calls.receive(&Event::Item {
            request_id: id.as_str().unwrap().into(),
            value: Value::Null,
        }));
        drop(answers);
        assert_eq!(calls.expire(late), [id.as_str().unwrap()]);
    }
}
