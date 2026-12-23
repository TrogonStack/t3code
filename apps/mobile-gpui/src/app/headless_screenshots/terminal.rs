use super::*;
use crate::net::terminal::{Ask, Request};
use crate::terminal_session::Summary;
use async_channel::Sender;

const HISTORY: &str = "\x1b[1;32m~/weather-app\x1b[0m \x1b[34mfeat/remote-command-center\x1b[0m\r\n$ bun run test\r\n\r\n \x1b[32m✓\x1b[0m src/wind.test.ts \x1b[2m(12 tests)\x1b[0m\r\n \x1b[32m✓\x1b[0m src/forecast.test.ts \x1b[2m(31 tests)\x1b[0m\r\n \x1b[31m✗\x1b[0m src/home.test.tsx \x1b[2m(4 tests)\x1b[0m\r\n   \x1b[31mExpected 7 days, received 6\x1b[0m\r\n\r\n\x1b[41;97m FAIL \x1b[0m \x1b[33m1 failed\x1b[0m | \x1b[32m46 passed\x1b[0m\r\n\x1b[7m inverse \x1b[0m \x1b[4munderlined\x1b[0m \x1b[36mcyan\x1b[0m \x1b[35mmagenta\x1b[0m 日本 a line that is long enough to wrap to the next row\r\n$ ";

fn session(id: &str, label: &str, status: &str, busy: bool) -> Summary {
    Summary::read(&json!({
        "threadId": "done", "terminalId": id, "cwd": "/work/weather-app", "worktreePath": null,
        "status": status, "hasRunningSubprocess": busy, "label": label,
    }))
    .expect("summary")
}

impl Phone {
    fn listed(&mut self, sessions: Result<Vec<Summary>, String>) {
        self.apply(1, Update::Terminals(("done".into(), sessions)));
    }

    fn attached(&mut self) -> Sender<Result<Value, String>> {
        let Request { reply, input, .. } = self.call(|_, command| match command {
            Command::Terminal(request) if request.ask == Ask::Attach => Some(*request),
            _ => None,
        });
        assert!(input["cols"].as_u64().is_some_and(|cols| cols > 20));
        reply
    }

    fn streamed(&mut self, stream: &Sender<Result<Value, String>>, event: Value) {
        stream.try_send(Ok(event)).expect("terminal stream");
        self.drain();
    }

    fn chose(&mut self, id: &'static str) {
        self.with_window(|app, window, cx| app.choose_terminal(id, window, cx));
        self.settle();
    }
}

fn snapshot(status: &str) -> Value {
    json!({"type":"snapshot","snapshot":{
        "threadId":"done","terminalId":"term-1","cwd":"/work/weather-app","worktreePath":null,
        "status":status,"history":HISTORY,"sequence":1,"exitCode":null,
    }})
}

#[test]
fn thread_terminal() {
    capture(&[], |phone| {
        phone.short_thread();
        phone.detail(|_| {});
        phone.tap("thread-terminal");
        phone.shot("terminal--menu-empty");
        phone.tap("popup-dismiss");
        phone.listed(Ok(vec![
            session("term-1", "bun", "running", true),
            session("term-2", "Terminal 2", "running", false),
        ]));
        phone.tap("thread-terminal");
        phone.shot("terminal--menu");
        phone.tap("popup-dismiss");
        phone.chose("terminal-session:term-1");
        phone.drain();
        let stream = phone.attached();
        phone.streamed(&stream, snapshot("running"));
        phone.shot("terminal--session");
        phone.tap("terminal-options");
        phone.shot("terminal--options");
        phone.tap("popup-dismiss");
        phone.with(|app, cx| app.show_keyboard(true, cx));
        phone.tap("terminal-key-ctrl");
        phone.shot("terminal--keys");
        phone.with(|app, cx| app.show_keyboard(false, cx));
        phone.tap("terminal-attach");
        phone.shot("terminal--attach");
        phone.tap("terminal-line-4");
        phone.tap("terminal-line-1");
        phone.shot("terminal--attach-range");
        phone.tap("terminal-attach-lines");
        phone.settle();
        phone.shot("terminal--attached");
    });
}

#[test]
fn thread_terminal_states() {
    capture(&[], |phone| {
        phone.short_thread();
        phone.detail(|_| {});
        phone.chose("terminal-session:term-1");
        phone.drain();
        let stream = phone.attached();
        stream
            .try_send(Err("The shell could not start.".into()))
            .expect("terminal stream");
        phone.drain();
        phone.shot("terminal--failed");
        phone.apply(1, Update::Connecting);
        phone.drain();
        phone.shot("terminal--reconnecting");
        phone.apply(1, Update::Failed("The server did not answer.".into()));
        phone.drain();
        phone.shot("terminal--offline");
    });
}
