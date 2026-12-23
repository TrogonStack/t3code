mod attachments;
mod composer;
mod feed;
mod files;
mod linked_threads;
mod open_thread;
mod panels;
mod previews;
mod review;
mod terminal;
mod thread_settings;
mod voice;

use super::tests::{TestServerFile, advance_motion, draw, tap};
use super::*;
use crate::environment_settings::Info;
use crate::net::requests::{Approval, Question, QuestionChoice, Requests, UserInput};
use crate::net::{UsageReport, archive, branches, inspect, queue as queue_wire};
use crate::scheduled as tasks;
use crate::shell_model::Shell;
use gpui::{AnyWindowHandle, HeadlessAppContext, VisualTestContext, point, size};
use serde_json::{Value, json};
use std::{borrow::Cow, cell::Cell, path::PathBuf, sync::Arc, time::Duration};

const WIDTH: f32 = 440.;
const HEIGHT: f32 = 956.;
const SCALE: f32 = 3.;
const SAFE_TOP: f32 = 62.;
const SAFE_BOTTOM: f32 = 34.;
const NOW: &str = "2026-03-14T15:30:00.000Z";
const NOW_MS: i64 = 1_773_502_200_000;

thread_local! {
    static CLOCK: Cell<Option<i64>> = const { Cell::new(None) };
}

pub(super) fn fixed_now() -> Option<i64> {
    CLOCK.get()
}

struct SafeArea(Entity<App>);

impl Render for SafeArea {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app = self.0.read(cx);
        let color = app.settings.prefs.appearance.palette().bg;
        cx.set_global(motion::TestSafeArea(gpui::Edges {
            top: px(SAFE_TOP),
            bottom: px(SAFE_BOTTOM),
            ..Default::default()
        }));
        div()
            .size_full()
            .bg(rgb(color))
            .pt(px(SAFE_TOP))
            .pb(px(SAFE_BOTTOM))
            .child(self.0.clone())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Dark,
    Light,
}

struct Phone {
    headless: HeadlessAppContext,
    cx: VisualTestContext,
    window: AnyWindowHandle,
    view: Entity<App>,
    calls: async_channel::Receiver<(Owner, Command)>,
    look: Look,
    dir: PathBuf,
    saved_servers: Option<PathBuf>,
}

impl Phone {
    fn new(dir: PathBuf, look: Look, servers: &[&str]) -> Self {
        CLOCK.set(Some(NOW_MS));
        let mut headless = HeadlessAppContext::with_platform(
            Arc::new(gpui_apple::AppleTextSystem::new()),
            Arc::new(()),
            gpui_platform::current_headless_renderer,
        );
        headless
            .text_system()
            .add_fonts(vec![
                Cow::Borrowed(
                    include_bytes!("../../../mobile-nitro/src/assets/fonts/DMSans_400Regular.ttf")
                        .as_slice(),
                ),
                Cow::Borrowed(
                    include_bytes!("../../../mobile-nitro/src/assets/fonts/DMSans_500Medium.ttf")
                        .as_slice(),
                ),
                Cow::Borrowed(
                    include_bytes!("../../../mobile-nitro/src/assets/fonts/DMSans_700Bold.ttf")
                        .as_slice(),
                ),
                Cow::Borrowed(
                    include_bytes!("../../../mobile/assets/fonts/MesloLGS-NF-Regular.ttf")
                        .as_slice(),
                ),
                Cow::Borrowed(
                    include_bytes!("../../../mobile/assets/fonts/MesloLGS-NF-Bold.ttf").as_slice(),
                ),
            ])
            .expect("register app fonts");
        let saved_servers = (!servers.is_empty()).then(|| {
            let file = std::env::temp_dir().join(format!(
                "t3-gpui-captures-{}-{:?}.json",
                std::process::id(),
                std::thread::current().id()
            ));
            std::fs::write(&file, json!(servers).to_string()).expect("write saved servers");
            headless.update(|cx| cx.set_global(TestServerFile(file.clone())));
            file
        });
        let (commands, calls) = async_channel::unbounded();
        let mut view = None;
        let window = headless
            .open_window(size(px(WIDTH), px(HEIGHT)), |window, cx| {
                let app = cx.new(|cx| App::new(commands, window, cx));
                view = Some(app.clone());
                cx.new(|cx| {
                    cx.observe(&app, |_, _, cx| cx.notify()).detach();
                    SafeArea(app)
                })
            })
            .expect("open headless window");
        let window = AnyWindowHandle::from(window);
        headless.simulate_window_scale_factor_change(window, SCALE);

        let mut cx = VisualTestContext::from_window(window, &gpui::TestAppContext::single());
        cx.cx.app = headless.app.clone();
        cx.cx.background_executor = headless.background_executor.clone();
        cx.cx.foreground_executor = headless.foreground_executor.clone();
        let mut phone = Self {
            headless,
            cx,
            window,
            view: view.expect("app view"),
            calls,
            look,
            dir,
            saved_servers,
        };
        phone.with(|app, _| {
            app.settings.prefs.appearance = serde_json::from_value(json!({
                "mode": if look == Look::Dark { "Dark" } else { "Light" }
            }))
            .expect("appearance");
        });
        phone.draw();
        phone
    }

    fn with<R>(&mut self, edit: impl FnOnce(&mut App, &mut Context<App>) -> R) -> R {
        self.view.clone().update(&mut self.cx, |app, cx| {
            let value = edit(app, cx);
            cx.notify();
            value
        })
    }

    fn with_window(&mut self, edit: impl FnOnce(&mut App, &mut Window, &mut Context<App>)) {
        self.view
            .clone()
            .update_in(&mut self.cx, |app, window, cx| {
                edit(app, window, cx);
                cx.notify();
            });
        self.draw();
    }

    fn apply(&mut self, owner: Owner, update: Update) {
        self.with(|app, cx| app.apply(owner, update, cx));
        self.draw();
    }

    fn draw(&mut self) {
        draw(&mut self.cx);
    }

    fn tap(&mut self, selector: &'static str) {
        self.draw();
        tap(&mut self.cx, selector);
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.draw();
    }

    fn settle(&mut self) {
        for _ in 0..2 {
            advance_motion(&mut self.cx, 400);
        }
    }

    fn scroll(&mut self, dy: f32) {
        self.scroll_at(HEIGHT / 2., dy);
    }

