//! The composer's popover, quotes and messages about the draft.

use super::*;
use crate::net::composer_search::{Reply, Request};

fn repositories() -> Value {
    let mut projects = projects();
    projects[1]["repositoryIdentity"] = json!({
        "canonicalKey":"github.com/example/forecast-api","displayName":"example/forecast-api"
    });
    projects
}

fn pull(number: u64, title: &str, state: &str, draft: bool) -> Value {
    json!({
        "projectId":"api","host":"github.com","repository":"example/forecast-api","number":number,
        "title":title,"url":format!("https://github.com/example/forecast-api/pull/{number}"),
        "headBranch":format!("t3/{number}"),"baseBranch":"main","state":state,"isDraft":draft,
        "updatedAt":ago(200 - number as i64)
    })
}

impl Phone {
    fn trigger(&mut self, text: &str) {
        self.with(|app, cx| app.input.update(cx, |input, cx| input.reset("", cx)));
        self.tap("message-input");
        while self.calls.try_recv().is_ok() {}
        self.type_text(text);
        self.cx
            .read(|cx| cx.background_executor().clone())
            .advance_clock(Duration::from_millis(201));
        self.cx.run_until_parked();
        self.draw();
    }

    fn lookup(&mut self) -> Request {
        self.call(|_, command| match command {
            Command::ComposerSearch(request) => request,
            _ => None,
        })
    }

    fn found(&mut self, request: Request, result: Result<Value, String>) {
        self.apply(1, Update::ComposerSearch(Reply { request, result }));
    }
}

#[test]
fn composer_popover() {
    capture(&[], |phone| {
        phone.online(repositories(), threads());
        phone.second();
        phone.with(|app, cx| app.open(1, "done".into(), "Cache station lookups".into(), cx));
        phone.apply(1, Update::Transcript("done".into(), conversation()));
        phone.settle();
        phone.trigger("/");
        phone.shot("composer-popover--commands");
        phone.trigger("/model");
        phone.shot("composer-popover--model");
        phone.trigger("$");
        phone.shot("composer-popover--skills");
        phone.trigger("@");
        phone.shot("composer-popover--mentions");
        phone.trigger("Look at @st");
        let request = phone.lookup();
        phone.found(
            request,
            Ok(json!({"entries":[
                {"path":"src/stations","kind":"directory"},
                {"path":"src/stations/cache.ts","kind":"file"},
                {"path":"docs/stations.md","kind":"file"}
            ]})),
        );
        phone.shot("composer-popover--mention-search");
        phone.trigger("Like #");
        phone.shot("composer-popover--pull-requests-loading");
        let request = phone.lookup();
        phone.found(
            request,
            Ok(json!({"entries":[
                pull(131, "Retry failed station lookups", "open", false),
                pull(130, "Try a columnar store for observations", "open", true),
                pull(126, "Drop the old forecast endpoint", "closed", false)
            ]})),
        );
        phone.shot("composer-popover--pull-requests");
        phone.trigger("Like #zebra");
        let request = phone.lookup();
        phone.found(request, Ok(json!({"entries":[]})));
        phone.shot("composer-popover--pull-requests-none");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.with(|app, cx| app.begin_thread(1, "app".into(), cx));
        phone.settle();
        phone.trigger("#");
        phone.shot("composer-popover--pull-requests-unavailable");
        phone.trigger("/");
        phone.shot("composer-popover--new-thread");
    });
}

#[test]
fn composer_quotes() {
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.with(|app, cx| app.open(1, "done".into(), "Cache station lookups".into(), cx));
        phone.apply(1, Update::Transcript("done".into(), conversation()));
        phone.settle();
        phone.tap("message-input");
        let text = "I'll read the home screen first, then add the cards.";
        let quote = crate::quote::Quote::select(("studio", "done", "plan"), text, 10..31)
            .expect("quote")
            .with_comment("Check the tablet layout as well.");
        phone.type_text(&format!("{} looks right, go ahead", quote.link()));
        phone.shot("composer-quote--chip");
        let view = phone.view.clone();
        view.update_in(&mut phone.cx, |app, window, cx| {
            let href = quote.href();
            app.open_quote(quote, Some(href), window, cx);
        });
        phone.settle();
        phone.shot("composer-quote--sheet");
    });
}

#[test]
fn composer_states() {
    capture(&[], |phone| {
        phone.short_thread();
        phone.with(|app, _| app.send_error = Some("The message was not sent. Try again.".into()));
        phone.shot("composer-state--error");
        phone.with(|app, _| {
            app.send_error = None;
            app.start_fresh();
        });
        phone.shot("composer-state--fresh-session");
        phone.tap("message-input");
        phone.with(|app, _| {
            app.keep_session();
            app.draft.pasting = 2;
            app.draft.importing = true;
        });
        phone.shot("composer-state--pasting");
    });
    capture(&[], |phone| {
        let mut threads = threads();
        threads[4]["modelSelection"] = json!({"instanceId":"claude","model":"claude-opus-5-5"});
        phone.online(projects(), threads);
        phone.with(|app, cx| app.open(1, "done".into(), "Cache station lookups".into(), cx));
        phone.apply(1, Update::Transcript("done".into(), conversation()));
        phone.apply(
            1,
            Update::Queue(
                "done".into(),
                Arc::new(queue_wire::State {
                    resting: Some(crate::net::context_usage::Resting {
                        tokens: 248_000,
                        updated_ms: NOW_MS - 3 * 60 * 60_000,
                        ttl_ms: 60 * 60_000,
                        ran_on: None,
                    }),
                    ..Default::default()
                }),
            ),
        );
        phone.settle();
        phone.shot("composer-state--compact");
        phone.tap("compact-first");
        phone.shot("composer-state--keep-history");
    });
    capture(&[], |phone| {
        let mut threads = threads();
        threads[4]["lineage"] = json!({"parentThreadId":"old","relationshipToParent":"subagent"});
        phone.online(projects(), threads);
        phone.with(|app, cx| app.open(1, "done".into(), "Cache station lookups".into(), cx));
        phone.apply(1, Update::Transcript("done".into(), conversation()));
        phone.apply(
            1,
            Update::Queue(
                "done".into(),
                Arc::new(queue_wire::State {
                    subagent: Some(queue_wire::Subagent {
                        parent: Some("old".into()),
                        instance: "codex".into(),
                        model: "gpt-5.5-mini".into(),
                        turn: Some(queue_wire::RootTurn {
                            status: "running".into(),
                            started_ms: Some(NOW_MS - 95_000),
                            completed_ms: None,
                        }),
                    }),
                    ..Default::default()
                }),
            ),
        );
        phone.settle();
        phone.shot("composer-state--subagent");
    });
}
