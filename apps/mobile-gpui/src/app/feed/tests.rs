use super::*;
use crate::net::transcript::Media;
use serde_json::{Value, json};

const BASE: i64 = 1_773_500_000_000;

fn at(second: i64) -> String {
    let time = second + 30;
    format!("2026-03-14T15:{:02}:{:02}Z", time / 60, time % 60)
}

fn work(id: &str, kind: &str, extra: Value) -> Value {
    let mut item = json!({"id":id,"type":kind,"status":"completed"});
    if let (Some(item), Value::Object(extra)) = (item.as_object_mut(), extra) {
        item.extend(extra);
    }
    item
}

fn read(id: &str) -> Value {
    work(
        id,
        "dynamic_tool",
        json!({"toolName":"Read","input":{"file_path":"/a.rs"}}),
    )
}

fn run(id: &str, command: &str) -> Value {
    work(id, "command_execution", json!({"input":command}))
}

fn user(id: &str) -> Value {
    work(id, "user_message", json!({}))
}

fn reply(id: &str) -> Value {
    work(id, "assistant_message", json!({}))
}

fn with(mut item: Value, key: &str, value: impl Into<Value>) -> Value {
    item[key] = value.into();
    item
}

struct Case {
    items: Vec<Value>,
    run: Option<(&'static str, &'static str)>,
    tools: Tools,
    open: &'static [&'static str],
}

impl Default for Case {
    fn default() -> Self {
        Self {
            items: vec![],
            run: None,
            tools: Tools::All,
            open: &[],
        }
    }
}

/// Every row as "id | what it says", one second between two items.
fn rows(case: Case) -> Vec<String> {
    let mut entries = Vec::new();
    let mut extras = HashMap::new();
    for (second, mut item) in case.items.into_iter().enumerate() {
        if let Some((run, _)) = case.run {
            item["runId"] = run.into();
        }
        for key in ["startedAt", "completedAt", "updatedAt"] {
            item[key] = at(second as i64).into();
        }
        let id = item["id"].as_str().unwrap().to_owned();
        entries.push(Entry {
            id: id.clone(),
            kind: match item["type"].as_str().unwrap() {
                "user_message" => Kind::User,
                "assistant_message" => Kind::Assistant,
                _ => Kind::Work,
            },
            text: id.into(),
        });
        let event = json!({"kind":"event","event":{"type":"turn-item.updated","payload":item}});
        extras.extend(Media::read(&event).unwrap().changes);
    }
    let runs: HashMap<_, _> = case
        .run
        .map(|(id, status)| {
            let done = status != "running";
            (
                id.to_owned(),
                Run {
                    id: id.into(),
                    ordinal: 1,
                    status: status.into(),
                    started_ms: Some(BASE),
                    completed_ms: done.then_some(BASE + 4_700),
                    ..Default::default()
                },
            )
        })
        .into_iter()
        .collect();
    let since = runs.values().any(Run::unsettled).then_some(BASE);
    present(&Source {
        entries: &entries,
        extras: &extras,
        runs: &runs,
        agents: &HashMap::new(),
        providers: &[],
        tools: case.tools,
        open: &case.open.iter().map(|id| (*id).to_owned()).collect(),
        since,
        say: &str::to_owned,
        count: &|text, n| text.replace("{count}", &n.to_string()),
    })
    .into_iter()
    .map(|shown| {
        let says = match shown.row {
            Row::User { .. } => "user".into(),
            Row::Reply { footer } => if footer { "reply+footer" } else { "reply" }.into(),
            Row::Fold { since: Some(_), .. } => "working".into(),
            Row::Fold { label, .. } | Row::Group { label, .. } | Row::Step { label, .. } => label,
            Row::Details(items) => format!("{} details", items.len()),
            Row::Thinking(label) => label,
            Row::Mark(mark) => match mark {
                Mark::Switch(label) | Mark::Compaction { label, .. } => label,
                Mark::Fresh => "new session".into(),
                Mark::Moved(from) => format!("moved from {from:?}"),
                Mark::Handoff { .. } => "handoff".into(),
            },
            Row::Question(item) | Row::Notice(item) | Row::Plan(item) => {
                item.activity.label.clone()
            }
            Row::Agents(items) => format!("{} agents", items.len()),
            Row::Sent => "sent".into(),
            Row::Setup(_) => "setup".into(),
            Row::Render => "render".into(),
            Row::App(ref app) => format!("app {}", app.server),
            Row::Images(images) => images
                .iter()
                .map(|(path, pending)| format!("{path}{}", if *pending { "…" } else { "" }))
                .collect::<Vec<_>>()
                .join(", "),
        };
        format!("{} | {says}", shown.entry.id)
    })
    .collect()
}

#[test]
fn a_compact_command_becomes_the_line_of_its_compaction() {
    let command = |id| {
        let item = work(id, "user_message", json!({"idleCompaction":"onReturn"}));
        with(item, "id", COMPACT)
    };
    let compacted = json!({"id":"c","type":"compaction","status":"completed",
        "beforeTokenCount":128_000,"afterTokenCount":1200});
    assert_eq!(
        rows(Case {
            items: vec![command("u"), compacted],
            run: Some(("run", "completed")),
            ..Default::default()
        }),
        ["c | Context compacted before sending 128K → 1.20K tokens"]
    );
    assert_eq!(
        rows(Case {
            items: vec![command("u")],
            run: Some(("run", "running")),
            ..Default::default()
        }),
        ["/compact | Compacting…"]
    );
    let arrived = work(
        "m",
        "user_message",
        json!({"freshContext":true,
        "messageId":"thread:import:0a9f:continue","linkedSender":{"environmentId":"mini"}}),
    );
    assert_eq!(
        rows(Case {
            items: vec![arrived],
            ..Default::default()
        }),
        ["fresh:m | new session", "m | moved from Some(\"mini\")"]
    );
}

