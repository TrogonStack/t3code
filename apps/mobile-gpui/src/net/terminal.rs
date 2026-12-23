//! The open thread's terminals: the list of sessions, one attached screen, and what is typed.
use super::*;
use crate::terminal_session::{Directory, Summary};

const CALL: Duration = Duration::from_secs(20);

macro_rules! method {
    ($name:ident, $tag:literal, $streaming:literal) => {
        struct $name;
        impl rpc::Method for $name {
            const TAG: &'static str = $tag;
            const STREAMING: bool = $streaming;
            type Payload = Value;
            type Success = Value;
        }
    };
}

method!(Metadata, "subscribeTerminalMetadata", true);
method!(Attach, "terminal.attach", true);
method!(Observe, "terminal.observe", true);
method!(Open, "terminal.open", false);
method!(Write, "terminal.write", false);
method!(Resize, "terminal.resize", false);
method!(Clear, "terminal.clear", false);
method!(Close, "terminal.close", false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A stream of events, which ends when the reply channel is dropped.
    Attach,
    Observe,
    Open,
    Write,
    Resize,
    Clear,
    Close,
}

pub struct Request {
    pub epoch: u64,
    pub ask: Ask,
    pub input: Value,
    pub reply: Sender<Result<Value, String>>,
}

impl Request {
    pub(super) fn failed(self, message: &str) {
        let _ = self.reply.try_send(Err(message.into()));
    }
}

struct Call {
    reply: Sender<Result<Value, String>>,
    until: Option<Instant>,
}

#[derive(Default)]
enum List {
    #[default]
    Unread,
    Asked(String),
    Refused(String),
}

#[derive(Default)]
pub(super) struct Calls {
    calls: HashMap<String, Call>,
    list: List,
    read: bool,
    known: Directory,
    told: Option<News>,
}

/// The sessions of one thread, or why the server would not list them.
pub type News = (String, Result<Vec<Summary>, String>);

impl Calls {
    /// Lists terminals only while a thread is open.
    pub fn drive(
        &mut self,
        rpc: &mut Session,
        access: Access,
        thread: Option<&str>,
    ) -> (Option<String>, Option<News>) {
        let Some(thread) = thread.filter(|_| access.terminal_read) else {
            let List::Asked(id) = std::mem::take(&mut self.list) else {
                return (None, None);
            };
            (self.read, self.told) = (false, None);
            return (Some(rpc.interrupt(&id)), None);
        };
        let mut frame = None;
        if matches!(self.list, List::Unread) {
            self.list = match rpc.request::<Metadata>(&json!({})) {
                Ok((id, request)) => {
                    frame = Some(request);
                    List::Asked(id)
                }
                Err(error) => List::Refused(error),
            };
        }
        let now = match &self.list {
            List::Refused(error) => Err(error.clone()),
            _ if self.read => Ok(self.known.of(thread)),
            _ => return (frame, None),
        };
        let news = (thread.to_owned(), now);
        if self.told.as_ref() == Some(&news) {
            return (frame, None);
        }
        self.told = Some(news.clone());
        (frame, Some(news))
    }

    pub fn start(&mut self, rpc: &mut Session, access: Access, req: Request) -> Option<String> {
        let allowed = match req.ask {
            Ask::Observe => access.terminal_read,
            _ => access.terminal_operate,
        };
        if !allowed || access.epoch != req.epoch {
            req.failed(review::OFFLINE);
            return None;
        }
        let input = &req.input;
        let call = match req.ask {
            Ask::Attach => rpc.request::<Attach>(input),
            Ask::Observe => rpc.request::<Observe>(input),
            Ask::Open => rpc.request::<Open>(input),
            Ask::Write => rpc.request::<Write>(input),
            Ask::Resize => rpc.request::<Resize>(input),
            Ask::Clear => rpc.request::<Clear>(input),
            Ask::Close => rpc.request::<Close>(input),
        };
        match call {
            Ok((id, frame)) => {
                let streams = matches!(req.ask, Ask::Attach | Ask::Observe);
                let call = Call {
                    reply: req.reply,
                    until: (!streams).then(|| Instant::now() + CALL),
                };
                self.calls.insert(id, call);
                Some(frame)
            }
            Err(error) => {
                req.failed(&error);
                None
            }
        }
    }

    /// Calls nobody waits for any more, among them the stream of a screen that closed.
    pub fn expire(&mut self, now: Instant) -> Vec<String> {
        let late = self.calls.extract_if(|_, call| {
            let late = call.until.is_some_and(|until| now >= until);
            if late {
                let _ = call
                    .reply
                    .try_send(Err("The server did not answer in time.".into()));
            }
            // A write runs to its end even when its screen is gone.
            late || (call.until.is_none() && call.reply.is_closed())
        });
        late.map(|(id, _)| id).collect()
    }

    pub fn receive(&mut self, event: &Event) -> bool {
        let id = match event {
            Event::Item { request_id, .. }
            | Event::Done { request_id, .. }
            | Event::Failed { request_id, .. } => request_id,
            _ => return false,
        };
        if matches!(&self.list, List::Asked(list) if list == id) {
            match event {
                Event::Item { value, .. } => {
                    self.known.apply(value);
                    self.read = true;
                }
                Event::Failed { message, .. } => self.list = List::Refused(message.clone()),
                _ => self.list = List::Refused(review::OFFLINE.into()),
            }
            return true;
        }
        let Some(call) = self.calls.get(id) else {
            return false;
        };
        match event {
            Event::Item { value, .. } => {
                let _ = call.reply.try_send(Ok(value.clone()));
                return true;
            }
            Event::Done { value, .. } if call.until.is_some() => {
                let _ = call.reply.try_send(Ok(value.clone()));
            }
            Event::Failed { message, .. } => {
                let _ = call.reply.try_send(Err(message.clone()));
            }
            _ => {}
        }
        self.calls.remove(id);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_are_listed_for_the_open_thread_only() {
        let access = Access {
            epoch: 1,
            terminal_read: true,
            ..Default::default()
        };
        let (mut rpc, mut calls) = (Session::new(), Calls::default());
        assert!(calls.drive(&mut rpc, access, None).0.is_none());
        let (frame, _) = calls.drive(&mut rpc, access, Some("a"));
        assert!(frame.is_some_and(|f| f.contains("subscribeTerminalMetadata")));
        let terminal = |thread: &str| {
            json!({"threadId":thread,"terminalId":"term-1","cwd":"/repo",
            "worktreePath":null,"status":"running","hasRunningSubprocess":false,"label":"zsh"})
        };
        let item = |value: Value| Event::Item {
            request_id: "0".into(),
            value,
        };
        let all = json!({"type":"snapshot","terminals":[terminal("a"), terminal("b")]});
        assert!(calls.receive(&item(all)));
        let (_, news) = calls.drive(&mut rpc, access, Some("a"));
        assert!(news.is_some_and(|(id, list)| id == "a" && list.is_ok_and(|l| l.len() == 1)));
        let other = json!({"type":"remove","threadId":"b","terminalId":"term-1"});
        calls.receive(&item(other));
        assert!(calls.drive(&mut rpc, access, Some("a")).1.is_none());
        let (frame, _) = calls.drive(&mut rpc, access, None);
        assert!(frame.is_some_and(|f| f.contains("Interrupt")));

        let (reply, answer) = async_channel::unbounded();
        let request = Request {
            epoch: 1,
            ask: Ask::Write,
            input: json!({}),
            reply,
        };
        assert!(calls.start(&mut rpc, access, request).is_none());
        assert!(answer.try_recv().is_ok_and(|r| r.is_err()));
    }
}
