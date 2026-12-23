//! Threads on other machines, and the sheets that move or share any thread from its row.

use super::*;
use crate::app::thread_panels::RowSheet;
use crate::net::{
    notices::*,
    thread_calls::{Answer, Failure, Method},
};

type Stream = async_channel::Sender<Answer>;

fn row(id: &str, second: i64, kind: &str, extra: Value) -> Value {
    let item = super::feed::item(id, second, kind, extra);
    json!({"sourceThreadId":"far","sourceItemId":item["id"],"visibility":"local","item":item})
}

fn snapshot(earlier: bool, rows: Vec<Value>) -> Value {
    json!({"kind":"snapshot","snapshotSequence":4,"historyCursor":earlier.then_some("before"),
        "hasMoreHistory":earlier,"projection":{"thread":{"title":"Port the cache to the build machine"},
        "runs":[super::feed::run("r", 1, "running", 0, None)],"visibleTurnItems":rows}})
}

fn rows() -> Vec<Value> {
    vec![
        row(
            "r",
            0,
            "user_message",
            json!({"text":"Run the cache tests on the build machine and tell me what fails."}),
        ),
        row(
            "r",
            1,
            "assistant_message",
            json!({"text":"I run the suite first, then read the **failing** test in `cache_test.rs`."}),
        ),
        row(
            "r",
            2,
            "command_execution",
            json!({"input":"cargo test --locked cache","output":"running 12 tests\ntest cache::expires ... FAILED\ntest result: FAILED. 11 passed; 1 failed","exitCode":101,"status":"failed"}),
        ),
        row(
            "r",
            3,
            "dynamic_tool",
            json!({"toolName":"Read","input":{"path":"/work/forecast-api/src/cache.rs"}}),
        ),
        row(
            "r",
            4,
            "assistant_message",
            json!({"text":"One test fails:\n\n- `cache::expires` compares seconds with milliseconds.\n\nI will fix the unit in the test helper."}),
        ),
    ]
}

impl Phone {
    /// Every feature that moves, shares or forks a thread is on.
    fn reaching(&mut self) {
        let mut config = config();
        for name in [
            "threadWorkspaceMoves",
            "threadProjectFromScratch",
            "sideChats",
            "commandOutputStreaming",
        ] {
            config["environment"]["capabilities"][name] = json!(true);
        }
        config["settings"]["linkedEnvironmentsEnabled"] = json!(true);
        config["settings"]["guestSharingEnabled"] = json!(true);
        self.apply(
            1,
            Update::Models(
                crate::compose::models(&config),
                Some(Box::new(Info::decode(&config))),
            ),
        );
        self.settle();
    }

    fn stream(&mut self, method: Method) -> Stream {
        self.call(|_, command| match command {
            Command::ThreadCall(request) if request.method == method => Some(request.reply),
            _ => None,
        })
    }

    fn says(&mut self, stream: &Stream, answer: Answer) {
        stream.try_send(answer).expect("answer");
        self.settle();
    }

    fn row_sheet(&mut self, thread: &str, sheet: RowSheet) {
        self.with_window(|app, window, cx| {
            app.open_row_sheet((1, thread.into()), sheet, window, cx)
        });
        self.settle();
    }

    fn far(&mut self) -> Stream {
        self.short_thread();
        self.reaching();
        self.notices(State {
            tasks: vec![Task {
                id: "t".into(),
                kind: TaskKind::Subagent,
                label: Some("Port the cache".into()),
                command: None,
                awaited: true,
                child: Some(ChildTarget {
                    environment: Some("build".into()),
                    thread: "far".into(),
                }),
                output: None,
                evidence: None,
            }],
            ..State::default()
        });
        self.answer(
            Method::LinkNames,
            json!({"links":[{"environmentId":"build","label":"Build Mac"}]}),
        );
        self.with_window(|app, window, cx| {
            app.open_far(
                ("build".into(), "far".into()),
                "Port the cache".into(),
                window,
                cx,
            );
        });
        self.settle();
        self.stream(Method::LinkedThread)
    }
}