    fn scroll_at(&mut self, y: f32, dy: f32) {
        for _ in 0..12 {
            self.cx.simulate_event(gpui::ScrollEvent {
                position: point(px(WIDTH / 2.), px(y)),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(dy / 12.))),
                ..Default::default()
            });
            self.draw();
        }
    }

    fn page(&mut self, page: settings::Page) {
        self.with(|app, cx| app.settings_page(page, cx));
        self.settle();
    }

    fn call<R>(&mut self, mut find: impl FnMut(Owner, Command) -> Option<R>) -> R {
        while let Ok((owner, command)) = self.calls.try_recv() {
            if let Some(value) = find(owner, command) {
                return value;
            }
        }
        panic!("the app did not send the expected command");
    }

    fn render(&mut self) -> image::RgbaImage {
        self.draw();
        self.draw();
        let image = self
            .headless
            .capture_screenshot(self.window)
            .expect("render screenshot");
        assert_eq!(
            image.dimensions(),
            ((WIDTH * SCALE) as u32, (HEIGHT * SCALE) as u32)
        );
        image
    }

    fn shot(&mut self, name: &str) {
        let image = self.render();
        self.save(name, &image);
    }

    fn shot_pages(&mut self, name: &str) {
        let mut last = self.render();
        self.save(name, &last);
        for page in 2..=10 {
            self.scroll(-560.);
            let next = self.render();
            if next == last {
                return;
            }
            self.save(&format!("{name}-{page}"), &next);
            last = next;
        }
        panic!("{name} is longer than ten captures");
    }

    fn save(&self, name: &str, image: &image::RgbaImage) {
        std::fs::create_dir_all(&self.dir).expect("create screenshot directory");
        let theme = match self.look {
            Look::Dark => "dark",
            Look::Light => "light",
        };
        image
            .save(self.dir.join(format!("{name}--{theme}.png")))
            .expect("write screenshot");
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        CLOCK.set(None);
        if let Some(file) = &self.saved_servers {
            let _ = std::fs::remove_file(file);
        }
    }
}

fn capture(servers: &[&str], scenario: impl Fn(&mut Phone)) {
    let Some(dir) = std::env::var_os("T3CODE_GPUI_SCREENSHOT_DIR").filter(|v| !v.is_empty()) else {
        return;
    };
    assert_eq!(
        std::env::var("TZ").as_deref(),
        Ok("UTC"),
        "set TZ=UTC so the captured dates and times do not depend on this Mac"
    );
    for look in [Look::Dark, Look::Light] {
        scenario(&mut Phone::new(PathBuf::from(&dir), look, servers));
    }
}

