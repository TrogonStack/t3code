use super::*;
use std::collections::HashSet;

/// A message that waits until the thread runs in the permission mode chosen for it.
pub(super) struct Waiting {
    request_id: String,
    deadline: Instant,
    pub(super) destination: Destination,
    pub(super) text: String,
    pub(super) peers: Option<HashSet<String>>,
}

#[derive(Default)]
pub(super) struct Change(Option<Waiting>);

pub(super) const FAILED: &str = "Could not change the permission mode. The message was not sent.";

impl Change {
    pub fn waits(&self) -> bool {
        self.0.is_some()
    }

    pub fn before_send(
        &mut self,
        rpc: &mut Session,
        (thread, mode): (&str, &str),
        (destination, text): (Destination, &str),
        peers: Option<HashSet<String>>,
    ) -> Result<String, String> {
        let command = json!({
            "type": "thread.runtime-mode.set",
            "threadId": thread,
            "commandId": compose::new_id()?,
            "runtimeMode": mode,
        });
        let (request_id, frame) = rpc.request::<rpc::OrchestrationDispatchCommand>(&command)?;
        self.0 = Some(Waiting {
            request_id,
            deadline: Instant::now() + Duration::from_secs(15),
            destination,
            text: text.to_owned(),
            peers,
        });
        Ok(frame)
    }

    pub fn expire(&mut self, now: Instant) -> Option<String> {
        let late = self.0.take_if(|waiting| waiting.deadline <= now)?;
        Some(late.request_id)
    }

    /// The message once its mode is set, or nothing when the server refused the mode.
    pub fn receive(&mut self, event: &Event) -> Option<Option<Waiting>> {
        let (id, set) = match event {
            Event::Done { request_id, value } => (request_id, value["sequence"].is_u64()),
            Event::Failed { request_id, .. } => (request_id, false),
            _ => return None,
        };
        let waiting = self.0.take_if(|waiting| waiting.request_id == *id)?;
        Some(set.then_some(waiting))
    }
}