#[test]
fn linked_thread() {
    capture(&[], |phone| {
        let stream = phone.far();
        phone.shot("linked--reading");
        phone.says(&stream, Ok(snapshot(true, rows())));
        phone.shot("linked--messages");
        phone.tap("linked-work-r-2");
        phone.shot("linked--output");
        phone.tap("linked-connect");
        phone.shot("linked--connecting");
        phone.answer(
            Method::PairClient,
            json!({"label":"Build Mac","urls":["https://build.example.test"],"credential":"not-a-real-code"}),
        );
        let reach = phone.stream(Method::Reach);
        phone.says(&reach, Err(Failure::default()));
        phone.shot("linked--unreachable");
    });
    capture(&[], |phone| {
        let stream = phone.far();
        phone.says(&stream, Ok(snapshot(true, rows()[..2].to_vec())));
        phone.shot("linked--earlier");
        phone.tap("linked-earlier");
        phone.shot("linked--earlier-loading");
        let page = phone.stream(Method::LinkedHistory);
        phone.says(&page, Err(Failure::default()));
        phone.shot("linked--earlier-failed");
    });
    capture(&[], |phone| {
        let stream = phone.far();
        phone.says(&stream, Ok(snapshot(false, vec![])));
        phone.shot("linked--empty");
    });
    let refused = |reason: &str| Failure {
        tag: Some("PeerLinkThreadReadError".into()),
        message: "The machine did not answer in time.".into(),
        reason: Some(reason.into()),
        label: Some("Build Mac".into()),
    };
    capture(&[], |phone| {
        let stream = phone.far();
        phone.says(&stream, Err(refused("unreachable")));
        phone.shot("linked--failure-retry");
    });
    capture(&[], |phone| {
        let stream = phone.far();
        phone.says(&stream, Err(refused("disabled")));
        phone.shot("linked--failure");
    });
}

#[test]
fn row_sheets() {
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.reaching();
        let offered = |app: &App, id: &str| -> Vec<(String, bool)> {
            let items = app.row_items(1, id).into_iter();
            items.map(|item| (item.id, item.disabled)).collect()
        };
        phone.with(|app, _| {
            assert_eq!(
                offered(app, "done"),
                [("move".into(), false), ("hand-off".into(), false)]
            );
            // A run holds the folder of this one.
            assert_eq!(
                offered(app, "working"),
                [("move".into(), true), ("hand-off".into(), false)]
            );
            app.environments[0].access.operate = false;
            assert_eq!(offered(app, "done"), [("guest".into(), false)]);
            app.environments[0].access.operate = true;
        });
        phone.long_press("thread-1-done");
        phone.shot("row--menu");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.reaching();
        phone.row_sheet("done", RowSheet::Project);
        phone.shot("row--project");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.reaching();
        phone.row_sheet("done", RowSheet::Handoff);
        let options = phone.stream(Method::HandoffOptions);
        phone.says(&options, Ok(super::panels::options()));
        phone.shot("row--handoff");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.reaching();
        phone.row_sheet("done", RowSheet::Guest);
        phone.shot("row--guest-reading");
        let feed = phone.stream(Method::Thread);
        phone.says(
            &feed,
            Ok(json!({"kind":"snapshot","snapshotSequence":1,"projection":{"thread":{}}})),
        );
        phone.shot("row--guest");
        phone.tap("create-guest-link");
        let made = phone.stream(Method::GuestShare);
        phone.says(
            &made,
            Ok(json!({"url":"https://app.t3.codes/guest/example","share":{
                "id":"g","guestName":null,"expiresAt":"2099-01-01T00:00:00.000Z","messages":[]}})),
        );
        phone.shot("row--guest-link");
        phone.tap("copy-guest-link");
        phone.shot("row--guest-copied");
    });
}

#[test]
fn side_chat_commands() {
    capture(&[], |phone| {
        phone.short_thread();
        phone.reaching();
        phone.tap("message-input");
        phone.type_text("/");
        phone.shot("side--commands");
    });
}
