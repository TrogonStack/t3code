//! Threads built from server items, so that folding, grouping and Markdown run as in the app.

use super::*;
use crate::thread::ThreadState;

const RELEASE: &str = include_str!("release.md");
const START: i64 = 1_773_501_480_000;

fn time(second: i64) -> String {
    let at = START / 1_000 + second;
    format!(
        "2026-03-14T{:02}:{:02}:{:02}Z",
        at / 3_600 % 24,
        at / 60 % 60,
        at % 60
    )
}

pub(super) fn run(id: &str, ordinal: i64, status: &str, from: i64, to: Option<i64>) -> Value {
    json!({"id":id,"ordinal":ordinal,"status":status,"startedAt":time(from),"completedAt":to.map(time)})
}

pub(super) fn item(run: &str, second: i64, kind: &str, extra: Value) -> Value {
    let mut item = json!({"id":format!("{run}-{second}"),"type":kind,"runId":run,"status":"completed",
        "ordinal":second,"startedAt":time(second),"completedAt":time(second),"updatedAt":time(second)});
    if let (Some(item), Value::Object(extra)) = (item.as_object_mut(), extra) {
        item.extend(extra);
    }
    item
}

fn release(run: &str, from: i64) -> Vec<Value> {
    vec![
        item(
            run,
            from,
            "user_message",
            json!({"text":"Show every kind of block"}),
        ),
        item(
            run,
            from + 1,
            "reasoning",
            json!({"text":"I will summarise the release."}),
        ),
        item(
            run,
            from + 2,
            "dynamic_tool",
            json!({"toolName":"Read","input":{"path":"/tmp/gpui-parity/project/package.json"}}),
        ),
        item(
            run,
            from + 3,
            "file_search",
            json!({"pattern":"clamp","title":"Searched clamp","results":[{"fileName":"src/math.ts","line":12,"preview":"export function clamp("}]}),
        ),
        item(
            run,
            from + 4,
            "command_execution",
            json!({"input":"vp test run","output":"12 passed","exitCode":0}),
        ),
        item(run, from + 5, "assistant_message", json!({"text":RELEASE})),
    ]
}

impl Phone {
    pub(super) fn items(&mut self, items: Vec<Value>, runs: Vec<Value>) {
        self.online(projects(), threads());
        self.thread("done", "Design captures thread");
        let frame = json!({"kind":"snapshot","snapshotSequence":1,"projection":{"runs":runs,
            "visibleTurnItems":items.into_iter().map(|item| json!({"visibility":"local","item":item})).collect::<Vec<_>>()}});
        let mut state = ThreadState::default();
        crate::net::transcript::apply(&mut state, frame.clone());
        let media = crate::net::transcript::Media::read(&frame).expect("media");
        self.apply(1, Update::Media("done".into(), media));
        self.apply(1, Update::Transcript("done".into(), state.entries()));
    }
}

#[test]
fn feed_release() {
    capture(&[], |phone| {
        phone.items(release("a", 0), vec![run("a", 1, "completed", 0, Some(5))]);
        phone.shot("feed--end");
        phone.scroll(3000.);
        phone.shot("feed--folded");
        phone.tap("fold-a");
        phone.scroll(3000.);
        phone.shot("feed--unfolded");
        phone.tap("work-work-group:a-1");
        phone.scroll(3000.);
        phone.shot("feed--group");
        phone.tap("work-a-4");
        phone.scroll(3000.);
        phone.shot("feed--command");
    });
}

#[test]
fn feed_states() {
    let mut items = vec![
        item(
            "a",
            0,
            "user_message",
            json!({"text":"Which database should we use?"}),
        ),
        item(
            "a",
            1,
            "user_input_request",
            json!({"questions":[
            {"id":"q1","header":"Database","question":"Which database should the project use?","options":[{"label":"SQLite","value":"sqlite"}]},
            {"id":"q2","header":"Features","question":"Which features do you want?","options":[]}],
            "questionAnswer":{"answers":{"q1":"sqlite","q2":["Search","Sync"]}}}),
        ),
        item("a", 2, "assistant_message", json!({"text":"All set."})),
        item("b", 100, "user_message", json!({"text":"Fail now"})),
        item(
            "b",
            101,
            "dynamic_tool",
            json!({"toolName":"Read","input":{"path":"/tmp/a.json"}}),
        ),
        item(
            "b",
            102,
            "error",
            json!({"status":"failed","failure":{"class":"provider_error","message":"The provider closed the connection before it answered."}}),
        ),
        item("c", 200, "user_message", json!({"text":"Run it again"})),
        item(
            "c",
            201,
            "dynamic_tool",
            json!({"toolName":"Read","input":{"path":"/tmp/a.json"}}),
        ),
        item(
            "c",
            202,
            "assistant_message",
            json!({"text":"Working on it."}),
        ),
        item(
            "c",
            203,
            "user_message",
            json!({"text":"Use metric units","inputIntent":"steer"}),
        ),
        item(
            "c",
            204,
            "command_execution",
            json!({"input":"sleep 30","status":"running"}),
        ),
    ];
    let runs = |last: Value| {
        vec![
            run("a", 1, "completed", 0, Some(2)),
            run("b", 2, "failed", 100, Some(102)),
            last,
        ]
    };
    capture(&[], |phone| {
        phone.items(items.clone(), runs(run("c", 3, "running", 200, None)));
        phone.apply(
            1,
            Update::Queue(
                "done".into(),
                Arc::new(queue_wire::State {
                    active: Some("c".into()),
                    started_at: Some(time(200)),
                    ..Default::default()
                }),
            ),
        );
        phone.shot("feed--running");
        phone.tap("work-a-1");
        phone.shot("feed--question-open");
    });
    items.truncate(6);
    capture(&[], |phone| {
        let mut runs = runs(Value::Null);
        runs.pop();
        phone.items(items.clone(), runs);
        phone.shot("feed--error");
    });
}