fn ago(minutes: i64) -> String {
    let at = NOW_MS / 1000 - minutes * 60;
    let (days, seconds) = (at.div_euclid(86_400), at.rem_euclid(86_400));
    let march = days - 20_512;
    let (month, day) = if march > 0 {
        (3, march)
    } else {
        (2, march + 28)
    };
    format!(
        "2026-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn config() -> Value {
    let models = |rows: &[(&str, &str)]| {
        rows.iter()
            .map(|(slug, name)| json!({"slug":slug,"name":name}))
            .collect::<Vec<_>>()
    };
    json!({
        "environment":{
            "environmentId":"studio","label":"Studio","serverVersion":"0.0.42",
            "platform":{"machine":"mac-studio"},
            "capabilities":{
                "threadSettlement":true,"threadSnooze":true,"threadGroups":true,"peerLinks":true,
                "fastWorktreeCheckout":true,"agentFeedback":true,"freshContext":true,
                "fileAttachments":{"maxUploadBytes":104857600}
            }
        },
        "directEndpoints":[
            {"kind":"tailnet","httpBaseUrl":"https://studio.example.test"},
            {"kind":"lan","httpBaseUrl":"http://192.0.2.10:3773"}
        ],
        "settings":{
            "defaultThreadEnvMode":"worktree","newWorktreesStartFromOrigin":true,
            "worktreeSubmodules":"recursive","branchNamingMode":"static","branchNamePrefix":"t3",
            "branchNameInstructions":"","defaultAutoPull":false,"ghqCloneLayout":false,
            "removeAgentCreditsOnMerge":false,"defaultRuntimeMode":"full-access",
            "responseStreamingMode":"paragraph","enableAgentBrowserAccess":true,
            "autoResumeLimitedThreads":false,"snoozeLimitedThreads":false,
            "sidebarAutoSettleOnMerge":true,"sidebarAutoSettleAfterDays":7,
            "delegatedTaskStallThreshold":900000,"enableProviderUpdateChecks":true,
            "continueThreadsAfterServerUpdate":true,"keepAwakeWhileAgentsWork":true,
            "threadGroupsEnabled":false,"linkedEnvironmentsEnabled":false,
            "fastWorktreeCheckout":false,"agentFeedback":{"mode":"off"}
        },
        "providers":[
            {"instanceId":"codex","driver":"codex","displayName":"Codex","enabled":true,"installed":true,
             "status":"ready","auth":{"status":"authenticated"},"installedVersion":"0.98.0",
             "slashCommands":[
                {"name":"compact","description":"Summarize the conversation to free context"},
                {"name":"review","description":"Review my current changes and find issues"}
             ],
             "skills":[
                {"name":"release-notes","displayName":"Release notes","shortDescription":"Draft notes from merged pull requests","scope":"user","path":"/skills/release-notes","enabled":true},
                {"name":"check-units","description":"Check that every reading names its unit","scope":"repo","path":"/work/skills/check-units","enabled":true}
             ],
             "models":models(&[("gpt-5.5","GPT-5.5"),("gpt-5.5-mini","GPT-5.5 Mini")])},
            {"instanceId":"claude","driver":"claudeAgent","displayName":"Claude","enabled":true,"installed":true,
             "status":"ready","auth":{"status":"authenticated"},"installedVersion":"2.1.0",
             "versionAdvisory":{"status":"behind_latest","latestVersion":"2.1.4"},
             "slashCommands":[{"name":"compact","description":"Summarize the conversation to free context"}],
             "models":models(&[("claude-opus-5-5","Opus 5.5"),("claude-sonnet-5-5","Sonnet 5.5")])},
            {"instanceId":"cursor","driver":"cursor","displayName":"Cursor","enabled":true,"installed":false,"models":[]},
            {"instanceId":"opencode","driver":"opencode","displayName":"OpenCode","enabled":false,"installed":true,"models":[]}
        ]
    })
}

fn projects() -> Value {
    json!([
        {"id":"app","title":"weather-app","workspaceRoot":"/work/weather-app"},
        {"id":"api","title":"forecast-api","workspaceRoot":"/work/forecast-api"},
        {"id":"docs","title":"docs","workspaceRoot":"/work/docs"}
    ])
}

fn threads() -> Value {
    let row = |id: &str, project: &str, title: &str, minutes: i64, extra: Value| {
        let mut row = json!({
            "id":id,"projectId":project,"title":title,"latestRunId":format!("run-{id}"),
            "activityRunStatus":"completed","providerInstanceId":"codex",
            "modelSelection":{"instanceId":"codex","model":"gpt-5.5"},"runtimeMode":"full-access",
            "createdAt":ago(minutes + 90),"updatedAt":ago(minutes),
            "latestUserMessageAt":ago(minutes + 6),"latestRunRequestedAt":ago(minutes + 6),
            "latestRunStartedAt":ago(minutes + 6),"latestRunCompletedAt":ago(minutes),
            "lastVisitedAt":ago(minutes)
        });
        for (key, value) in extra.as_object().expect("thread fields") {
            row[key] = value.clone();
        }
        row
    };
    let live = |id: &str, status: &str| {
        json!({"activityRunStatus":status,"activeRunId":format!("run-{id}"),
            "latestRunCompletedAt":null,"activityRunStartedAt":ago(4)})
    };
    let with = |mut base: Value, extra: Value| {
        for (key, value) in extra.as_object().expect("fields") {
            base[key] = value.clone();
        }
        base
    };
    json!([
        row(
            "approval",
            "app",
            "Ship the offline cache",
            3,
            with(
                live("approval", "running"),
                json!({"pendingRuntimeRequest":{"kind":"command_approval"},"branch":"t3/offline-cache","worktreePath":"/work/a"})
            )
        ),
        row(
            "input",
            "api",
            "Choose a rate limit policy",
            5,
            with(
                live("input", "running"),
                json!({"pendingRuntimeRequest":{"kind":"user_input","createdAt":ago(5)},"providerInstanceId":"claude"})
            )
        ),
        row(
            "working",
            "app",
            "Add hourly forecast cards to the home screen",
            4,
            with(
                live("working", "running"),
                json!({"branch":"t3/hourly-cards","worktreePath":"/work/b","pinnedAt":ago(500),
                "pullRequests":[{"number":128,"url":"https://github.com/example/weather-app/pull/128","repository":"example/weather-app",
                    "snapshot":{"state":"open","isDraft":true,"title":"Hourly forecast cards","updatedAt":ago(30)}}]})
            )
        ),
        row(
            "setup",
            "docs",
            "Set up the docs build",
            1,
            live("setup", "preparing")
        ),
        row(
            "done",
            "api",
            "Cache station lookups",
            22,
            json!({"lastVisitedAt":ago(60),"branch":"t3/station-cache","worktreePath":"/work/c","providerInstanceId":"claude",
                "pullRequests":[{"number":127,"url":"https://github.com/example/forecast-api/pull/127","repository":"example/forecast-api",
                    "snapshot":{"state":"merged","isDraft":false,"title":"Cache station lookups","updatedAt":ago(22)}}]})
        ),
        row(
            "failed",
            "app",
            "Upgrade the map renderer",
            48,
            json!({"activityRunStatus":"failed","lastVisitedAt":ago(200),"lastError":"The build command exited with code 1."})
        ),
        row(
            "limited",
            "api",
            "Backfill 2025 observations",
            70,
            json!({"activityRunStatus":"failed","lastErrorClass":"usage_limit","lastVisitedAt":ago(200),"lastError":"Usage limit reached. Resets at 6:00 PM."})
        ),
        row(
            "idle",
            "docs",
            "Rewrite the getting started guide",
            180,
            json!({"issues":[{"displayKey":"DOC-14"}]})
        ),
        row(
            "old",
            "app",
            "Fix the wind direction arrow",
            1500,
            json!({"branch":"main"})
        ),
        row(
            "older",
            "api",
            "Document the alerts endpoint",
            4400,
            json!({"providerInstanceId":"claude"})
        ),
        row(
            "snoozed",
            "docs",
            "Review the pricing page copy",
            300,
            json!({"snoozedAt":ago(200),"snoozedUntil":"2026-03-15T09:00:00.000Z"})
        ),
        row(
            "settled",
            "app",
            "Remove the legacy radar layer",
            2900,
            json!({"settledAt":ago(2800),"settledOverride":"settled"})
        )
    ])
}

fn access(epoch: u64) -> Access {
    Access {
        settings_write: true,
        providers_manage: true,
        epoch,
        files_read: true,
        git_write: true,
        diagnostics: true,
        read: true,
        operate: true,
        access_write: true,
        terminal_read: true,
        terminal_operate: true,
        preview_operate: true,
        files_write: true,
    }
}

impl Phone {
    fn environment(&mut self, owner: Owner, base: &str) {
        self.with(|app, _| {
            app.environments.push(Environment::new(owner, base.into()));
            app.next_owner = app.next_owner.max(owner + 1);
            app.screen = Screen::List;
        });
    }

    fn online(&mut self, projects: Value, threads: Value) {
        self.online_at("https://studio.example.test", projects, threads);
    }

    fn online_at(&mut self, base: &str, projects: Value, threads: Value) {
        self.environment(1, base);
        self.apply(1, Update::Connected(access(1)));
        let config = config();
        self.apply(
            1,
            Update::Models(
                crate::compose::models(&config),
                Some(Box::new(Info::decode(&config))),
            ),
        );
        let mut shell = Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":projects,"threads":threads}}));
        self.apply(1, Update::Threads(shell.projects(), shell.rows()));
        self.settle();
    }

    fn second(&mut self) {
        self.environment(2, "https://laptop.example.test");
        self.apply(2, Update::Connected(access(2)));
        let mut config = config();
        config["environment"]["label"] = json!("Laptop");
        config["environment"]["environmentId"] = json!("laptop");
        config["environment"]["platform"]["machine"] = json!("laptop");
        self.apply(
            2,
            Update::Models(
                crate::compose::models(&config),
                Some(Box::new(Info::decode(&config))),
            ),
        );
        self.apply(2, Update::Threads(vec![], vec![]));
    }

    fn thread(&mut self, id: &str, title: &str) {
        self.with(|app, cx| app.open(1, id.into(), title.into(), cx));
        self.settle();
    }

    fn inspected(&mut self, data: inspect::Data) {
        let request = self.call(|_, command| match command {
            Command::Inspect(request) => Some(*request),
            _ => None,
        });
        self.apply(
            1,
            Update::Inspect(Box::new(inspect::Reply {
                request,
                result: Some(data),
                problem: None,
            })),
        );
    }

    fn drag(&mut self, selector: &'static str, dx: f32) {
        self.draw();
        let position = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"))
            .center();
        for (delta, phase) in [
            (dx / 2., gpui::TouchPhase::Started),
            (dx / 2., gpui::TouchPhase::Moved),
            (0., gpui::TouchPhase::Ended),
        ] {
            self.cx.simulate_event(gpui::ScrollEvent {
                position,
                delta: gpui::ScrollDelta::Pixels(point(px(delta), px(0.))),
                source: gpui::ScrollSource::Touch,
                touch_phase: phase,
                ..Default::default()
            });
        }
        self.settle();
    }

    fn long_press(&mut self, selector: &'static str) {
        self.draw();
        let position = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"))
            .center();
        self.cx.simulate_event(gpui::LongPressEvent {
            phase: gpui::TouchPhase::Started,
            start_position: position,
            position,
        });
        self.settle();
    }

    fn query(&mut self, text: &str) -> u64 {
        self.type_text(text);
        self.cx
            .read(|cx| cx.background_executor().clone())
            .advance_clock(Duration::from_millis(121));
        self.cx.run_until_parked();
        self.draw();
        self.call(|_, command| match command {
            Command::Search { generation, .. } => Some(generation),
            _ => None,
        })
    }
}

#[test]
fn connect() {
    capture(&[], |phone| {
        phone.shot("connect--idle");
        phone.tap("scan-qr");
        phone.with(|app, _| {
            app.camera
                .take()
                .expect("scanner channel")
                .try_send(qr::result(
                    0,
                    Some("https://app.t3.codes/pair?host=https%3A%2F%2Fstudio.example.test#token=fixture"),
                ))
                .expect("scanned code");
        });
        phone.cx.run_until_parked();
        phone.shot("connect--scanned-review");
        phone.tap("toggle-scanned-token");
        phone.shot("connect--scanned-token-shown");
        phone.tap("manual-entry");
        phone.with(|app, _| app.status = Status::Connecting);
        phone.shot("connect--connecting");
        phone.with(|app, _| {
            app.status = Status::Failed("Could not reach the server. Check the address.".into())
        });
        phone.shot("connect--failed");
    });
    capture(&["https://studio.example.test"], |phone| {
        phone.apply(1, Update::Connected(access(1)));
        phone.page(settings::Page::Environments);
        phone.tap("disconnect-1");
        phone.with(|app, _| app.screen = Screen::Connect);
        phone.shot("connect--saved-servers");
    });
}

#[test]
fn home() {
    capture(&[], |phone| {
        phone.environment(1, "https://studio.example.test");
        phone.shot("home--reconnecting");
        phone.apply(1, Update::Failed("Offline. Retrying.".into()));
        phone.shot("home--offline");
    });
    capture(&[], |phone| {
        phone.online(json!([]), json!([]));
        phone.shot("home--empty");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.second();
        phone.shot("home--populated");
        for shelf in ["settled-shelf", "snoozed-shelf", "working-shelf"] {
            phone.tap(shelf);
        }
        phone.shot_pages("home--sections-expanded");
        phone.scroll(3000.);
        phone.tap("filter-environment");
        phone.shot("home--environment-filter");
        phone.tap("environment-2");
        phone.shot("home--environment-empty");
        phone.tap("reset-thread-filters");
        phone.tap("filter-project");
        phone.shot("home--project-filter");
        phone.tap("project-1-api");
        phone.shot("home--project-filtered");
        phone.tap("reset-thread-filters");
        phone.drag("thread-1-done", -80.);
        phone.shot("home--row-swiped");
        phone.tap("swipe-secondary-1-done");
        phone.shot("home--snooze-menu");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.tap("find");
        phone.shot("home--search-blank");
        let generation = phone.query("cache");
        phone.shot("home--search-pending");
        let results = |matches: Value| {
            Update::Matches(generation, Results::decode(&json!({"matches":matches})))
        };
        phone.apply(
            1,
            results(json!([
                {"threadId":"old","projectId":"app","source":"assistant",
                 "snippet":"The arrow reads a cached heading, so it lags one refresh behind."}
            ])),
        );
        phone.shot("home--search-results");
        phone.tap("clear-search");
        let generation = phone.query("quasar");
        phone.shot("home--search-messages-pending");
        phone.apply(
            1,
            Update::Matches(generation, Results::decode(&json!({"matches":[]}))),
        );
        phone.shot("home--search-none");
        phone.tap("clear-search");
        let generation = phone.query("pulsar");
        phone.apply(1, Update::Matches(generation, Err("Unavailable".into())));
        phone.shot("home--search-failed");
        phone.tap("clear-search");
        phone.with(|app, _| {
            for query in ["wind", "offline cache"] {
                app.settings.prefs.searches.remember(query);
            }
        });
        phone.shot("home--search-recent");
    });
}

const ANSWER: &str = r#"## Hourly cards

The home screen now shows **twelve hourly cards** above the daily list. Each card reads from `ForecastStore`, so there is no second request.

1. Added the `HourlyCard` component.
2. Moved the unit formatter into [`units.ts`](https://example.test/units).
3. Kept the old layout behind a flag.

```ts
export function hourly(day: Forecast): Hour[] {
  return day.hours
    .filter((hour) => hour.at >= Date.now())
    .slice(0, 12);
}
```

> Cards scroll sideways on phones and wrap on tablets.

| Screen | Before | After |
| --- | --- | --- |
| Home | 38 ms | 31 ms |
| Details | 22 ms | 22 ms |

- [x] Unit tests pass
- [ ] Design review"#;

fn entry(id: &str, kind: Kind, text: &str) -> Entry {
    Entry {
        id: id.into(),
        kind,
        text: text.into(),
    }
}

const SHORT_ASK: &str = "Give T3 Code a remote-first command center. Make three machines feel one tap away, keep agent work in sync, and make every handoff feel instant.";
const SHORT_ANSWER: &str = "T3 Code now treats every machine like it is right here in the room. ✦\n\n- Moonbase, Suspense Station, and Kernel Cabin stay live together\n- Terminal state follows you without losing a single line\n- Agent work remains perfectly in sync across devices\n- Handoffs land before your train of thought can wander\n\nI also ran the changed workspace: **612 tests passed**.";

impl Phone {
    fn short_thread(&mut self) {
        self.short_thread_at("https://studio.example.test");
    }

    fn short_thread_at(&mut self, base: &str) {
        self.online_at(base, projects(), threads());
        self.thread("done", "Make remote command center");
        self.apply(
            1,
            Update::Media(
                "done".into(),
                crate::net::transcript::Media::read(
                    &json!({"kind":"snapshot","projection":{"visibleTurnItems":[
                        {"item":{"type":"user_message","id":"ask","text":SHORT_ASK,"startedAt":ago(70),"runId":"r"}}
                    ]}}),
                )
                .expect("media"),
            ),
        );
        self.apply(
            1,
            Update::Transcript(
                "done".into(),
                vec![
                    entry("ask", Kind::User, SHORT_ASK),
                    entry("answer", Kind::Assistant, SHORT_ANSWER),
                ],
            ),
        );
    }

    fn ask(&mut self, requests: Requests) {
        self.apply(
            1,
            Update::Queue(
                "done".into(),
                Arc::new(queue_wire::State {
                    requests,
                    active: Some("run-done".into()),
                    ..Default::default()
                }),
            ),
        );
    }
}

fn conversation() -> Vec<Entry> {
    vec![
        entry(
            "ask",
            Kind::User,
            "Add hourly forecast cards to the home screen.",
        ),
        entry(
            "plan",
            Kind::Assistant,
            "I'll read the home screen first, then add the cards.",
        ),
        entry("search", Kind::Work, "Searched for ForecastStore"),
        entry("read", Kind::Work, "sed -n 1,120p src/home.tsx"),
        entry("edit", Kind::Work, "src/components/HourlyCard.tsx"),
        entry("test", Kind::Work, "pnpm test hourly"),
        entry("retest", Kind::Work, "pnpm test hourly --update"),
        entry("answer", Kind::Assistant, ANSWER),
    ]
}

fn conversation_media() -> crate::net::transcript::Media {
    let item = |value: Value| json!({"item":value});
    crate::net::transcript::Media::read(&json!({"kind":"snapshot","projection":{"visibleTurnItems":[
        item(json!({"type":"user_message","id":"ask","text":"Add hourly forecast cards to the home screen.","runId":"r"})),
        item(json!({"type":"assistant_message","id":"plan","runId":"r"})),
        item(json!({"type":"file_search","id":"search","status":"completed","pattern":"ForecastStore","results":["src/home.tsx","src/store.ts"],"runId":"r"})),
        item(json!({"type":"command_execution","id":"read","status":"completed","input":"sed","output":"ok","runId":"r"})),
        item(json!({"type":"file_change","id":"edit","status":"completed","fileName":"HourlyCard.tsx","additions":64,"deletions":3,"runId":"r"})),
        item(json!({"type":"command_execution","id":"test","status":"failed","input":"pnpm","output":"1 failed","exitCode":1,"runId":"r"})),
        item(json!({"type":"command_execution","id":"retest","status":"completed","input":"pnpm","output":"12 passed","exitCode":0,"runId":"r"})),
        item(json!({"type":"assistant_message","id":"answer","phase":"final_answer","runId":"r"}))
    ]}}))
    .expect("media")
}

#[test]
fn thread() {
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.thread("done", "Cache station lookups");
        phone.shot("thread--loading");
        phone.apply(
            1,
            Update::ThreadFailed("done".into(), "Could not load this thread.".into()),
        );
        phone.shot("thread--error");
        phone.apply(1, Update::Transcript("done".into(), vec![]));
        phone.shot("thread--empty");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.thread("done", "Add hourly forecast cards to the home screen");
        phone.apply(1, Update::Media("done".into(), conversation_media()));
        phone.apply(1, Update::Transcript("done".into(), conversation()));
        phone.shot("thread--populated-end");
        phone.scroll(3000.);
        phone.shot("thread--populated");
        phone.tap("message-input");
        phone.type_text("Also add a test for the empty state");
        phone.shot("composer--typed");
        phone.type_text("\nand another one for the loading state\nthen update the changelog\nand open a pull request");
        phone.shot("composer--multiline");
        phone.with(|app, _| app.send_error = Some("The message was not sent. Try again.".into()));
        phone.shot("composer--send-failed");
        phone.with(|app, _| {
            app.send_error = None;
            app.pending = Some(1);
        });
        phone.shot("composer--sending");
        phone.with(|app, _| {
            app.pending = None;
            app.environments[0].access.operate = false;
        });
        phone.shot("composer--read-only-connection");
        phone.with(|app, _| {
            app.environments[0].access.operate = true;
            app.environments[0].status = Status::Failed("Offline. Retrying.".into());
        });
        phone.shot("composer--offline");
        phone.with(|app, _| {
            app.environments[0].status = Status::Connected;
            for row in &mut app.environments[0].rows {
                row.writable = false;
            }
        });
        phone.shot("composer--read-only-thread");
    });
}

