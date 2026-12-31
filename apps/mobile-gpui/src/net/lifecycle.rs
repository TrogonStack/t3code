use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Archive,
    Settle,
    Unsettle,
    Snooze(String),
    Wake,
    Fork {
        run: String,
        target: String,
        title: String,
    },
}

pub struct Request {
    pub epoch: u64,
    pub thread: String,
    pub action: Action,
}

pub struct Reply {
    pub request: Request,
    pub saved: bool,
}

impl Request {
    pub(super) fn failed(self) -> Reply {
        Reply {
            request: self,
            saved: false,
        }
    }

    fn payload(&self, command: String) -> Value {
        let kind = match &self.action {
            Action::Archive => "thread.archive",
            Action::Settle => "thread.settle",
            Action::Unsettle => "thread.unsettle",
            Action::Snooze(_) => "thread.snooze",
            Action::Wake => "thread.unsnooze",
            Action::Fork { run, target, title } => {
                return json!({"type":"thread.fork","commandId":command,"createdBy":"user",
                    "creationSource":"mobile","sourceThreadId":self.thread,"targetThreadId":target,
                    "sourcePoint":{"type":"run","runId":run},"title":title});
            }
        };
        let mut payload = json!({"type":kind,"commandId":command,"threadId":self.thread});
        match &self.action {
            Action::Snooze(until) => payload["snoozedUntil"] = json!(until),
            Action::Unsettle | Action::Wake => payload["reason"] = json!("user"),
            Action::Archive | Action::Settle | Action::Fork { .. } => {}
        }
        payload
    }
}

#[derive(Default)]
pub(super) struct Calls(HashMap<String, (Instant, Request)>);

impl Calls {
    pub(super) fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        request: Request,
    ) -> Result<String, Reply> {
        let busy = self.0.values().any(|(_, r)| r.thread == request.thread);
        if busy
            || access.epoch != request.epoch
            || !access.read
            || !access.operate
            || !shell.has_live_thread(&request.thread)
        {
            return Err(request.failed());
        }
        let Ok(command) = compose::new_id() else {
            return Err(request.failed());
        };
        let Ok((id, frame)) =
            rpc.request::<rpc::OrchestrationDispatchCommand>(&request.payload(command))
        else {
            return Err(request.failed());
        };
        self.0
            .insert(id, (Instant::now() + Duration::from_secs(30), request));
        Ok(frame)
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
        let (id, saved) = match event {
            Event::Done { request_id, value } => (request_id, value["sequence"].is_u64()),
            Event::Failed { request_id, .. } => (request_id, false),
            _ => return None,
        };
        let (_, request) = self.0.remove(id)?;
        Some(Reply { request, saved })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn organizing_requires_a_live_thread_and_operate_and_runs_threads_side_by_side() {
        let mut rpc = Session::new();
        let mut shell = Shell::default();
        shell.apply(
            &json!({"kind":"snapshot","snapshot":{"projects":[],"threads":[
                {"id":"a","title":"A","projectId":"p"},{"id":"b","title":"B","projectId":"p"}
            ]}}),
        );
        let mut access = Access {
            read: true,
            epoch: 5,
            ..Default::default()
        };
        let request = |thread: &str, action| Request {
            epoch: 5,
            thread: thread.into(),
            action,
        };
        let mut calls = Calls::default();
        let mut start = |calls: &mut Calls, access, request| {
            calls
                .start(&mut rpc, access, &shell, request)
                .map(|frame| serde_json::from_str::<Value>(&frame).unwrap())
        };
        assert!(start(&mut calls, access, request("a", Action::Settle)).is_err());
        access.operate = true;
        assert!(start(&mut calls, access, request("gone", Action::Settle)).is_err());
        let until = "2026-01-02T09:00:00.000Z";
        let snooze = start(
            &mut calls,
            access,
            request("a", Action::Snooze(until.into())),
        )
        .ok()
        .unwrap();
        assert_eq!(snooze["payload"]["type"], "thread.snooze");
        assert_eq!(snooze["payload"]["snoozedUntil"], until);
        assert!(start(&mut calls, access, request("a", Action::Wake)).is_err());
        let wake = start(&mut calls, access, request("b", Action::Wake))
            .ok()
            .unwrap();
        assert_eq!(wake["payload"]["type"], "thread.unsnooze");
        assert_eq!(wake["payload"]["reason"], "user");
        let done = |frame: &Value, value| Event::Done {
            request_id: frame["id"].as_str().unwrap().into(),
            value,
        };
        let reply = calls.receive(&done(&wake, json!({"sequence":4}))).unwrap();
        assert!(reply.saved && reply.request.thread == "b");
        assert!(!calls.receive(&done(&snooze, json!({}))).unwrap().saved);
    }
}
