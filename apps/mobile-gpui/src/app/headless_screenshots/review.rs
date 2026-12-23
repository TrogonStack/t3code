//! The review of a thread's changes, and the comment sheet it opens.
use super::*;
use crate::app::review::{Line, Target};
use crate::net::review::Ask;
use crate::net::thread_detail::Detail;
use crate::net::thread_git::{News, Status as Git};
use crate::net::turns::{Repository, Turn};

const BRANCH: &str = r#"diff --git a/src/forecast/hourly.ts b/src/forecast/hourly.ts
index 1111111..2222222 100644
--- a/src/forecast/hourly.ts
+++ b/src/forecast/hourly.ts
@@ -12,9 +12,12 @@ export function hourly(readings: Reading[]) {
   const cards = new Map<string, Card>();
   for (const reading of readings) {
     const hour = reading.at.slice(0, 13);
-    const card = cards.get(hour) || { hour, wind: 0 };
-    card.wind = reading.wind;
+    const card = cards.get(hour) ?? { hour, wind: 0, gusts: [] };
+    // The strongest gust decides which arrow the card shows, not the latest one.
+    card.wind = Math.max(card.wind, reading.wind);
+    card.gusts.push(reading.gust);
     cards.set(hour, card);
   }
+
   return [...cards.values()];
 }
@@ -48,4 +51,5 @@ function label(card: Card): string {
   const speed = Math.round(card.wind);
+  if (speed === 0) return "Calm";
   return `${speed} km/h`;
 }
 
diff --git a/src/forecast/hourly.test.ts b/src/forecast/hourly.test.ts
new file mode 100644
index 0000000..3333333
--- /dev/null
+++ b/src/forecast/hourly.test.ts
@@ -0,0 +1,4 @@
+import { hourly } from "./hourly";
+test("keeps the strongest wind", () => {
+  expect(hourly(readings)[0].wind).toBe(31);
+});
diff --git a/src/legacy/arrow.ts b/src/forecast/arrow.ts
similarity index 100%
rename from src/legacy/arrow.ts
rename to src/forecast/arrow.ts
diff --git a/src/old.css b/src/old.css
deleted file mode 100644
index 4444444..0000000
--- a/src/old.css
+++ /dev/null
@@ -1,3 +0,0 @@
-.card {
-  color: red;
-}
"#;

const TESTS: &str = r#"diff --git a/src/a.test.ts b/src/a.test.ts
index 1111111..2222222 100644
--- a/src/a.test.ts
+++ b/src/a.test.ts
@@ -1 +1 @@
-one
+two
"#;

fn turn(ordinal: u32, files: u64) -> Turn {
    Turn {
        ordinal,
        status: "ready".into(),
        files,
        root: true,
        repositories: vec![],
    }
}

fn preview(kind: &str, diff: &str) -> Value {
    json!({"sources":[{"kind":kind,"baseRef":"main","headRef":"feat/hourly-cards","diff":diff,"diffHash":"h","truncated":false}]})
}

impl Phone {
    fn answer_reviews(&mut self, answer: impl Fn(&Ask) -> Result<Value, String>) {
        while let Ok((_, command)) = self.calls.try_recv() {
            if let Command::Review(request) = command {
                let _ = request.reply.try_send(answer(&request.ask));
            }
        }
        self.settle();
    }

    fn review_thread(&mut self, edit: impl FnOnce(&mut Detail)) {
        self.short_thread();
        self.detail(|detail| {
            detail.turns = vec![turn(3, 2), turn(2, 1), turn(1, 4)].into();
            edit(detail);
        });
        let status = Git {
            repo: true,
            branch: Some("feat/hourly-cards".into()),
            origin: true,
            upstream: true,
            ..Default::default()
        };
        self.git(News::Status("done".into(), Some(Arc::new(status))));
    }
}

fn branch(ask: &Ask) -> Result<Value, String> {
    Ok(match ask {
        Ask::Preview(input) if input["sourceKind"] == "branch-range" => {
            preview("branch-range", BRANCH)
        }
        Ask::Preview(_) => preview("working-tree", ""),
        Ask::Turn { .. } => json!({"diff": BRANCH, "repositories": []}),
    })
}

#[test]
fn review_changes() {
    capture(&[], |phone| {
        phone.review_thread(|_| ());
        phone.tap("thread-git");
        phone.shot("review--git-menu");
        phone.tap("git-review");
        phone.settle();
        phone.shot("review--loading");
        phone.answer_reviews(branch);
        phone.shot("review--changes");
        phone.scroll(-500.);
        phone.shot("review--changes-end");
        phone.scroll(900.);
        phone.tap("review-menu");
        phone.shot("review--menu");
        phone.tap("diff-turns");
        phone.shot("review--turns");
    });
}

