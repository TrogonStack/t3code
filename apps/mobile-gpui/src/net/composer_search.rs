//! Lookups the composer popover makes while someone types. A newer lookup of
//! the same kind replaces the one still running.
use super::*;

struct ListPullRequests;
impl rpc::Method for ListPullRequests {
    const TAG: &'static str = "pullRequests.list";
    type Payload = Value;
    type Success = Value;
}

struct ReadPullRequest;
impl rpc::Method for ReadPullRequest {
    const TAG: &'static str = "pullRequests.detail";
    type Payload = Value;
    type Success = Value;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Paths {
        cwd: String,
        query: String,
    },
    PullRequests {
        project: String,
        query: String,
    },
    PullRequest {
        project: String,
        repository: String,
        number: u64,
    },
    /// Look again for the skills and commands a folder adds.
    Rescan {
        instance: String,
        cwd: String,
    },
}

impl Ask {
    fn wait(&self) -> Duration {
        Duration::from_secs(if matches!(self, Self::Rescan { .. }) {
            60
        } else {
            20
        })
    }

    fn call(&self, rpc: &mut Session) -> Result<(String, String), String> {
        match self {
            Self::Paths { cwd, query } => rpc.request::<rpc::ProjectsSearchEntries>(
                &json!({"cwd":cwd,"query":query,"limit":20}),
            ),
            Self::PullRequests { project, query } => {
                let mut payload = json!({"projectId":project,"state":"all","limit":200});
                if !query.is_empty() {
                    payload["query"] = json!(query);
                }
                rpc.request::<ListPullRequests>(&payload)
            }
            Self::PullRequest {
                project,
                repository,
                number,
            } => rpc.request::<ReadPullRequest>(
                &json!({"projectId":project,"repository":repository,"number":number}),
            ),
            Self::Rescan { instance, cwd } => rpc
                .request::<rpc::ServerRefreshProviders>(&json!({"instanceId":instance,"cwd":cwd})),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    pub epoch: u64,
    pub serial: u64,
    pub ask: Ask,
}

pub struct Reply {
    pub request: Request,
    pub result: Result<Value, String>,
}

struct Call {
    id: String,
    until: Instant,
    request: Request,
}

#[derive(Default)]
pub(super) struct Calls(Vec<Call>);

impl Calls {
    /// Frames to send, and the answer when the lookup cannot start.
    pub(super) fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        request: Request,
    ) -> (Vec<String>, Option<Reply>) {
        let kind = std::mem::discriminant(&request.ask);
        let mut frames = self.stop(rpc, |ask| std::mem::discriminant(ask) == kind);
        let allowed = access.read
            && request.epoch == access.epoch
            && (access.files_read || !matches!(request.ask, Ask::Paths { .. }));
        let call = if allowed {
            request.ask.call(rpc)
        } else {
            Err(String::new())
        };
        match call {
            Ok((id, frame)) => {
                frames.push(frame);
                self.0.push(Call {
                    id,
                    until: Instant::now() + request.ask.wait(),
                    request,
                });
                (frames, None)
            }
            Err(error) => {
                let result = Err(error);
                (frames, Some(Reply { request, result }))
            }
        }
    }

    pub(super) fn stop(
        &mut self,
        rpc: &mut Session,
        matching: impl Fn(&Ask) -> bool,
    ) -> Vec<String> {
        self.0
            .extract_if(.., |call| matching(&call.request.ask))
            .map(|call| rpc.interrupt(&call.id))
            .collect()
    }

    /// The popover closed. A rescan still finishes, for the next time it opens.
    pub(super) fn stop_searches(&mut self, rpc: &mut Session) -> Vec<String> {
        self.stop(rpc, |ask| !matches!(ask, Ask::Rescan { .. }))
    }

    pub(super) fn expire(&mut self, now: Instant) -> Vec<(String, Reply)> {
        self.0
            .extract_if(.., |call| call.until <= now)
            .map(|call| {
                let reply = Reply {
                    request: call.request,
                    result: Err("The server did not answer in time.".into()),
                };
                (call.id, reply)
            })
            .collect()
    }

    pub(super) fn receive(&mut self, event: &Event) -> Option<Reply> {
        let (id, result) = match event {
            Event::Done { request_id, value } => (request_id, Ok(value)),
            Event::Failed {
                request_id,
                message,
                ..
            } => (request_id, Err(message.clone())),
            _ => return None,
        };
        let at = self.0.iter().position(|call| call.id == *id)?;
        Some(Reply {
            request: self.0.swap_remove(at).request,
            result: result.cloned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_replaces_the_running_search_and_leaves_a_rescan_alone() {
        let access = Access {
            epoch: 1,
            read: true,
            files_read: true,
            ..Default::default()
        };
        let ask = |serial, ask| Request {
            epoch: 1,
            serial,
            ask,
        };
        let paths = |serial, query: &str| {
            let (cwd, query) = ("/repo".to_owned(), query.to_owned());
            ask(serial, Ask::Paths { cwd, query })
        };
        let mut rpc = Session::new();
        let mut calls = Calls::default();
        assert_eq!(calls.start(&mut rpc, access, paths(1, "a")).0.len(), 1);
        let rescan = Ask::Rescan {
            instance: "codex".into(),
            cwd: "/repo".into(),
        };
        assert_eq!(calls.start(&mut rpc, access, ask(2, rescan)).0.len(), 1);
        let first = calls.0[0].id.clone();
        assert_eq!(calls.start(&mut rpc, access, paths(3, "ab")).0.len(), 2);
        let late = Event::Done {
            request_id: first,
            value: json!({"entries":[]}),
        };
        assert!(calls.receive(&late).is_none());
        assert_eq!(calls.stop_searches(&mut rpc).len(), 1);
        assert!(matches!(
            calls.0.as_slice(),
            [Call {
                request: Request { serial: 2, .. },
                ..
            }]
        ));
        let unreadable = Access {
            files_read: false,
            ..access
        };
        assert!(
            calls
                .start(&mut rpc, unreadable, paths(4, "a"))
                .1
                .is_some_and(|reply| reply.result.is_err())
        );
    }
}
