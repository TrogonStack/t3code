//! The open thread's header, sheets, pill and whole-page states.
use super::*;
use crate::net::thread_detail::{
    Agent, Detail, Member, Phase, PhaseTitle, RunStop, Status as Work, Stop, Tally, Timing,
    Workflow,
};
use crate::net::thread_git::{Fault, News, OpenRequest, Outcome, Status as Git, Step};
use crate::shell_model::PullRequestState;
use crate::shell_model::open::{ChildInput, ChildKind, Goal, GoalState, Link, Origin};

fn agent(key: &str, title: &str, status: Work, minutes: i64) -> Agent {
    let started = NOW_MS - minutes * 60_000;
    Agent {
        key: key.into(),
        depth: 0,
        title: title.into(),
        status,
        child: Some(format!("{key}-thread")),
        runs_on: None,
        instance: "codex".into(),
        driver: Some("codex".into()),
        model: Some("gpt-5.4".into()),
        effort: Some("high".into()),
        project: None,
        branch: None,
        folder: None,
        detail: None,
        timing: Timing {
            started_ms: Some(started),
            completed_ms: (!status.active()).then_some(started + 95_000),
        },
        stop: status
            .active()
            .then(|| Stop::Thread(format!("{key}-thread"))),
        workflow: None,
    }
}

fn member(key: &str, title: &str, status: Work) -> Member {
    Member {
        key: key.into(),
        title: title.into(),
        status,
        child: None,
        model: Some("gpt-5.4".into()),
        effort: Some("medium".into()),
        speed: None,
        prompt: Some("Compare the cached heading with the live one.".into()),
        error: (status == Work::Failed).then(|| "Ran out of tokens".into()),
        timing: Timing {
            started_ms: Some(NOW_MS - 240_000),
            completed_ms: (!status.active()).then_some(NOW_MS - 60_000),
        },
        below: vec![],
    }
}

fn agents() -> Vec<Agent> {
    let phase = |key, title: &str, members| Phase {
        key: Some(key),
        title: PhaseTitle::Named(title.into()),
        members,
    };
    vec![
        Agent {
            detail: Some("Reading src/home.tsx".into()),
            ..agent(
                "scout",
                "Find every caller of ForecastStore",
                Work::Running,
                4,
            )
        },
        Agent {
            depth: 1,
            branch: Some("feat/hourly-cards".into()),
            project: Some("Skylight".into()),
            ..agent("tests", "Write the hourly card tests", Work::Completed, 12)
        },
        Agent {
            workflow: Some(Workflow {
                name: "Review sweep".into(),
                phases: vec![
                    phase(
                        1,
                        "Read",
                        vec![member("a", "Read the diff", Work::Completed)],
                    ),
                    phase(
                        2,
                        "Verify",
                        vec![
                            member("b", "Check the wind arrow", Work::Running),
                            member("c", "Check the units", Work::Failed),
                        ],
                    ),
                    phase(3, "Report", vec![]),
                ],
            }),
            ..agent("sweep", "Review sweep", Work::Running, 6)
        },
    ]
}

impl Phone {
    fn detail(&mut self, edit: impl FnOnce(&mut Detail)) {
        let mut detail = Detail {
            loaded: true,
            ..Default::default()
        };
        detail.facts.title = "Make remote command center".into();
        detail.facts.project = "app".into();
        detail.facts.project_title = "weather-app".into();
        detail.facts.root = Some("/work/weather-app".into());
        detail.facts.branch = Some("feat/remote-command-center".into());
        edit(&mut detail);
        self.apply(1, Update::Detail("done".into(), Arc::new(detail)));
    }

    fn git(&mut self, news: News) {
        self.apply(1, Update::ThreadGit(news));
    }
}