#[test]
fn a_finished_turn_folds_its_work_and_keeps_its_answer() {
    let items = || vec![user("u"), read("r"), run("c", "vp test"), reply("a")];
    let error = json!({"failure":{"message":"No"},"status":"failed"});
    for (name, case, expected) in [
        (
            "folded",
            Case {
                items: items(),
                run: Some(("t", "completed")),
                ..Default::default()
            },
            vec![
                "u | user",
                "run-fold:t | Worked for 4.7s",
                "a | reply+footer",
            ],
        ),
        (
            "open",
            Case {
                items: items(),
                run: Some(("t", "completed")),
                open: &["t", "work-group:r"],
                ..Default::default()
            },
            vec![
                "u | user",
                "run-fold:t | Worked for 4.7s",
                "work-toggle:work-group:r | Read 1 files and ran 1 commands",
                "work-details:work-group:r | 2 details",
                "a | reply+footer",
            ],
        ),
        (
            "stopped",
            Case {
                items: items(),
                run: Some(("t", "interrupted")),
                ..Default::default()
            },
            vec![
                "u | user",
                "run-fold:t | You stopped after 4.7s",
                "a | reply+footer",
            ],
        ),
        (
            "without a run",
            Case {
                items: items(),
                ..Default::default()
            },
            vec![
                "u | user",
                "run-fold:runless:u | Worked for 3s",
                "a | reply",
            ],
        ),
        (
            "nothing to fold",
            Case {
                items: vec![user("u"), reply("a")],
                run: Some(("t", "completed")),
                ..Default::default()
            },
            vec!["u | user", "a | reply+footer"],
        ),
        (
            "steered",
            Case {
                items: vec![
                    user("u"),
                    read("r"),
                    with(user("s"), "inputIntent", "steer"),
                    run("c", "ls"),
                    reply("a"),
                ],
                run: Some(("t", "completed")),
                ..Default::default()
            },
            vec![
                "u | user",
                "run-fold:t | Worked for 4.7s",
                "s | user",
                "run-fold:t:steer:s | Continued for 2s",
                "a | reply+footer",
            ],
        ),
        (
            "failed",
            Case {
                items: vec![user("u"), read("r"), work("e", "error", error)],
                run: Some(("t", "failed")),
                ..Default::default()
            },
            vec![
                "u | user",
                "run-fold:t | Worked for 4.7s",
                "e | Provider error",
            ],
        ),
    ] {
        assert_eq!(rows(case), expected, "{name}");
    }
}

#[test]
fn a_running_turn_folds_nothing() {
    let running = |item| with(item, "status", "running");
    for (name, items, expected) in [
        (
            "between steps",
            vec![user("u"), read("r"), reply("a")],
            vec![
                "u | user",
                "run-fold:t | working",
                "work-toggle:work-group:r | Read /a.rs",
                "a | reply",
                "live-activity-row | Thinking",
            ],
        ),
        (
            "in a step",
            vec![user("u"), read("r"), running(run("c", "vp test"))],
            vec![
                "u | user",
                "run-fold:t | working",
                "live-activity-row | Running vp",
            ],
        ),
        (
            "before the first step",
            vec![user("u")],
            vec![
                "u | user",
                "run-fold:t | working",
                "live-activity-row | Thinking",
            ],
        ),
    ] {
        let case = Case {
            items,
            run: Some(("t", "running")),
            ..Default::default()
        };
        assert_eq!(rows(case), expected, "{name}");
    }
}

#[test]
fn hidden_tools_keep_what_the_user_must_see() {
    let items = || {
        vec![
            user("u"),
            with(reply("step"), "phase", "commentary"),
            read("ok"),
            with(run("bad", "ls"), "status", "failed"),
            with(reply("a"), "phase", "final_answer"),
        ]
    };
    let folded = "run-fold:t | Worked for 4.7s";
    for (tools, expected) in [
        (
            Tools::Failed,
            vec![
                "u | user",
                folded,
                "step | reply",
                "work-toggle:work-group:bad | ls",
                "a | reply+footer",
            ],
        ),
        (
            Tools::Hidden,
            vec!["u | user", folded, "step | reply", "a | reply+footer"],
        ),
        (Tools::Zen, vec!["u | user", "a | reply+footer"]),
    ] {
        let case = Case {
            items: items(),
            run: Some(("t", "completed")),
            tools,
            open: &["t"],
        };
        assert_eq!(rows(case), expected);
    }
}

#[test]
fn durations_read_like_the_original() {
    for (ms, text) in [
        (0, "1ms"),
        (999, "999ms"),
        (3_000, "3s"),
        (4_700, "4.7s"),
        (12_400, "12s"),
        (125_000, "2m 5s"),
        (3_600_000, "1h"),
    ] {
        assert_eq!(duration(ms), text);
    }
}

#[test]
fn viewed_pictures_follow_their_group_once_each() {
    let picture = |id, path: &str| with(read(id), "viewedImagePath", path);
    assert_eq!(
        rows(Case {
            items: vec![
                user("u"),
                picture("a", "/shot.png"),
                picture("b", "/shot.png"),
                with(picture("c", "/lost.png"), "status", "failed"),
                with(picture("d", "/next.png"), "status", "running"),
                read("e"),
            ],
            run: Some(("r", "running")),
            ..Case::default()
        })
        .last()
        .unwrap(),
        "viewed-images:a | /shot.png, /next.png…"
    );
}
