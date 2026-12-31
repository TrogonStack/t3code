//! Threads built from server items, so that folding, grouping and Markdown run as in the app.

use super::*;
use crate::{
    net::{
        feed::{Answer, Ask},
        media::Request,
        uploads::Picked,
    },
    thread::ThreadState,
};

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
    json!({"id":id,"ordinal":ordinal,"status":status,"startedAt":time(from),"completedAt":to.map(time),
        "providerInstanceId":"codex","modelSelection":{"instanceId":"codex","model":"gpt-5.5"}})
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
        self.agents(items, runs, vec![]);
    }

    fn agents(&mut self, items: Vec<Value>, runs: Vec<Value>, agents: Vec<Value>) {
        self.online(projects(), threads());
        self.phone_info();
        self.thread("done", "Design captures thread");
        let frame = json!({"kind":"snapshot","snapshotSequence":1,"projection":{"runs":runs,"subagents":agents,
            "visibleTurnItems":items.into_iter().map(|item| json!({"visibility":"local","item":item})).collect::<Vec<_>>()}});
        let mut state = ThreadState::default();
        crate::net::transcript::apply(&mut state, frame.clone());
        let media = crate::net::transcript::Media::read(&frame).expect("media");
        self.apply(1, Update::Media("done".into(), media));
        self.apply(1, Update::Transcript("done".into(), state.entries()));
    }

    fn phone_info(&mut self) {
        let model = |slug: &str, name: &str| {
            json!({"slug":slug,"name":name,"capabilities":{"optionDescriptors":[
            {"id":"effort","label":"Effort","type":"select","options":[{"id":"high","label":"High"}]}]}})
        };
        let provider = |id: &str, driver: &str, models: Value| {
            json!({"instanceId":id,"driver":driver,
            "enabled":true,"installed":true,"status":"ready","auth":{"status":"authenticated"},"models":models})
        };
        let info = crate::environment_settings::Info::decode(&json!({
            "environment":{"environmentId":"studio","label":"Studio",
                "capabilities":{"commandOutputStreaming":true}},
            "providers":[
                provider("codex", "codex", json!([model("gpt-5.5", "GPT-5.5"), model("gpt-5.5-mini", "GPT-5.5 mini")])),
                provider("claude", "claudeAgent", json!([model("claude-opus-5-5", "Opus 5.5")])),
            ]
        }));
        self.with(|app, _| app.environments[0].info = Some(Box::new(info)));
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

fn on(mut run: Value, instance: &str, model: &str) -> Value {
    run["providerInstanceId"] = instance.into();
    run["modelSelection"] = json!({"instanceId":instance,"model":model});
    run
}

#[test]
fn feed_dividers() {
    let pick = |instance: &str, model: &str| json!({"instanceId":instance,"model":model});
    let items = vec![
        item(
            "a",
            0,
            "user_message",
            json!({"text":"Start","messageId":"thread:import:0a9f:continue","linkedSender":{"environmentId":"mini"}}),
        ),
        item("a", 1, "assistant_message", json!({"text":"Started."})),
        item(
            "b",
            100,
            "user_message",
            json!({"text":"Continue with the other model",
            "modelSwitch":{"from":pick("codex","gpt-5.5"),"to":pick("codex","gpt-5.5-mini")}}),
        ),
        item(
            "b",
            101,
            "compaction",
            json!({"beforeTokenCount":128_000,"afterTokenCount":1_200}),
        ),
        item("b", 102, "assistant_message", json!({"text":"Continued."})),
        item(
            "c",
            200,
            "user_message",
            json!({"text":"Now ask Claude","freshContext":true}),
        ),
        item(
            "c",
            201,
            "handoff",
            json!({"fromModelSelections":[pick("codex","gpt-5.5"),pick("cursor","auto")],
            "toProviderInstanceId":"claude","toModel":"claude-opus-5-5"}),
        ),
        item("c", 202, "assistant_message", json!({"text":"Hello."})),
        item("c", 203, "compaction", json!({"status":"running"})),
    ];
    capture(&[], |phone| {
        phone.items(
            items.clone(),
            vec![
                on(run("a", 1, "completed", 0, Some(1)), "codex", "gpt-5.5"),
                on(
                    run("b", 2, "completed", 100, Some(102)),
                    "codex",
                    "gpt-5.5-mini",
                ),
                on(run("c", 3, "running", 200, None), "cursor", "auto"),
            ],
        );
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
        phone.shot("feed--dividers");
        phone.scroll(3000.);
        phone.shot("feed--dividers-top");
    });
}

impl Phone {
    /// Draws the feed until it asks for `count` pictures, and answers each with a plain scene.
    fn pictures(&mut self, count: usize) {
        for index in 0..count {
            self.draw();
            let (reply, name) = self.call(|_, command| match command {
                Command::Media(_, Request::Asset { asset, reply, .. }) => {
                    Some((reply, asset.name().to_owned()))
                }
                _ => None,
            });
            let path =
                std::env::temp_dir().join(format!("{}.png", crate::compose::new_id().unwrap()));
            let size = [(1280, 800), (800, 1000)][index % 2];
            image::RgbImage::from_fn(size.0, size.1, |x, y| {
                let shade = |value: u32, of: u32| (60 + value * 160 / of) as u8;
                image::Rgb([shade(x, size.0), shade(y, size.1), 180])
            })
            .save(&path)
            .unwrap();
            let size = std::fs::metadata(&path).unwrap().len();
            let picture = Picked {
                path,
                reference: None,
                name,
                mime: "image/png".into(),
                size,
                is_pasted_text: false,
            };
            reply.try_send(picture).unwrap();
            self.settle();
        }
    }
}

#[test]
fn feed_pictures() {
    let items = vec![
        item("a", 0, "user_message", json!({"text":"Check the screens"})),
        item(
            "a",
            1,
            "dynamic_tool",
            json!({"toolName":"Read","input":{"path":"/work/forecast-api/shots/light.png"}}),
        ),
        item(
            "a",
            2,
            "dynamic_tool",
            json!({"toolName":"view_image","viewedImagePath":"/work/forecast-api/shots/dark.png","input":{}}),
        ),
        item(
            "a",
            3,
            "dynamic_tool",
            json!({"toolName":"mcp__t3-code__t3_thread_read","input":{"threadId":"done"},
            "output":{"thread":{"threadId":"done","title":"Design captures"}}}),
        ),
        item(
            "a",
            4,
            "thread_created",
            json!({"title":"Started a thread","targetThreadId":"done"}),
        ),
        item(
            "a",
            5,
            "assistant_message",
            json!({"text":"Both screens match.\n\n![The dark screen](/work/forecast-api/shots/dark.png)\n\n![Lost](shots/lost.png)"}),
        ),
    ];
    capture(&[], |phone| {
        phone.items(items.clone(), vec![run("a", 1, "completed", 0, Some(5))]);
        phone.tap("fold-a");
        phone.pictures(3);
        phone.shot("feed--pictures-end");
        phone.scroll(3000.);
        phone.shot("feed--pictures");
        phone.tap("work-work-group:a-1");
        phone.tap("work-work-group:a-1");
        phone.scroll(3000.);
        phone.shot("feed--picture-open");
    });
}

fn worktree(phase: &str, script: &str, agent: &str, end: Option<i64>) -> Value {
    let done = |from: i64, to: i64| (time(from), time(to));
    let (fetch, checkout) = (done(0, 3), done(3, 21));
    json!({"threadId":"done","phase":phase,"startedAt":time(0),"endedAt":end.map(time),"sequence":3,"attemptId":"one",
        "setupScript":{"name":"Install packages"},"error":(phase == "failed").then_some("The setup script ended with code 1."),
        "stages":[
        {"id":"fetch","status":"done","startedAt":fetch.0,"endedAt":fetch.1,"detail":"origin/main","tail":[]},
        {"id":"checkout","status":"done","startedAt":checkout.0,"endedAt":checkout.1,"tail":[]},
        {"id":"submodules","status":"skipped","tail":[]},
        {"id":"setup-script","status":script,"startedAt":time(21),"endedAt":end.map(time),
            "tail":["$ pnpm install","Lockfile is up to date","Progress: resolved 1204, reused 1180"]},
        {"id":"agent","status":agent,"tail":[]}]})
}

impl Phone {
    fn setup(&mut self) -> async_channel::Sender<Answer> {
        self.call(|_, command| match command {
            Command::Feed(request) if matches!(request.ask, Ask::Setup { .. }) => {
                Some(request.reply)
            }
            _ => None,
        })
    }
}

#[test]
fn feed_worktree_setup() {
    let ask = || {
        item(
            "a",
            0,
            "user_message",
            json!({"text":"Add a chart to the forecast page"}),
        )
    };
    let prepared = |mut run: Value| {
        run["workspacePreparation"] = json!({"type":"worktree"});
        run
    };
    capture(&[], |phone| {
        let mut waiting = prepared(run("a", 1, "preparing", 0, None));
        waiting["startedAt"] = Value::Null;
        phone.items(vec![ask()], vec![waiting]);
        phone.shot("feed--setup-preparing");
        let setup = phone.setup();
        setup
            .try_send(Answer::Item(worktree(
                "running", "running", "pending", None,
            )))
            .unwrap();
        phone.settle();
        phone.shot("feed--setup-card");
        phone.tap("worktree-setup-details");
        phone.settle();
        phone.shot("feed--setup-details");
        phone.tap("cancel-worktree-setup");
        phone.settle();
        phone.call(|_, command| match command {
            Command::Feed(request) => matches!(request.ask, Ask::CancelSetup { .. }).then_some(()),
            _ => None,
        });
    });
    capture(&[], |phone| {
        let command = item(
            "a",
            2,
            "command_execution",
            json!({"input":"pnpm test","status":"running"}),
        );
        phone.items(
            vec![ask(), command],
            vec![prepared(run("a", 1, "preparing", 0, None))],
        );
        let setup = phone.setup();
        let run = prepared(run("a", 1, "running", 22, None));
        let frame = json!({"kind":"event","event":{"type":"run.updated","payload":run}});
        let media = crate::net::transcript::Media::read(&frame).unwrap();
        phone.with(|app, _| {
            app.environments[0]
                .rows
                .iter_mut()
                .for_each(|row| row.running = true)
        });
        phone.apply(1, Update::Media("done".into(), media));
        setup
            .try_send(Answer::Item(worktree("running", "running", "done", None)))
            .unwrap();
        phone.settle();
        phone.shot("feed--setup-chip");
        let mut ended = worktree("done", "failed", "done", Some(60));
        ended["sequence"] = 4.into();
        setup.try_send(Answer::Item(ended)).unwrap();
        phone.settle();
        phone.shot("feed--setup-summary");
        phone.tap("worktree-setup-summary");
        phone.settle();
        phone.shot("feed--setup-output");
    });
    capture(&[], |phone| {
        let failure = item(
            "a",
            4,
            "error",
            json!({"status":"failed","failure":{"code":"workspace_preparation_failed","message":"The branch is already checked out."}}),
        );
        phone.items(
            vec![ask(), failure],
            vec![prepared(run("a", 1, "failed", 0, Some(4)))],
        );
        phone.shot("feed--setup-retry");
        phone.tap("retry-preparation");
        phone.call(|_, command| match command {
            Command::Feed(request) => matches!(request.ask, Ask::Prepare { .. }).then_some(()),
            _ => None,
        });
    });
}

const PLAN: &str = "# Show the wind next to the temperature\n\n## Summary\n\nThe forecast page only shows the temperature. Add the wind so that both can be read together.\n\n1. Read `wind_speed` in `src/api/forecast.ts`.\n2. Draw a second line in the chart.\n\n- [ ] Cover the missing value\n- [x] Keep the units\n";

#[test]
fn feed_plan() {
    let items = vec![
        item(
            "a",
            0,
            "user_message",
            json!({"text":"Plan the wind chart"}),
        ),
        item("a", 2, "proposed_plan", json!({"markdown":PLAN})),
    ];
    capture(&[], |phone| {
        phone.items(items.clone(), vec![run("a", 1, "completed", 0, Some(3))]);
        phone.shot("feed--plan");
        phone.tap("copy-a-2");
        phone.with(|app, cx| {
            let Some(crate::app::feed::Row::Plan(item)) = app
                .work
                .rows
                .iter()
                .map(|shown| shown.row.clone())
                .find(|row| matches!(row, crate::app::feed::Row::Plan(_)))
            else {
                panic!("no plan row");
            };
            let window = cx.windows()[0];
            app.save_plan(&item, "docs/plan.md", window, cx);
        });
        phone.shot("feed--plan-saving");
        phone.call(|_, command| match command {
            Command::Feed(request) => match request.ask {
                Ask::Save { folder, path, text } => {
                    assert_eq!(folder, "/work/c");
                    assert_eq!(path, "docs/plan.md");
                    assert!(text.starts_with("# Show the wind"));
                    Some(())
                }
                _ => None,
            },
            _ => None,
        });
    });
}

#[test]
fn feed_command_output() {
    let items = vec![
        item("a", 0, "user_message", json!({"text":"Run the tests"})),
        item(
            "a",
            2,
            "command_execution",
            json!({"input":"vp test run --reporter verbose","status":"running","completedAt":null}),
        ),
    ];
    capture(&[], |phone| {
        phone.items(items.clone(), vec![run("a", 1, "running", 0, None)]);
        phone.with(|app, _| {
            app.environments[0]
                .rows
                .iter_mut()
                .for_each(|row| row.running = true);
            app.refresh_feed();
        });
        phone.tap("work-a-2");
        phone.shot("feed--output-loading");
        let output = phone.call(|_, command| match command {
            Command::Feed(request) => {
                matches!(request.ask, Ask::Output { .. }).then_some(request.reply)
            }
            _ => None,
        });
        let frame = |kind: &str, text: &str| {
            Answer::Item(
                json!({"kind":kind,"text":text,"truncated":kind == "replace","running":true}),
            )
        };
        output
            .try_send(frame("replace", "\u{1b}[1m\u{1b}[46m RUN \u{1b}[49m\u{1b}[22m \u{1b}[36mv4.0.1\u{1b}[39m\n\n  0 of 14 files\r"))
            .unwrap();
        for file in 1..=14 {
            output
                .try_send(frame("append", &format!("\u{1b}[2K\u{1b}[32m✓\u{1b}[39m src/chart/wind-{file}.test.ts \u{1b}[2m({file} tests)\u{1b}[22m\n  {file} of 14 files\r")))
                .unwrap();
        }
        output
            .try_send(frame("append", "\u{1b}[2K\u{1b}[41m\u{1b}[1m FAIL \u{1b}[22m\u{1b}[49m src/chart/axis.test.ts\n\u{1b}[31mAssertionError: expected 3 to be 4\u{1b}[39m\n"))
            .unwrap();
        phone.settle();
        phone.shot("feed--output");
        phone.tap("work-a-2");
        phone.settle();
        assert!(output.is_closed());
    });
}

#[test]
fn feed_agents() {
    let agent = |second: i64, title: &str, extra: Value| {
        let mut extra = extra;
        extra["title"] = title.into();
        extra["subagentId"] = format!("agent-{second}").into();
        item("a", second, "subagent", extra)
    };
    let known = |second: i64, instance: &str, model: Value, status: &str, more: Value| {
        let mut agent = json!({"id":format!("agent-{second}"),"providerInstanceId":instance,"model":model,
            "status":status,"startedAt":time(second),"completedAt":null});
        agent
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        agent
    };
    let items = vec![
        item("a", 0, "user_message", json!({"text":"Split the work"})),
        agent(
            2,
            "Port the chart",
            json!({"status":"running","completedAt":null,"driver":"codex"}),
        ),
        agent(3, "Check the units", json!({"driver":"claudeAgent"})),
        agent(4, "Read the docs", json!({"driver":"codex"})),
        item(
            "a",
            30,
            "assistant_message",
            json!({"text":"Two agents are done."}),
        ),
    ];
    let agents = vec![
        known(
            2,
            "codex",
            json!("gpt-5.5"),
            "running",
            json!({
            "modelSelection":{"instanceId":"codex","model":"gpt-5.5","options":[{"id":"effort","value":"high"}]},
            "progress":"Reading `src/chart/wind.ts`\n\nand its tests"}),
        ),
        known(
            3,
            "claude",
            json!("claude-opus-5-5"),
            "completed",
            json!({
            "completedAt":time(28),"result":"The units match in every file."}),
        ),
        known(
            4,
            "codex",
            Value::Null,
            "failed",
            json!({"completedAt":time(12),"result":"No network."}),
        ),
    ];
    capture(&[], |phone| {
        phone.agents(
            items.clone(),
            vec![on(run("a", 1, "running", 0, None), "codex", "gpt-5.5")],
            agents.clone(),
        );
        phone.tap("agents-a-2");
        phone.shot("feed--agents");
    });
}

const FOLDS: &str = "The fix is in place.\n\n<details>\n<summary>What changed</summary>\n\n- `src/chart/wind.ts` draws the second line\n- `src/api/forecast.ts` reads the wind\n\n<details>\n<summary>Older attempt</summary>\n\nThis one was **too slow**.\n\n</details>\n\n</details>\n\n<details open>\n\n```ts\nconst wind = read(row);\n```\n\n</details>\n\nI also saved the notes.\n\n::artifact-template{artifact_kind=\"slack\" display_name=\"Weekly note\" skill_directory=\"/skills/a\" skill_name=\"artifact-template-note\"}\n";

#[test]
fn feed_folds() {
    let items = vec![
        item("a", 0, "user_message", json!({"text":"Fix the chart"})),
        item("a", 2, "assistant_message", json!({"text":FOLDS})),
    ];
    capture(&[], |phone| {
        phone.items(
            items.clone(),
            vec![on(run("a", 1, "completed", 0, Some(3)), "codex", "gpt-5.5")],
        );
        phone.shot("feed--folds");
        phone.tap("details-a-2-22");
        phone.settle();
        phone.shot("feed--folds-open");
        phone.tap("use-artifact-template-note-a-2");
        phone.with(|app, cx| {
            assert!(
                app.input
                    .read(cx)
                    .text()
                    .ends_with("using this $artifact-template-note about…")
            );
        });
        phone.shot("feed--folds-template");
    });
}

const NOTED: &str = "Please fix this.\n<review_comment sectionId=\"working-tree\" sectionTitle=\"Working tree\" filePath=\"src/chart/wind.ts\" startIndex=\"3\" endIndex=\"4\" rangeLabel=\"+3 to +4\">\nRead the **gusts** from the hourly rows.\n```diff\n@@ -1,3 +1,4 @@\n const row = rows[0];\n-const wind = row.wind;\n+const wind = row.hourly.wind;\n+const gusts = row.hourly.gusts;\n draw(wind);\n```\n</review_comment>\nThen run the tests.";

#[test]
fn feed_links() {
    let reply = "[src/chart/wind.ts](/work/c/src/chart/wind.ts) reads the gusts now.";
    let items = vec![
        item("a", 0, "user_message", json!({"text":NOTED})),
        item("a", 2, "assistant_message", json!({"text":reply})),
    ];
    capture(&[], |phone| {
        phone.items(items.clone(), vec![run("a", 1, "completed", 0, Some(3))]);
        phone.shot("feed--review-note");
        let opened = (100..HEIGHT as i32 - 150).step_by(6).any(|y| {
            phone.cx.simulate_event(gpui::LongPressEvent {
                phase: gpui::TouchPhase::Started,
                start_position: point(px(60.), px(y as f32)),
                position: point(px(60.), px(y as f32)),
            });
            phone.with(|app, _| app.popup.is_some())
        });
        assert!(opened, "a held file link offers its menu");
        phone.settle();
        phone.shot("feed--link-menu");
    });
}

#[test]
fn feed_clips() {
    let files = json!([
        {"type":"file","id":"memo","name":"Field notes.m4a","mimeType":"audio/mp4","sizeBytes":412_000},
        {"type":"file","id":"clip","name":"Storm front.mov","mimeType":"video/quicktime","sizeBytes":8_400_000},
        {"type":"file","id":"report","name":"Report.pdf","mimeType":"application/pdf","sizeBytes":91_000},
        {"type":"hologram","id":"odd","name":"Model.holo","mimeType":"application/octet-stream","sizeBytes":12_000}
    ]);
    let reply = "The recording is ready.\n\n![Radar loop](/work/c/out/radar.mp4)\n\n![Wind noise](/work/c/out/wind.mp3)";
    let items = vec![
        item(
            "a",
            0,
            "user_message",
            json!({"text":"Use these","attachments":files}),
        ),
        item("a", 2, "assistant_message", json!({"text":reply})),
    ];
    capture(&[], |phone| {
        phone.items(items.clone(), vec![run("a", 1, "completed", 0, Some(3))]);
        phone.shot("feed--clips-end");
        phone.scroll(3000.);
        phone.shot("feed--clips");
        phone.tap("play-memo");
        phone.shot("feed--clip-loading");
        let reply = phone.call(|_, command| match command {
            Command::Media(_, Request::File(request))
                if request.record["attachmentId"] == "memo" =>
            {
                Some(request.reply)
            }
            _ => None,
        });
        let path = std::env::temp_dir().join(crate::compose::new_id().unwrap());
        std::fs::write(&path, b"sound").unwrap();
        reply
            .try_send(Picked {
                path,
                reference: None,
                name: "Field notes.m4a".into(),
                mime: "audio/mp4".into(),
                size: 5,
                is_pasted_text: false,
            })
            .unwrap();
        phone.settle();
        phone.shot("feed--clip-plays");
    });
}

#[test]
fn feed_logos() {
    let tool = |second: i64, name: &str, extra: Value| {
        let mut value = json!({"toolName":name,"input":{},"output":"ok"});
        for (key, field) in extra.as_object().unwrap() {
            value[key] = field.clone();
        }
        item("a", second, "dynamic_tool", value)
    };
    let square = |color: &str| {
        format!(
            "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='32' height='32'><rect width='32' height='32' rx='6' fill='{color}'/></svg>"
        )
    };
    let logo = |color: &str| json!({"_tag":"themed-logo","logoUrl":square(color)});
    let source =
        json!({"key":"mcp:linear","name":"Linear","kind":"integration","icon":logo("%235e6ad2")});
    let items = vec![
        item("a", 0, "user_message", json!({"text":"File the bug"})),
        tool(1, "mcp__linear__list_issues", json!({"toolSource":source})),
        tool(
            2,
            "mcp__linear__create_issue",
            json!({"toolSource":source,"status":"failed"}),
        ),
        tool(
            3,
            "open_app",
            json!({"toolIcon":{"_tag":"native-app","app":{"_tag":"display-name","displayName":"Notes"}}}),
        ),
        tool(
            4,
            "open_page",
            json!({"toolIcon":{"_tag":"website","pageUrl":"https://example.com/a"}}),
        ),
        item(
            "a",
            6,
            "assistant_message",
            json!({"text":"The bug is filed."}),
        ),
    ];
    capture(&[], |phone| {
        phone.items(items.clone(), vec![run("a", 1, "completed", 0, Some(6))]);
        phone.tap("fold-a");
        phone.tap("work-work-group:a-1");
        for color in [[94, 106, 210], [240, 190, 40], [30, 160, 90]] {
            phone.draw();
            let reply = phone.call(|_, command| match command {
                Command::Media(_, Request::Remote { reply, .. } | Request::Asset { reply, .. }) => {
                    Some(reply)
                }
                _ => None,
            });
            let path =
                std::env::temp_dir().join(format!("{}.png", crate::compose::new_id().unwrap()));
            image::RgbImage::from_pixel(32, 32, image::Rgb(color))
                .save(&path)
                .unwrap();
            let size = std::fs::metadata(&path).unwrap().len();
            reply
                .try_send(Picked {
                    path,
                    reference: None,
                    name: "image.png".into(),
                    mime: "image/png".into(),
                    size,
                    is_pasted_text: false,
                })
                .unwrap();
            phone.settle();
        }
        phone.shot("feed--logos");
    });
}

#[test]
fn feed_details() {
    let long = "The server keeps one connection for each phone.\n\n".repeat(12);
    let thought = |second: i64| {
        item(
            "a",
            second,
            "reasoning",
            json!({"text":"The server keeps one connection for each phone. I should check how it","textOmitted":true}),
        )
    };
    let items = vec![
        item(
            "a",
            0,
            "user_message",
            json!({"text":"Use $review on the feed and leave $other alone","scheduledTaskId":"nightly"}),
        ),
        thought(1),
        item(
            "a",
            3,
            "user_input_request",
            json!({"questions":[{"id":"q1","question":"Which screen looks wrong?"}],
                "questionAnswer":{"answers":{"q1":"This one"},"attachmentsByQuestionId":{"q1":[
                    {"id":"f1","type":"file","name":"notes.txt","mimeType":"text/plain","sizeBytes":900}]}}}),
        ),
        item(
            "a",
            4,
            "notification",
            json!({"source":{"kind":"status"},"summary":"Linear needs you to sign in",
                "providerThreadId":"p1","mcpSignIn":{"server":"linear"}}),
        ),
        item(
            "a",
            5,
            "assistant_message",
            json!({"text":"Read this first:\n\n```sh\nvp test run\n```"}),
        ),
        item(
            "b",
            8,
            "user_message",
            json!({"text":"Use $review on the feed and leave $other alone"}),
        ),
        item(
            "b",
            10,
            "error",
            json!({"status":"failed","failure":{"class":"usage_limit","message":"Limit",
                "resetAt":"2026-03-14T20:00:00Z"}}),
        ),
    ];
    capture(&[], |phone| {
        phone.items(
            items.clone(),
            vec![
                run("a", 1, "completed", 0, Some(5)),
                run("b", 2, "failed", 10, Some(11)),
            ],
        );
        phone.with(|app, cx| {
            let skills =
                json!({"skills":[{"name":"review","displayName":"Review code","path":"/s/a.md"}]});
            let skills = crate::provider_commands::Offer::read(&skills);
            if let Some(info) = &mut app.environments[0].info {
                let codex = info
                    .providers
                    .iter_mut()
                    .find(|own| own.instance == "codex");
                codex.expect("the codex account").offer = skills;
                info.dismissed_sign_ins = Some(vec![]);
            }
            app.refresh_feed();
            cx.notify();
        });
        let tasks = phone.call(|_, command| match command {
            Command::Feed(request) if matches!(request.ask, Ask::Tasks) => Some(request.reply),
            _ => None,
        });
        tasks
            .try_send(Answer::Item(
                json!({"tasks":[{"id":"nightly","title":"Nightly review"}]}),
            ))
            .unwrap();
        phone.settle();
        phone.tap("fold-a");
        phone.shot("feed--details");
        phone.tap("work-work-group:a-1");
        phone.shot("feed--thought-loading");
        let reply = phone.call(|_, command| match command {
            Command::Media(_, Request::Item { item, reply, .. }) if item == "a-1" => Some(reply),
            _ => None,
        });
        let full = item("a", 1, "reasoning", json!({"text":long}));
        reply
            .try_send(Ok(crate::net::activity::Activity::read(&full).map(Box::new)))
            .unwrap();
        phone.settle();
        phone.shot("feed--thought");
        phone.tap("work-work-group:a-1");
        phone.tap("work-a-3");
        phone.shot("feed--answer-files");
        phone.tap("work-a-4");
        phone.shot("feed--sign-in");
    });
}

#[test]
fn feed_workflow() {
    let script = "export const meta = {\n  name: 'audit-docs',\n  description: 'Audit the docs',\n  phases: [{ title: 'Find' }, { title: 'Verify' }],\n}\n\nconst AREAS = ['server', 'web', 'mobile']\nphase('Find')\nconst found = await parallel(\n  AREAS.map((area) => () =>\n    agent(`Find stale pages about ${area}`, { label: area, phase: 'Find' }),\n  ),\n)\nreturn found.filter(Boolean)";
    let agent = |index: i64, label: &str, state: &str, phase: Option<i64>| {
        json!({"index":index,"label":label,"state":state,"phaseIndex":phase,"model":"claude-opus-5-5",
            "effort":"high","childThreadId":format!("child-{index}"),"result":"Two pages are stale."})
    };
    let coordinator = json!({"id":"w","status":"running","title":"Audit the docs","driver":"claudeAgent",
        "providerInstanceId":"claude","workflow":{"name":"audit-docs",
            "phases":[{"index":0,"title":"Find"},{"index":1,"title":"Verify"}],
            "agents":[agent(0, "server", "completed", Some(0)), agent(1, "web", "failed", Some(0)),
                agent(2, "mobile", "running", Some(0)), agent(3, "verify: server", "queued", Some(1)),
                agent(4, "Loose agent", "completed", None)]}});
    capture(&[], |phone| {
        phone.items(
            vec![
                item(
                    "a",
                    0,
                    "user_message",
                    json!({"text":script,"workflowScript":true}),
                ),
                item(
                    "a",
                    4,
                    "assistant_message",
                    json!({"text":"The audit is running."}),
                ),
            ],
            vec![run("a", 1, "running", 0, None)],
        );
        phone.with(|app, cx| {
            app.media.parent = Some("parent".into());
            app.refresh_feed();
            app.follow_setup(cx);
            cx.notify();
        });
        phone.settle();
        phone.shot("feed--workflow-waiting");
        let parent = phone.call(|_, command| match command {
            Command::Feed(request) if matches!(request.ask, Ask::Workflow { .. }) => {
                Some(request.reply)
            }
            _ => None,
        });
        parent.try_send(Answer::Item(coordinator.clone())).unwrap();
        phone.settle();
        phone.shot("feed--workflow");
        phone.tap("workflow-script");
        phone.shot("feed--workflow-script");
    });
}