#[test]
fn thread_agents() {
    capture(&[], |phone| {
        phone.short_thread();
        phone.detail(|detail| {
            detail.agents = agents();
            detail.tally = Some(Tally {
                live: 2,
                total: 5,
                settled: 3,
            });
        });
        phone.shot("thread--agents-pill");
        phone.tap("open-agents");
        phone.settle();
        phone.shot("thread--agents");
        phone.tap("close-thread-sheet");
        phone.settle();
        phone.detail(|detail| {
            detail.agents.clear();
            detail.tally = Some(Tally {
                live: 0,
                total: 5,
                settled: 5,
            });
        });
        phone.shot("thread--agents-done");
        phone.tap("open-agents");
        phone.settle();
        phone.shot("thread--agents-empty");
    });
}

#[test]
fn thread_pill() {
    let goal = |state| Goal {
        objective: "Move every reader to the shared forecast cache without a second request".into(),
        state,
        tokens: 48_200,
        budget: Some(200_000),
        seconds: 1_260,
        checks: 3,
    };
    capture(&[], |phone| {
        phone.short_thread();
        phone.detail(|detail| detail.facts.goal = Some(goal(GoalState::Active)));
        phone.shot("thread--goal-pill");
        phone.detail(|detail| detail.facts.goal = Some(goal(GoalState::Paused)));
        phone.shot("thread--goal-paused-pill");
        phone.tap("open-goal");
        phone.settle();
        phone.shot("thread--goal");
        phone.tap("close-thread-sheet");
        phone.settle();
        phone.detail(|detail| {
            detail.facts.inputs = vec![ChildInput {
                thread: "scout".into(),
                title: "Find every caller".into(),
                kind: ChildKind::Subagent,
                approval: true,
            }];
        });
        phone.shot("thread--child-input");
        phone.detail(|detail| {
            detail.stop = Some(RunStop {
                run: "run-done".into(),
                unresponsive: true,
                background: false,
            });
        });
        phone.with(|app, _| {
            if let Some(info) = &mut app.environments[0].info {
                info.force_stops = true;
            }
        });
        phone.shot("thread--not-responding");
        phone.tap("force-stop");
        phone.settle();
        phone.shot("thread--force-stop");
    });
}

#[test]
fn thread_git() {
    let status = |change: fn(&mut Git)| {
        let mut status = Git {
            repo: true,
            branch: Some("feat/remote-command-center".into()),
            origin: true,
            upstream: true,
            ..Default::default()
        };
        change(&mut status);
        News::Status("done".into(), Some(Arc::new(status)))
    };
    let link = |number, title: &str, state| Link {
        host: "github.com".into(),
        repository: "example/weather-app".into(),
        number,
        url: format!("https://github.com/example/weather-app/pull/{number}"),
        title: title.into(),
        state,
    };
    capture(&[], |phone| {
        phone.short_thread();
        phone.detail(|detail| {
            detail.facts.origin = Some(Origin::Subagent("Plan the release".into()));
        });
        phone.shot("thread--header");
        phone.tap("thread-git");
        phone.settle();
        phone.shot("thread--git-checking");
        phone.tap("popup-dismiss");
        phone.settle();
        phone.git(status(|git| {
            (git.dirty, git.changed) = (true, 3);
            (git.ahead, git.behind) = (2, 0);
        }));
        phone.detail(|detail| {
            detail.agents = agents();
            detail.merge_run = Some("run-done".into());
            detail.facts.merge_target = Some("source".into());
            detail.facts.links = vec![
                link(
                    18,
                    "Cache the forecast between visits",
                    PullRequestState::Merged,
                ),
                link(24, "Show wind direction", PullRequestState::Open),
            ];
        });
        phone.tap("thread-git");
        phone.settle();
        phone.shot("thread--git-menu");
        phone.tap("git-quick");
        phone.settle();
        phone.shot("thread--git-running");
        phone.git(News::Step("done".into(), Step::Hook("pre-commit".into())));
        phone.git(News::Step(
            "done".into(),
            Step::Output("Checking 214 files".into()),
        ));
        phone.shot("thread--git-hook");
        phone.git(News::Ended(
            "done".into(),
            Ok(Outcome::Published {
                title: "Created PR #31".into(),
                description: Some("Show hourly cards on the home screen".into()),
                url: Some("https://github.com/example/weather-app/pull/31".into()),
            }),
        ));
        phone.shot("thread--git-published");
        phone.git(News::Ended(
            "done".into(),
            Err(Fault::Action("The remote rejected the push.".into())),
        ));
        phone.shot("thread--git-failed");
        phone.git(status(|git| {
            git.branch = Some("main".into());
            git.default_branch = true;
            git.ahead = 1;
            git.request = Some(OpenRequest {
                number: 31,
                url: None,
            });
        }));
        phone.tap("thread-git");
        phone.settle();
        phone.tap("git-quick");
        phone.settle();
        phone.shot("thread--git-confirm");
    });
}