#[test]
fn review_comment() {
    capture(&[], |phone| {
        phone.review_thread(|_| ());
        phone.with_window(|app, window, cx| app.open_review(window, cx));
        phone.settle();
        phone.answer_reviews(branch);
        phone.long_press("review-line-0-6");
        phone.shot("review--range-start");
        phone.tap("review-line-0-9");
        phone.shot("review--range");
        phone.tap("review-comment");
        phone.settle();
        phone.shot("review--comment-empty");
        phone.type_text("Say why the strongest gust wins, and cover the calm hour too.");
        phone.shot("review--comment");
        phone.tap("comment-submit");
        phone.settle();
        phone.shot("review--commented");
        phone.tap("back");
        phone.settle();
        phone.shot("review--back-in-thread");
    });
}

#[test]
fn review_comment_on_a_file() {
    capture(&[], |phone| {
        phone.short_thread();
        let path = "packages/forecast-providers/src/open-meteo/normalize/hourly-observations.ts";
        phone.with_window(|app, window, cx| {
            let lines = vec![Line::plain(41, "export const HOURS = 24;")];
            app.open_comment(
                Target {
                    path: path.into(),
                    section: "file".into(),
                    title: "File".into(),
                    range: 0..1,
                    lines: lines.into(),
                },
                window,
                cx,
            )
        });
        phone.settle();
        phone.shot("review--comment-file");
    });
}

#[test]
fn review_states() {
    capture(&[], |phone| {
        phone.review_thread(|detail| {
            let mut newest = turn(3, 2);
            newest.repositories = vec![Repository {
                name: "forecast-api".into(),
                folder: None,
                unlisted: true,
                path: "/work/forecast-api".into(),
            }];
            detail.turns = vec![newest].into();
        });
        phone.with_window(|app, window, cx| app.open_review(window, cx));
        phone.answer_reviews(|_| Ok(json!({"sources":[]})));
        phone.answer_reviews(branch);
        phone.shot("review--unlisted");
    });
    capture(&[], |phone| {
        phone.review_thread(|detail| {
            let mut newest = turn(3, 2);
            newest.repositories = ["", "libs/wind"]
                .map(|folder| Repository {
                    name: folder.rsplit('/').next().unwrap_or_default().into(),
                    folder: Some(folder.into()),
                    unlisted: false,
                    path: format!("/work/forecast-api/{folder}"),
                })
                .into();
            detail.turns = vec![newest].into();
        });
        phone.with_window(|app, window, cx| app.open_review(window, cx));
        let whole = json!({"diff": format!("{TESTS}\n[truncated]"), "repositories": [
            {"relativePath": "libs/wind", "diff": TESTS},
        ]});
        phone.answer_reviews(|ask| {
            Ok(match ask {
                Ask::Preview(_) => json!({"sources":[]}),
                Ask::Turn { .. } => whole.clone(),
            })
        });
        phone.answer_reviews(|_| Ok(whole.clone()));
        phone.shot("review--partial");
        phone.tap("review-menu");
        phone.tap("diff-repositories");
        phone.shot("review--repositories");
    });
    capture(&[], |phone| {
        phone.review_thread(|detail| detail.turns = vec![].into());
        phone.with_window(|app, window, cx| app.open_review(window, cx));
        phone.answer_reviews(|_| Ok(preview("branch-range", "")));
        phone.shot("review--empty");
    });
    capture(&[], |phone| {
        phone.review_thread(|detail| detail.turns = vec![].into());
        phone.with_window(|app, window, cx| app.open_review(window, cx));
        phone.answer_reviews(|_| Err("fatal: not a git repository".into()));
        phone.shot("review--error");
    });
    capture(&[], |phone| {
        phone.review_thread(|detail| detail.turns = vec![].into());
        phone.with_window(|app, window, cx| {
            app.settings.prefs.hide_tests = true;
            app.open_review(window, cx)
        });
        phone.answer_reviews(|_| Ok(preview("branch-range", TESTS)));
        phone.shot("review--only-tests");
    });
    capture(&[], |phone| {
        phone.review_thread(|detail| detail.turns = vec![].into());
        phone.with_window(|app, window, cx| app.open_review(window, cx));
        phone.answer_reviews(|_| Ok(json!({"sources":[]})));
        phone.shot("review--none");
        phone.with(|app, _| {
            app.environments[0].status = Status::Idle;
        });
        phone.shot("review--offline");
    });
}
