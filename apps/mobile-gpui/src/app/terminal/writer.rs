//! What is typed into one terminal, sent in order and one call at a time.
use crate::app::Owner;
use crate::net::{
    Command,
    terminal::{Ask, Request},
};
use crate::terminal_session::writes;
use async_channel::Sender;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

/// Where a terminal's calls go.
#[derive(Clone)]
pub(super) struct Line {
    pub commands: Sender<(Owner, Command)>,
    pub owner: Owner,
    pub epoch: u64,
}

impl Line {
    pub fn start(&self, ask: Ask, input: Value) -> async_channel::Receiver<Result<Value, String>> {
        let (reply, answers) = async_channel::unbounded();
        let request = Request {
            epoch: self.epoch,
            ask,
            input,
            reply,
        };
        let _ = self
            .commands
            .try_send((self.owner, Command::Terminal(Box::new(request))));
        answers
    }

    pub async fn call(&self, ask: Ask, input: Value) -> Result<Value, String> {
        let answer = self.start(ask, input).recv().await;
        answer.unwrap_or_else(|_| Err(crate::net::review::OFFLINE.into()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Typed,
    Pasted,
    /// The emulator's own answer to a query from the shell.
    Reply,
}

#[derive(Default)]
struct Queue {
    items: VecDeque<(Kind, String)>,
    /// Ends the paste that is on its way.
    cut: bool,
    epoch: u64,
}

impl Queue {
    fn push(&mut self, kind: Kind, data: String) {
        if kind == Kind::Typed && matches!(data.as_str(), "\x03" | "\x04") {
            self.items.retain(|(kind, _)| *kind != Kind::Pasted);
            self.cut = true;
            self.items.push_front((kind, data));
            return;
        }
        match self.items.back_mut() {
            Some((last, text)) if *last == kind && kind == Kind::Typed && !interrupts(text) => {
                text.push_str(&data);
            }
            _ => self.items.push_back((kind, data)),
        }
    }
}

fn interrupts(text: &str) -> bool {
    matches!(text, "\x03" | "\x04")
}

pub(super) struct Writer {
    queue: Rc<RefCell<Queue>>,
    wake: Sender<()>,
}

impl Writer {
    /// The sender outlives its screen, so nothing typed before leaving is lost.
    pub fn new(line: Line, thread: String, terminal: String, cx: &gpui::App) -> Self {
        let queue = Rc::new(RefCell::new(Queue {
            epoch: line.epoch,
            ..Default::default()
        }));
        let (wake, woken) = async_channel::bounded(1);
        let waiting = queue.clone();
        cx.spawn(async move |_| {
            while woken.recv().await.is_ok() {
                loop {
                    let Some((kind, data)) = waiting.borrow_mut().items.pop_front() else {
                        break;
                    };
                    send(&line, &waiting, writes(&thread, &terminal, &data), kind).await;
                }
            }
        })
        .detach();
        Self { queue, wake }
    }

    pub fn reconnected(&self, epoch: u64) {
        self.queue.borrow_mut().epoch = epoch;
    }

    pub fn push(&self, kind: Kind, data: String) {
        if data.is_empty() {
            return;
        }
        self.queue.borrow_mut().push(kind, data);
        let _ = self.wake.try_send(());
    }
}

async fn send(line: &Line, queue: &RefCell<Queue>, parts: Vec<Value>, kind: Kind) {
    queue.borrow_mut().cut = false;
    for (index, mut part) in parts.into_iter().enumerate() {
        let line = {
            let mut queue = queue.borrow_mut();
            if index > 0 && std::mem::take(&mut queue.cut) {
                part["data"] = json!("");
                part["plainWrite"] = json!("abort");
            }
            Line {
                epoch: queue.epoch,
                ..line.clone()
            }
        };
        if kind == Kind::Reply {
            part["reply"] = json!(true);
        }
        let last = part["plainWrite"] == "abort";
        if line.call(Ask::Write, part).await.is_err() || last {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    async fn an_interrupt_overtakes_a_paste(cx: &mut gpui::TestAppContext) {
        let (commands, sent) = async_channel::unbounded();
        let line = Line {
            commands,
            owner: 1,
            epoch: 1,
        };
        let writer = cx.update(|cx| Writer::new(line, "thread".into(), "term-1".into(), cx));
        writer.push(Kind::Pasted, "x".repeat(200_000));
        writer.push(Kind::Pasted, "later".into());
        let next = async || {
            let Ok((_, Command::Terminal(request))) = sent.recv().await else {
                panic!("a terminal write");
            };
            let _ = request.reply.try_send(Ok(Value::Null));
            request.input
        };
        cx.run_until_parked();
        writer.push(Kind::Typed, "\x03".into());
        writer.push(Kind::Typed, "l".into());
        writer.push(Kind::Typed, "s".into());
        assert_eq!(next().await["plainWrite"], "start");
        let abort = next().await;
        assert_eq!(
            (&abort["plainWrite"], &abort["data"]),
            (&json!("abort"), &json!(""))
        );
        assert_eq!(next().await["data"], "\x03");
        drop(writer);
        assert_eq!(next().await["data"], "ls");
    }
}