#[test]
fn thread_short() {
    let base = format!("outbox-test:{}", crate::compose::new_id().unwrap());
    capture(&[], |phone| {
        phone.short_thread_at(&base);
        phone.shot("thread--short");
        phone.tap("pick-model");
        phone.shot("composer--thread-settings");
        phone.tap("settings-cancel");
        phone.tap("message-input");
        phone.type_text("Compare the relay path with the direct path on both machines, then write down which one we should use by default and why.");
        phone.shot("composer--two-row");
        phone.with(|app, _| {
            app.environments[0].status = Status::Failed("Offline. Retrying.".into());
        });
        phone.shot("thread--offline-draft");
        phone.tap("send");
        phone.shot("thread--offline-pending");
        crate::outbox::Slot::forget(&base);
    });
    capture(&[], |phone| {
        phone.short_thread();
        phone.apply(
            1,
            Update::Queue(
                "done".into(),
                Arc::new(queue_wire::State {
                    active: Some("run-done".into()),
                    started_at: Some("2026-03-14T15:28:37.000Z".into()),
                    ..Default::default()
                }),
            ),
        );
        phone.shot("thread--running");
    });
}

#[test]
fn thread_requests() {
    let approval = || Approval {
        id: "approval".into(),
        title: "Run command".into(),
        detail: Some("git push origin t3/command-center --force-with-lease".into()),
        reason: Some("The branch was rebased.".into()),
        full_access: None,
        hooks: None,
        choices: None,
        live: true,
        feedback: true,
    };
    let choice = |label: &str, description: &str| QuestionChoice {
        value: label.into(),
        label: label.into(),
        description: Some(description.into()),
        preview: None,
    };
    let question = |id: &str, text: &str, choices, multiple| Question {
        id: id.into(),
        header: id.into(),
        text: text.into(),
        choices,
        multiple,
        minimum: None,
        custom: true,
        initial: None,
        required: None,
    };
    capture(&[], |phone| {
        phone.short_thread();
        phone.ask(Requests {
            approvals: vec![approval()],
            ..Default::default()
        });
        phone.shot("thread--approval");
        phone.with(|app, _| app.environments[0].access.operate = false);
        phone.shot("thread--approval-read-only");
        phone.with(|app, _| {
            app.environments[0].access.operate = true;
            app.environments[0].status = Status::Failed("Offline. Retrying.".into());
        });
        phone.shot("thread--approval-offline");
    });
    capture(&[], |phone| {
        phone.short_thread();
        phone.ask(Requests {
            inputs: vec![UserInput {
                id: "input".into(),
                questions: vec![
                    question(
                        "Network",
                        "Which route should be the **default**?",
                        vec![
                            choice("Direct", "Fastest on the same network."),
                            choice("Relay", "Works from anywhere."),
                        ],
                        false,
                    ),
                    question(
                        "Machines",
                        "Which machines should sync?",
                        vec![
                            choice("Moonbase", "The studio machine."),
                            choice("Kernel Cabin", "The laptop."),
                        ],
                        true,
                    ),
                ],
                answerable: true,
                dismissible: true,
            }],
            ..Default::default()
        });
        phone.shot("thread--question");
        phone.tap("question-0-choice-0");
        phone.shot("thread--question-partly-answered");
        phone.tap("collapse-question");
        phone.shot("thread--question-collapsed");
    });
}