#[test]
fn thread_files() {
    let entry = |path: &str, directory| inspect::Entry {
        path: path.into(),
        directory,
        ignored: path == "node_modules",
    };
    capture(&[], |phone| {
        phone.short_thread();
        phone.detail(|_| {});
        phone.tap("thread-files");
        phone.settle();
        phone.shot("thread--files-loading");
        phone.inspected(inspect::Data::Entries(
            vec![
                entry("src", true),
                entry("node_modules", true),
                entry("docs", true),
                entry("package.json", false),
                entry("README.md", false),
                entry("tsconfig.json", false),
            ],
            false,
        ));
        phone.tap("thread-file-src");
        phone.shot("thread--files-folder-loading");
        phone.inspected(inspect::Data::Entries(
            vec![entry("src/home.tsx", false), entry("src/wind.ts", false)],
            false,
        ));
        phone.shot("thread--files");
        phone.tap("thread-file-src/home.tsx");
        phone.settle();
        phone.inspected(inspect::Data::Text(
            "export function Home() {\n  return <Forecast />;\n}\n".into(),
            false,
        ));
        phone.shot("thread--file");
        phone.tap("thread-file-back");
        phone.settle();
        phone.tap("thread-files-search");
        phone.type_text("wind");
        phone.settle();
        phone.inspected(inspect::Data::Entries(
            vec![
                entry("src/wind.ts", false),
                entry("docs/wind/map.md", false),
            ],
            true,
        ));
        phone.shot("thread--files-search");
        phone.type_text("mill");
        phone.settle();
        phone.inspected(inspect::Data::Entries(vec![], false));
        phone.shot("thread--files-no-results");
    });
}

#[test]
fn thread_pages() {
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.thread("gone", "A deleted thread");
        phone.shot("thread--opening");
        phone.apply(1, Update::ThreadDeleted("gone".into()));
        phone.shot("thread--not-found");
        phone.apply(1, Update::Failed("The network connection was lost.".into()));
        phone.settle();
        phone.with(|app, cx| {
            app.open_thread.waited = {
                cx.notify();
                true
            }
        });
        phone.shot("thread--unreachable");
        phone.tap("thread-reconnect");
        phone.settle();
        phone.with(|app, cx| {
            app.open_thread.waited = {
                cx.notify();
                true
            }
        });
        phone.shot("thread--connecting");
        phone.with(|app, cx| {
            app.environments.clear();
            cx.notify();
        });
        phone.shot("thread--not-added");
    });
}

#[test]
fn inbox_pressure() {
    use crate::net::host_pressure::{Culprit, Strain, Usage};
    capture(&[], |phone| {
        phone.online(projects(), threads());
        let culprit = |thread: &str, usage| Culprit {
            thread: thread.into(),
            strain: Strain::Memory,
            usage,
        };
        phone.apply(
            1,
            Update::Pressure(vec![culprit("done", Usage::Bytes(6 << 30))]),
        );
        phone.shot("inbox--host-pressure");
        phone.tap("host-pressure-1-done");
        phone.settle();
        phone.with(|app, _| assert!(matches!(app.screen, Screen::List)));
    });
}
