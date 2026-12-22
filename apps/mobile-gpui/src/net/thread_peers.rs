use super::*;
use std::collections::HashSet;

// Names omit expired links and need only thread read permission. The full
// inventory probes each peer and is restricted to machine administrators.
struct Names;
impl rpc::Method for Names {
    const TAG: &'static str = "peerLinks.names";
    type Payload = Value;
    type Success = Value;
}

pub(super) enum Request {
    Paste(Sender<HashSet<String>>),
    Send(Box<(Destination, String)>),
}

#[derive(Default)]
pub(super) struct Queries(HashMap<String, (Instant, Request)>);
impl Queries {
    fn start(&mut self, rpc: &mut Session, request: Request) -> Option<String> {
        let (id, frame) = rpc.request::<Names>(&json!({})).ok()?;
        self.0
            .insert(id, (Instant::now() + Duration::from_secs(5), request));
        Some(frame)
    }
    pub fn for_paste(
        &mut self,
        rpc: &mut Session,
        reply: Sender<HashSet<String>>,
    ) -> Option<String> {
        self.start(rpc, Request::Paste(reply))
    }
    pub fn before_send(
        &mut self,
        rpc: &mut Session,
        destination: Destination,
        text: &str,
    ) -> Result<Vec<String>, String> {
        self.start(rpc, Request::Send(Box::new((destination, text.to_owned()))))
            .map(|frame| vec![frame])
            .ok_or_else(|| "Attached thread unavailable".into())
    }
    pub fn expire(&mut self, now: Instant) -> Vec<(String, bool)> {
        self.0
            .extract_if(|_, (deadline, _)| *deadline <= now)
            .map(|(id, (_, request))| (id, matches!(request, Request::Send(_))))
            .collect()
    }
    pub fn receive(&mut self, event: &Event) -> Option<(Request, HashSet<String>)> {
        let (id, links) = match event {
            Event::Done { request_id, value } => (request_id, value["links"].as_array()),
            Event::Failed { request_id, .. } => (request_id, None),
            _ => return None,
        };
        let (_, request) = self.0.remove(id)?;
        let names = links
            .into_iter()
            .flatten()
            .filter_map(|link| link["environmentId"].as_str())
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        Some((request, names))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_require_offered_links_and_only_match_their_own_request() {
        let mut calls = Calls::default();
        let access = Access {
            read: true,
            operate: true,
            ..Default::default()
        };
        assert!(!calls.offers_links(access));
        calls.thread_controls = crate::thread_controls::Values::decode(
            &json!({"settings":{"linkedEnvironmentsEnabled":true},"environment":{"capabilities":{"peerLinks":true}}}),
        );
        assert!(calls.offers_links(access));
        assert!(!calls.offers_links(Access {
            read: false,
            ..access
        }));
        let (tx, _) = async_channel::bounded(1);
        let frame = calls.peers.for_paste(&mut Session::new(), tx).unwrap();
        assert!(frame.contains("peerLinks.names"));
        let id = calls.peers.0.keys().next().unwrap().clone();
        let reply = Event::Done {
            request_id: id,
            value: json!({"links":[{"environmentId":"remote","label":"Office"}]}),
        };
        let (_, names) = calls.peers.receive(&reply).unwrap();
        assert!(names.contains("remote"));
        assert!(calls.peers.receive(&reply).is_none());
    }
}