fn queued(id: &str, text: &str) -> queue_wire::Row {
    queue_wire::Row {
        id: id.into(),
        message_id: format!("message-{id}"),
        text: text.into(),
        context: Value::Null,
        model: Value::Null,
        attachments: vec![],
        editable: true,
        own_turn: false,
        follows_thread: true,
        sender: None,
    }
}

#[test]
fn thread_running() {
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.thread("working", "Add hourly forecast cards to the home screen");
        phone.apply(1, Update::Media("working".into(), conversation_media()));
        phone.with(|app, _| {
            app.media.receive(crate::net::transcript::Media::read(&json!({"kind":"event","event":{"type":"turn-item.updated","payload":
                {"type":"command_execution","id":"retest","status":"running","input":"pnpm","runId":"r"}}})).expect("running"));
        });
        let mut entries = conversation();
        entries.pop();
        phone.apply(1, Update::Transcript("working".into(), entries));
        phone.shot("thread--working");
        phone.tap("message-input");
        phone.type_text("Use the metric units by default");
        phone.long_press("send");
        phone.shot("composer--follow-up-menu");
        phone.tap("popup-dismiss");
        let state = |held: bool| {
            Update::Queue(
                "working".into(),
                Arc::new(queue_wire::State {
                    rows: vec![
                        queued("one", "Then update the changelog"),
                        queued("two", "Open a draft pull request when the checks pass"),
                    ],
                    active: (!held).then(|| "run-working".into()),
                    held,
                    steer: true,
                    promote: true,
                    ..Default::default()
                }),
            )
        };
        phone.apply(1, state(false));
        phone.shot("thread--queued");
        phone.tap("show-queue");
        phone.settle();
        phone.shot("thread--queue-open");
        phone.long_press("edit-queued-0");
        phone.shot("thread--queue-row-menu");
        phone.tap("popup-dismiss");
        phone.tap("edit-queued-0");
        phone.settle();
        phone.shot("thread--queue-edit");
        phone.tap("cancel-queue-edit");
        phone.apply(1, state(true));
        phone.shot("thread--queue-held");
        phone.tap("show-queue");
        phone.settle();
        phone.shot("thread--queue-held-open");
        phone.tap("close-queue");
        phone.settle();
        phone.tap("draft-options");
        phone.shot("composer--attach-menu");
    });
}

