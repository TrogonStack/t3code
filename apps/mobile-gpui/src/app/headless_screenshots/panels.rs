//! The banners, request cards and sheets around the composer.

use super::feed::{item, run};
use super::*;
use crate::net::{notices::*, thread_calls::Method};
use crate::shell_model::{
    ThreadRow,
    open_thread::{Ask, Child, SideChat},
};

impl Phone {
    fn asked(&mut self, kind: &str, mut extra: Value) {
        extra["threadId"] = json!("done");
        self.items(
            vec![
                item("a", 0, "user_message", json!({"text":"Finish the release"})),
                item(
                    "a",
                    1,
                    "assistant_message",
                    json!({"text":"I need one thing from you."}),
                ),
                item("a", 2, kind, extra),
            ],
            vec![run("a", 1, "running", 0, None)],
        );
        self.configured();
    }

    /// Turns on the features these cards depend on.
    fn configured(&mut self) {
        let mut config = config();
        config["environment"]["capabilities"]["threadWorkspaceMoves"] = json!(true);
        config["environment"]["capabilities"]["threadStop"] = json!(true);
        config["environment"]["capabilities"]["freshContext"] = json!(true);
        config["environment"]["capabilities"]["commandOutputStreaming"] = json!(true);
        config["settings"]["linkedEnvironmentsEnabled"] = json!(true);
        config["settings"]["addProjectBaseDirectory"] = json!("~/projects");
        config["secretRequestReferences"] = json!(true);
        config["settings"]["secretProviders"] = json!({"op":{"kind":"one_password",
            "label":"1Password","config":{"account":"example.1password.com"}}});
        config["providers"][0]["usageLimits"] = json!({"checkedAt":ago(3),"windows":[
            {"kind":"session","id":"session","label":"Session","usedPercent":82,"windowDurationMins":300,"resetsAt":"2026-03-14T17:10:00.000Z"},
            {"kind":"weekly","id":"weekly","label":"Weekly","usedPercent":35,"windowDurationMins":10080,"resetsAt":"2026-03-18T09:00:00.000Z"}]});
        self.apply(
            1,
            Update::Models(
                crate::compose::models(&config),
                Some(Box::new(Info::decode(&config))),
            ),
        );
    }

    pub(super) fn notices(&mut self, state: State) {
        let row = ThreadRow {
            id: "done".into(),
            provider: "codex".into(),
            ..state.row.clone()
        };
        let state = State {
            known: true,
            started: true,
            latest_run: Some("a".into()),
            row,
            ..state
        };
        self.apply(1, Update::Notices("done".into(), Arc::new(state)));
        self.settle();
    }

    fn noticed(&mut self, state: State) {
        self.short_thread();
        self.configured();
        self.notices(state);
    }

    fn opened(&mut self, open: impl FnOnce(&mut App, &mut Window, &mut Context<App>)) {
        let view = self.view.clone();
        self.cx
            .update(|window, cx| view.update(cx, |app, cx| open(app, window, cx)));
        self.settle();
    }

    pub(super) fn answer(&mut self, method: Method, value: Value) {
        let request = self.call(|_, command| match command {
            Command::ThreadCall(request) if request.method == method => Some(request),
            _ => None,
        });
        request.reply.try_send(Ok(value)).expect("answer");
        self.settle();
    }
}

fn child(id: &str, title: &str, side: bool, approval: bool) -> Child {
    Child {
        id: id.into(),
        title: title.into(),
        side,
        approval,
    }
}

