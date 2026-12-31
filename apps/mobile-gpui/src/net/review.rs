//! The diffs the review screen reads: the thread's worktree, its branch, one turn, one file.
use super::*;

const READ: Duration = Duration::from_secs(60);
pub(crate) const OFFLINE: &str = "Connection lost. Try again.";

struct Preview;
impl rpc::Method for Preview {
    const TAG: &'static str = "review.getDiffPreview";
    type Payload = Value;
    type Success = Value;
}

struct TurnDiff;
impl rpc::Method for TurnDiff {
    const TAG: &'static str = "orchestration.getTurnDiff";
    type Payload = Value;
    type Success = Value;
}

struct FullDiff;
impl rpc::Method for FullDiff {
    const TAG: &'static str = "orchestration.getFullThreadDiff";
    type Payload = Value;
    type Success = Value;
}

pub enum Ask {
    /// The input of `review.getDiffPreview`.
    Preview(Value),
    Turn {
        thread: String,
        ordinal: u32,
    },
}

pub struct Request {
    pub epoch: u64,
    pub ask: Ask,
    pub reply: Sender<Result<Value, String>>,
}

impl Request {
    pub(super) fn failed(self, message: &str) {
        let _ = self.reply.try_send(Err(message.into()));
    }
}

#[derive(Default)]
pub(super) struct Calls(HashMap<String, (Sender<Result<Value, String>>, Instant)>);

impl Calls {
    pub fn start(&mut self, rpc: &mut Session, access: Access, req: Request) -> Option<String> {
        let allowed = match &req.ask {
            Ask::Preview(_) => access.files_read,
            Ask::Turn { .. } => access.read,
        };
        if !allowed || access.epoch != req.epoch {
            req.failed(OFFLINE);
            return None;
        }
        let call = match &req.ask {
            Ask::Preview(input) => rpc.request::<Preview>(input),
            Ask::Turn { thread, ordinal: 1 } => rpc.request::<FullDiff>(&json!({
                "threadId": thread, "toTurnCount": 1, "ignoreWhitespace": false})),
            Ask::Turn { thread, ordinal } => rpc.request::<TurnDiff>(&json!({
                "threadId": thread, "fromTurnCount": ordinal.saturating_sub(1),
                "toTurnCount": ordinal, "ignoreWhitespace": false})),
        };
        match call {
            Ok((id, frame)) => {
                self.0.insert(id, (req.reply, Instant::now() + READ));
                Some(frame)
            }
            Err(error) => {
                req.failed(&error.to_string());
                None
            }
        }
    }

    pub fn expire(&mut self, now: Instant) -> Vec<String> {
        let late = self.0.extract_if(|_, (reply, until)| {
            let late = now >= *until;
            if late {
                let _ = reply.try_send(Err("The server did not answer in time.".into()));
            }
            late || reply.is_closed()
        });
        late.map(|(id, _)| id).collect()
    }

    pub fn receive(&mut self, event: &Event) -> bool {
        let (id, result) = match event {
            Event::Done { request_id, value } => (request_id, Ok(value)),
            Event::Failed {
                request_id,
                message,
                ..
            } => (request_id, Err(message)),
            _ => return false,
        };
        let Some((reply, _)) = self.0.remove(id) else {
            return false;
        };
        let _ = reply.try_send(result.cloned().map_err(String::clone));
        true
    }
}