fn refs() -> branches::Page {
    let branch = |name: &str, current, worktree: Option<&str>| branches::Branch {
        name: name.into(),
        current,
        is_default: current,
        worktree: worktree.map(Into::into),
    };
    branches::Page {
        is_repo: true,
        has_remote: true,
        next_cursor: None,
        refs: vec![
            branch("main", true, None),
            branch("t3/hourly-cards", false, Some("/work/b")),
            branch("release/2.4", false, None),
        ],
    }
}

#[test]
fn new_thread() {
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.second();
        phone.tap("new-thread");
        phone.shot("choose-project--populated");
    });
    capture(&[], |phone| {
        phone.online(json!([]), json!([]));
        phone.with(|app, cx| app.show_screen(Screen::ChooseProject, cx));
        phone.settle();
        phone.shot("choose-project--empty");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.second();
        phone.with(|app, cx| app.begin_thread(1, "app".into(), cx));
        phone.settle();
        phone.shot("new-thread--loading-branches");
        let request = phone.call(|_, command| match command {
            Command::Branches(request) => Some(request),
            _ => None,
        });
        phone.apply(
            1,
            Update::Branches(branches::Reply {
                request,
                result: Ok(refs()),
            }),
        );
        phone.shot("new-thread--ready");
        phone.tap("pick-model");
        phone.shot("new-thread--models");
        phone.tap("settings-cancel");
        for (button, name) in [
            ("draft-project", "projects"),
            ("draft-branch", "branches"),
            ("draft-options", "options"),
        ] {
            phone.tap(button);
            phone.shot(&format!("new-thread--{name}"));
            phone.tap("close-draft-menu");
        }
        phone.tap("draft-options");
        phone.tap("add-file");
        phone.shot("new-thread--mention-file-loading");
        let request = phone.call(|_, command| match command {
            Command::DraftFiles(request) => Some(request),
            _ => None,
        });
        phone.apply(
            1,
            Update::DraftFiles(branches::ReadReply {
                request,
                result: Ok(["README.md", "src/home.tsx", "src/units.ts"]
                    .map(Into::into)
                    .to_vec()),
            }),
        );
        phone.shot("new-thread--mention-file");
        phone.tap("close-draft-menu");

        phone.tap("draft-git");
        phone.shot("new-thread--git-loading");
        phone.inspected(inspect::Data::Status(inspect::Status {
            branch: "t3/hourly-cards".into(),
            quick: inspect::Quick::Run(inspect::Action::CommitPushPr),
            ahead: 2,
            behind: 0,
            changed: 5,
        }));
        phone.shot("new-thread--git");
        phone.tap("draft-git-action");
        phone.shot("new-thread--git-confirm");
        phone.tap("close-draft-menu");

        phone.tap("draft-files");
        phone.shot("new-thread--files-loading");
        let file = |path: &str, directory| inspect::Entry {
            path: path.into(),
            directory,
            ignored: false,
        };
        phone.inspected(inspect::Data::Entries(
            vec![
                file("docs", true),
                file("src", true),
                file("README.md", false),
                file("package.json", false),
            ],
            false,
        ));
        phone.shot("new-thread--files");
        phone.tap("thread-file-README.md");
        phone.settle();
        let text = "# Weather app\n\nHourly and daily forecasts.\n\n## Run it\n\n    pnpm dev\n";
        phone.inspected(inspect::Data::Contents {
            text: text.into(),
            truncated: false,
            size: text.len() as u64,
        });
        phone.drain();
        phone.settle();
        phone.shot("new-thread--file-text");
        phone.tap("back");
        phone.settle();
        phone.tap("back");
        phone.settle();

        phone.tap("draft-workspace");
        phone.shot("new-thread--current-checkout");
        phone.tap("message-input");
        phone.type_text("Add a wind gust chart to the details screen");
        phone.shot("new-thread--typed");
        phone.long_press("message-input");
        phone.shot("new-thread--edit-menu");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.with(|app, cx| app.begin_thread(1, "app".into(), cx));
        phone.settle();
        phone.with(|app, _| {
            for (name, mime, size, is_pasted_text) in [
                ("station-map.pdf", "application/pdf", 482_000, false),
                ("Pasted text", "text/plain", 9_400, true),
            ] {
                app.draft
                    .attachments
                    .push(Arc::new(crate::net::uploads::Picked {
                        reference: None,
                        name: name.into(),
                        mime: mime.into(),
                        path: PathBuf::new(),
                        size,
                        is_pasted_text,
                    }));
            }
        });
        phone.shot("new-thread--attachments");
        phone.tap("draft-dictate");
        phone.shot("new-thread--dictating");
    });
    capture(&[], |phone| {
        let mut projects = projects();
        projects[0]["trackedFolders"] = json!([{"path":"client"}]);
        phone.online(projects, threads());
        phone.with(|app, cx| app.begin_thread(1, "app".into(), cx));
        phone.settle();
        let (mut branches, mut folders) = (None, None);
        while let Ok((_, command)) = phone.calls.try_recv() {
            match command {
                Command::Branches(request) => branches = Some(request),
                Command::DraftFolders(request) => folders = Some(request),
                _ => {}
            }
        }
        phone.apply(
            1,
            Update::Branches(branches::Reply {
                request: branches.expect("workspace branches"),
                result: Ok(branches::Page {
                    is_repo: false,
                    has_remote: false,
                    next_cursor: None,
                    refs: vec![],
                }),
            }),
        );
        phone.apply(
            1,
            Update::DraftFolders(branches::ReadReply {
                request: folders.expect("workspace folders"),
                result: Ok(branches::Repositories {
                    tracks_git: true,
                    paths: vec![
                        "/work/weather-app/client".into(),
                        "/work/weather-app/server".into(),
                    ],
                }),
            }),
        );
        phone.tap("draft-repositories");
        phone.shot("new-thread--repositories");
    });
    let base = format!("outbox-test:captures-{}", std::process::id());
    capture(&[], |phone| {
        phone.online_at(&base, projects(), threads());
        phone.with(|app, cx| app.begin_thread(1, "app".into(), cx));
        phone.settle();
        phone.tap("message-input");
        phone.type_text("Compare the two map providers");
        phone.with(|app, cx| app.save_draft(cx));
        phone.tap("draft-options");
        phone.tap("draft-saved");
        phone.shot("new-thread--all-drafts");
        crate::outbox::Slot::forget(&base);
    });
}