#[test]
fn panel_requests() {
    capture(&[], |phone| {
        phone.asked(
            "secret_request",
            json!({"label":"Deploy key","reason":"The release script signs the build with this key.",
                "url":"https://example.com/keys","placeholder":"sk-","secretStatus":"pending"}),
        );
        phone.shot("panel--secret");
        phone.tap("secret-value");
        phone.type_text("not-a-real-key");
        phone.shot("panel--secret-typed");
    });
    capture(&[], |phone| {
        phone.asked(
            "secret_request",
            json!({"label":"Mail login","reason":"The tests sign in to a mailbox.","secretStatus":"pending",
                "fields":[{"name":"user","label":"User name","secret":false},{"name":"pass","label":"Password","secret":true}]}),
        );
        phone.shot("panel--secret-fields");
    });
    capture(&[], |phone| {
        phone.asked(
            "secret_request",
            json!({"label":"Deploy key","reason":"The release script signs the build with this key.","secretStatus":"saved"}),
        );
        phone.shot("panel--secret-saved");
    });
    capture(&[], |phone| {
        phone.asked(
            "feedback_request",
            json!({"feedbackStatus":"pending","conversationTrace":{"turns":4,"truncated":true,"entries":[
                {"type":"user","turn":3,"length":17,"text":"Search every page"},
                {"type":"tool","turn":4,"tool":"Bash","outcome":"failed","durationMs":1234}]},
                "preview":{"kind":"bug","subject":"Search skips the last page","expected":"All pages are searched.",
                "actual":"The last page is never read.","workaround":"Search twice.","trace":null}}),
        );
        phone.shot("panel--feedback");
        phone.tap("include-conversation");
        phone.shot("panel--feedback-conversation");
    });
    capture(&[], |phone| {
        phone.asked(
            "link_request",
            json!({"reason":"The build machine holds the signing profile.","hint":"build mac",
                "url":"https://build.example.test","requestedAccess":"approval-required","linkStatus":"pending"}),
        );
        phone.shot("panel--link");
        phone.tap("review-link");
        phone.shot("panel--link-sheet");
    });
    capture(&[], |phone| {
        phone.asked("handoff_request", json!({"handoffStatus":"pending"}));
        phone.answer(Method::HandoffOptions, options());
        phone.shot("panel--handoff-request");
    });
}

pub(super) fn options() -> Value {
    json!({"options":[
        {"environmentId":"laptop","label":"Laptop","status":"ready"},
        {"environmentId":"build","label":"Build Mac","status":"ready","projectSelectionRequired":true,
            "projectChoices":[{"id":"p1","title":"weather-app","workspaceRoot":"/work/weather-app"},
                {"id":"p2","title":"weather-app-2","workspaceRoot":"/work/weather-app-2"}]},
        {"environmentId":"nas","label":"NAS","status":"blocked","reason":"This machine is offline."}
    ]})
}

