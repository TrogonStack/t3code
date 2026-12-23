use super::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// A settings patch for favorite or hidden models.
    Save(Value),
    /// The input of a provider refresh.
    Refresh(Value),
    Limits {
        instance: String,
        cwd: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub epoch: u64,
    pub action: Action,
}

pub struct Reply {
    pub request: Request,
    pub result: Result<Value, String>,
}

struct RuntimeModeLimits;
impl rpc::Method for RuntimeModeLimits {
    const TAG: &'static str = "server.getProviderRuntimeModeLimits";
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

    fn allowed(&self, access: Access) -> bool {
        self.epoch == access.epoch
            && access.read
            && (access.settings_write || !matches!(self.action, Action::Save(_)))
    }

    fn call(&self, rpc: &mut Session) -> Option<(String, String)> {
        match &self.action {
            Action::Save(patch) => {
                rpc.request::<rpc::ServerUpdateSettings>(&json!({ "patch": patch }))
            }
            Action::Refresh(input) => rpc.request::<rpc::ServerRefreshProviders>(input),
            Action::Limits { instance, cwd } => {
                rpc.request::<RuntimeModeLimits>(&json!({ "instanceId": instance, "cwd": cwd }))
            }
        }
        .ok()
    }
}

#[derive(Default)]
pub(super) struct Calls(HashMap<String, (Instant, Request)>);

impl Calls {
    pub(super) fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        request: Request,
    ) -> Result<String, Box<Reply>> {
        if !request.allowed(access) {
            return Err(Box::new(request.failed()));
        }
        let Some((id, frame)) = request.call(rpc) else {
            return Err(Box::new(request.failed()));
        };
        let wait = if matches!(request.action, Action::Refresh(_)) {
            120
        } else {
            30
        };
        self.0
            .insert(id, (Instant::now() + Duration::from_secs(wait), request));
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
        let (id, result) = match event {
            Event::Done { request_id, value } => (request_id, Ok(value)),
            Event::Failed {
                request_id,
                message,
                ..
            } => (request_id, Err(message)),
            _ => return None,
        };
        let (_, request) = self.0.remove(id)?;
        Some(Reply {
            request,
            result: result.cloned().map_err(Clone::clone),
        })
    }
}