#[test]
fn settings_pages() {
    use settings::Page;
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.second();
        phone.tap("settings");
        phone.shot_pages("settings--root");
        phone.scroll(4000.);
        phone.tap("settings-find");
        phone.type_text("thr");
        phone.shot("settings--search-results");
        phone.type_text("zz");
        phone.shot("settings--search-none");
        phone.page(Page::SourceControl);
        phone.tap("settings-filter");
        phone.shot("settings--environment-filter");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.second();
        phone.with(|app, cx| app.show_screen(Screen::Projects, cx));
        phone.settle();
        phone.shot("projects--populated");
    });
    for page in [
        Page::Account,
        Page::Environments,
        Page::Environment(1),
        Page::Notifications,
        Page::General,
        Page::Language,
        Page::Appearance,
        Page::ThreadRows,
        Page::Chat,
        Page::Navigation,
        Page::Keyboard,
        Page::Voice,
        Page::Providers,
        Page::Threads,
        Page::SourceControl,
        Page::Worktrees,
        Page::Maintenance,
        Page::Labs,
        Page::About,
        Page::Diagnostics,
        Page::ClientStorage,
    ] {
        capture(&[], |phone| {
            phone.online(projects(), threads());
            phone.second();
            phone.page(page);
            phone.shot_pages(&format!("settings-{}--default", page.key()));
        });
    }
    for page in [
        Page::Threads,
        Page::SourceControl,
        Page::Worktrees,
        Page::Maintenance,
    ] {
        capture(&[], |phone| {
            phone.online(projects(), threads());
            phone.second();
            phone.page(page);
            phone.tap("settings-filter");
            phone.tap("settings-owner-1");
            phone.shot_pages(&format!("settings-{}--environment", page.key()));
        });
    }
}

#[test]
fn archive_page() {
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.page(settings::Page::Archive);
        phone.shot("settings-archive--loading");
        let epoch = 1;
        let item = |id: &str, title: &str, branch: &str, minutes: i64| archive::Item {
            id: id.into(),
            title: title.into(),
            branch: branch.into(),
            time: NOW_MS - minutes * 60_000,
            pull_requests: vec![],
        };
        phone.with(|app, cx| {
            app.receive_archive(
                1,
                archive::Reply {
                    epoch,
                    result: Ok(Some(vec![archive::Group {
                        id: "app".into(),
                        title: "weather-app".into(),
                        root: "/work/weather-app".into(),
                        items: vec![
                            item("one", "Try the vector map", "t3/vector-map", 3000),
                            item("two", "Compare chart libraries", "", 9000),
                        ],
                    }])),
                },
                cx,
            )
        });
        phone.settle();
        phone.shot("settings-archive--populated");
        phone.tap("archived-1-one");
        phone.shot("settings-archive--row-actions");
        phone.tap("archive-delete");
        phone.shot("settings-archive--delete-confirm");
    });
}

fn usage_report(span: &crate::usage_data::Window) -> Result<Box<UsageReport>, String> {
    UsageReport::decode(&usage_reply(span))
}

fn usage_reply(span: &crate::usage_data::Window) -> Value {
    let days = crate::usage_data::enumerate_days(&span.since_day, &span.until_day);
    let mut buckets = Vec::new();
    for (index, day) in days.iter().enumerate() {
        for (provider, model, weight) in [("codex", "gpt-5.5", 3), ("claude", "claude-opus-5-5", 2)]
        {
            let n = (index as u64 * 7 % 11 + 2) * weight;
            buckets.push(json!({
                "day":day,"provider":provider,"model":model,
                "totals":{"uncachedInputTokens":n * 41_000,"cachedInputTokens":n * 380_000,
                    "cacheCreationTokens":n * 9_000,"outputTokens":n * 12_000,"reasoningTokens":n * 3_000},
                "costUsd":n as f64 * 0.8,"cacheSavingsUsd":n as f64 * 1.9,
                "categoryCostUsd":{"input":n as f64 * 0.2,"cacheRead":n as f64 * 0.2,"cacheWrite":n as f64 * 0.1,"output":n as f64 * 0.3},
                "fastCostUsd":0,"speedPremiumUsd":0,"costSource":"modelPriced","records":n,"unpricedRecords":0,"sessions":2
            }));
        }
    }
    json!({
        "contractVersion":6,"readAt":NOW,"timeZone":span.time_zone,
        "sinceDay":span.since_day,"untilDay":span.until_day,"scanDurationMs":10,
        "pricing":{"status":"fresh","source":"fixture","fetchedAt":null,"knownModels":2},
        "sources":(["codex","claude"].map(|provider| json!({
            "fingerprint":{"hostId":"studio","provider":provider,"resolvedHomePath":"fixture","volumeId":"a"},
            "status":"ok","scannedFiles":12,"skippedFiles":0,"malformedRecords":0,"distinctSessions":24,"message":null}))),
        "buckets":buckets
    })
}

fn limits() -> Value {
    let window = |kind: &str, label: &str, used: u32, hours: i64| json!({"kind":kind,"id":kind,"label":label,"usedPercent":used,"resetsAt":ago(-hours * 60)});
    json!({"type":"snapshot","config":{"providers":[
        {"driver":"codex","instanceId":"codex","status":"ready","enabled":true,"installed":true,
         "auth":{"email":"sample@example.test","label":"Pro"},"displayName":"Codex",
         "usageLimits":{"checkedAt":ago(2),"windows":[window("session","Session",42,3),window("weekly","Weekly",68,70)],
            "resetCredits":{"availableCount":1,"options":[
                {"creditId":"weekly","label":"Weekly","description":"Weekly window","availableCount":1}]}}},
        {"driver":"claudeAgent","instanceId":"claude","status":"ready","enabled":true,"installed":true,
         "auth":{"email":"other@example.test","label":"Max"},"displayName":"Claude",
         "usageLimits":{"checkedAt":ago(2),"windows":[window("session","Session",12,2),window("weekly","Weekly",91,40)]}}
    ]}})
}