#[test]
fn panel_banners() {
    capture(&[], |phone| {
        phone.noticed(State {
            extensions: vec!["3 rules loaded".into(), "lint clean".into()],
            tasks: vec![
                Task {
                    id: "t1".into(),
                    kind: TaskKind::Subagent,
                    label: Some("Fix Tests".into()),
                    command: None,
                    awaited: true,
                    child: Some(ChildTarget {
                        environment: None,
                        thread: "working".into(),
                    }),
                    output: None,
                    evidence: Some(Evidence {
                        quiet: false,
                        state: "Active",
                        label: Some("Reading src/cache.rs".into()),
                        at_ms: NOW_MS - 40_000,
                    }),
                },
                Task {
                    id: "t2".into(),
                    kind: TaskKind::Command,
                    label: Some("npm run dev".into()),
                    command: Some("npm run dev".into()),
                    awaited: false,
                    child: None,
                    output: Some(("done".into(), "a-4".into())),
                    evidence: None,
                },
            ],
            side_chats: vec![
                SideChat {
                    id: "s1".into(),
                    title: "Why is the cache keyed by station?".into(),
                    ask: None,
                },
                SideChat {
                    id: "s2".into(),
                    title: "Name the flag".into(),
                    ask: Some(Ask::Input),
                },
            ],
            ..State::default()
        });
        phone.shot("panel--background");
        phone.tap("background-work");
        phone.shot("panel--background-sheet");
    });
    capture(&[], |phone| {
        phone.noticed(State {
            snoozed_until: Some(crate::usage_data::iso_from_ms(NOW_MS + 14 * 3_600_000)),
            row: ThreadRow {
                snoozed_until_ms: Some(NOW_MS + 14 * 3_600_000),
                ..ThreadRow::default()
            },
            guest: Some(Guest {
                id: "share".into(),
                expires_ms: Some(NOW_MS + 3 * 3_600_000),
                name: Some("Sam".into()),
                waiting: vec![GuestMessage {
                    id: "m1".into(),
                    text: "Could you also add the wind direction to the hourly cards?".into(),
                    files: vec![],
                }],
            }),
            ..State::default()
        });
        phone.shot("panel--snoozed-guest");
        phone.notices(State {
            asking: vec![
                child("c1", "Fix Tests", false, true),
                child("c2", "Name the flag", true, false),
            ],
            approvals: vec![ChildApprovals {
                thread: "c1".into(),
                title: "Fix Tests".into(),
                requests: vec![Approval {
                    id: "r1".into(),
                    title: "Run command".into(),
                    detail: Some("rm -rf node_modules && npm ci".into()),
                    reason: None,
                    full_access: None,
                    hooks: None,
                    choices: None,
                    live: true,
                    feedback: true,
                }],
            }],
            ..State::default()
        });
        phone.shot("panel--child-approvals");
    });
    capture(&[], |phone| {
        phone.noticed(State {
            limit: Some(Limit {
                run: "a".into(),
                reset_at: Some("2026-03-14T18:00:00.000Z".into()),
                ended_ms: Some(NOW_MS - 600_000),
                code: None,
            }),
            ..State::default()
        });
        phone.shot("panel--limit");
        phone.notices(State {
            limit: Some(Limit {
                run: "a".into(),
                reset_at: None,
                ended_ms: Some(NOW_MS - 600_000),
                code: Some(CHATGPT_WORKSPACE_LIMIT.into()),
            }),
            ..State::default()
        });
        phone.shot("panel--limit-chatgpt");
        phone.notices(State::default());
        phone.opened(|app, window, cx| {
            app.show_usage_limits(window, cx);
        });
        phone.shot("panel--usage-limits");
    });
}

#[test]
fn panel_states() {
    let moved = |stage| State {
        handoff: Some(Handoff {
            id: "h".into(),
            environment: "laptop".into(),
            label: "Laptop".into(),
            stage,
        }),
        ..State::default()
    };
    capture(&[], |phone| {
        phone.noticed(moved(Stage::Pending));
        phone.shot("panel--handoff-moving");
        phone.notices(moved(Stage::Departed {
            thread: "there".into(),
        }));
        phone.shot("panel--handoff-departed");
        phone.notices(moved(Stage::Failed {
            error: "The branch could not be pushed.".into(),
        }));
        phone.shot("panel--handoff-failed");
        phone.notices(State {
            adopt: Some("Laptop".into()),
            ..State::default()
        });
        phone.shot("panel--handoff-adopt");
        phone.notices(State {
            subagent: Some(Subagent {
                status: Some("running".into()),
                started_ms: Some(NOW_MS - 90_000),
                completed_ms: None,
                selection: json!({"instanceId":"codex","model":"gpt-5.5"}),
                reported: Value::Null,
            }),
            parent: Some("working".into()),
            ..State::default()
        });
        phone.shot("panel--subagent");
    });
    capture(&[], |phone| {
        phone.noticed(State {
            missing: Some(Missing {
                path: "/work/forecast-api-old".into(),
                key: "a".into(),
                project: true,
                movable: true,
            }),
            ..State::default()
        });
        phone.shot("panel--workspace");
        phone.tap("continue-without-project");
        phone.shot("panel--workspace-scratch");
        phone.tap("close-panel");
        phone.tap("choose-folder");
        phone.answer(
            Method::Browse,
            json!({"entries":[{"name":"forecast-api"},{"name":"weather-app"},{"name":"docs"}]}),
        );
        phone.shot("panel--folder");
    });
    capture(&[], |phone| {
        phone.noticed(State { ..State::default() });
        phone.opened(|app, window, cx| app.open_handoff(window, cx));
        phone.answer(Method::HandoffOptions, options());
        phone.shot("panel--handoff-sheet");
    });
}