fn usage_asked(owner: Owner, command: Command) -> Option<(Owner, u64, crate::usage_data::Window)> {
    match command {
        Command::Usage {
            generation,
            span: Some(span),
            ..
        } => Some((owner, generation, span)),
        _ => None,
    }
}

fn limits_asked(owner: Owner, command: Command) -> Option<(Owner, u64)> {
    match command {
        Command::Limits { generation, .. } => Some((owner, generation)),
        _ => None,
    }
}

#[test]
fn usage() {
    capture(&[], |phone| {
        phone.with(|app, _| app.screen = Screen::Usage);
        phone.shot("usage--no-environment");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.tap("usage");
        phone.tap("usage-cost-tab");
        phone.shot("usage--loading");
        let (_, generation, span) = phone.call(usage_asked);
        phone.apply(1, Update::Usage(generation, usage_report(&span)));
        phone.settle();
        phone.shot_pages("usage--cost");
        phone.scroll(5000.);
        phone.tap("usage-tokens-tab");
        phone.shot_pages("usage--tokens");
        phone.scroll(5000.);
        phone.tap("usage-server");
        phone.shot("usage--environment-filter");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.tap("usage");
        phone.tap("usage-cost-tab");
        for _ in 0..2 {
            let (_, generation, _) = phone.call(usage_asked);
            phone.apply(
                1,
                Update::Usage(
                    generation,
                    Err("Could not read the provider transcripts.".into()),
                ),
            );
        }
        phone.settle();
        phone.shot("usage--error");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.second();
        phone.tap("usage");
        phone.tap("usage-cost-tab");
        let (_, generation, span) = phone.call(usage_asked);
        let mut reply = usage_reply(&span);
        reply["sources"][0]["refreshing"] = json!(true);
        phone.apply(1, Update::Usage(generation, UsageReport::decode(&reply)));
        phone.settle();
        phone.shot("usage--updating-environments");
        let mut reply = usage_reply(&span);
        reply["sources"][1]["fingerprint"]["hostId"] = json!("laptop");
        reply["sources"][1]["status"] = json!("partial");
        reply["sources"][1]["malformedRecords"] = json!(3);
        phone.with(|app, cx| {
            let generation = app.usage_generation(2);
            app.apply(
                2,
                Update::Usage(generation, UsageReport::decode(&reply)),
                cx,
            )
        });
        phone.settle();
        phone.shot("usage--updating-providers");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.tap("usage");
        let (_, generation, span) = phone.call(usage_asked);
        let mut reply = usage_reply(&span);
        reply["accessRequests"] = json!([
            {"instanceId":"codex","driver":"codex"},
            {"instanceId":"claude","driver":"claudeAgent"}
        ]);
        phone.apply(1, Update::Usage(generation, UsageReport::decode(&reply)));
        phone.settle();
        phone.shot("usage--consent");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.tap("usage");
        phone.shot("usage--limits-loading");
        let (_, generation) = phone.call(limits_asked);
        let snapshot =
            |value: &Value| Ok(crate::provider_limits::decode_change(1, value).expect("limits"));
        phone.apply(1, Update::Limits(generation, snapshot(&limits())));
        phone.apply(
            1,
            Update::Limits(generation, Ok(crate::provider_limits::Change::Refreshed)),
        );
        phone.settle();
        phone.shot_pages("usage--limits");
        phone.scroll(3000.);
        phone.tap("usage-account-segment-codex-weekly-weekly-0");
        phone.shot_pages("usage-account--default");
        phone.scroll(3000.);
        phone.tap("usage-account-email");
        phone.shot("usage-account--email-shown");
        phone.tap("usage-account-back");
        let mut warned = limits();
        warned["config"]["providers"][1]["usageLimits"] = json!({"windows":[],"unavailable":{"reason":"error","message":"Sign in again to read these limits."}});
        phone.apply(1, Update::Limits(generation, snapshot(&warned)));
        phone.apply(1, Update::Limits(generation, Err("timeout".into())));
        phone.settle();
        phone.shot_pages("usage--limits-warnings");
    });
}

#[test]
fn scheduled_tasks() {
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.page(settings::Page::Scheduled);
        phone.shot("scheduled--loading");
        let generation = phone.call(|_, command| match command {
            Command::Scheduled(tasks::Request::Watch { generation, .. }) => Some(generation),
            _ => None,
        });
        let reply = |phone: &mut Phone, result| {
            phone.with(|app, cx| {
                app.receive_scheduled(1, tasks::Reply::Report(generation, result), cx)
            });
            phone.settle();
        };
        reply(phone, Err("Could not load scheduled tasks."));
        phone.shot("scheduled--error");
        reply(
            phone,
            Ok(serde_json::from_value(json!({"tasks":[]})).expect("no tasks")),
        );
        phone.shot("scheduled--empty");
        let task = |id: &str, title: &str, extra: Value| {
            let mut task = json!({
                "id":id,"projectId":"app","title":title,"prompt":"Summarize the overnight build and list any failures.",
                "threadId":null,"threadMode":"new_thread","schedule":{"type":"once","runAt":"2026-11-03T05:30:00.000Z"},
                "modelSelection":{"instanceId":"codex","model":"gpt-5.5","options":[]},
                "enabled":true,"lastRunStatus":"succeeded","runtimeMode":"approval-required","interactionMode":"default",
                "creationSource":"web","workspaceStrategy":{"type":"root","branch":"main"},"updatedAt":ago(600)
            });
            for (key, value) in extra.as_object().expect("task fields") {
                task[key] = value.clone();
            }
            task
        };
        reply(
            phone,
            Ok(serde_json::from_value(json!({"tasks":[
                task("build","Inspect the nightly build",json!({})),
                task("triage","Triage new issues",json!({"enabled":false})),
                task("deps","Update dependencies",json!({"lastRunStatus":"failed","lastRunError":"The checkout was dirty."}))
            ]}))
            .expect("tasks")),
        );
        phone.shot("scheduled--populated");
        phone.tap("scheduled-1-build");
        phone.shot_pages("scheduled-editor--existing");
        phone.scroll(3000.);
        for (field, name) in [
            ("scheduled-field-Project", "project-picker"),
            ("scheduled-field-Model", "model-picker"),
            ("scheduled-field-Runs go to", "destination-picker"),
        ] {
            phone.tap(field);
            phone.shot(&format!("scheduled-editor--{name}"));
            phone.tap("scheduled-cancel-option");
        }
        phone.tap("scheduled-dictate");
        phone.shot("scheduled-editor--dictating");
        phone.tap("scheduled-cancel-dictation");
        phone.tap("settings-back");
        phone.tap("new-scheduled");
        phone.shot_pages("scheduled-editor--new");
        for (mode, name) in [
            ("scheduled-interval", "interval"),
            ("scheduled-webhook", "webhook"),
        ] {
            phone.scroll(3000.);
            phone.tap(mode);
            phone.scroll(-3000.);
            phone.shot(&format!("scheduled-editor--{name}"));
        }
    });
}
