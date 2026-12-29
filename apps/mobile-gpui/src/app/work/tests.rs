use super::*;
use crate::{net::transcript::Media, thread::Kind};
use serde_json::json;

#[gpui::test]
fn the_same_rows_stay_when_work_opens_and_new_entries_arrive(cx: &mut gpui::TestAppContext) {
    let (tx, _rx) = async_channel::unbounded();
    let (view, ref mut cx) = cx.add_window_view(|window, cx| App::new(tx, window, cx));
    view.update(cx, |app, cx| {
        let mut entries = Vec::new();
        for (id, kind, ty) in [
            ("user", Kind::User, "user_message"),
            ("one", Kind::Work, "command_execution"),
            ("two", Kind::Work, "command_execution"),
            ("answer", Kind::Assistant, "assistant_message"),
        ] {
            let item = json!({"type":ty,"id":id,"status":"completed","input":"ls"});
            app.media.receive(
                Media::read(
                    &json!({"kind":"event","event":{"type":"turn-item.updated","payload":item}}),
                )
                .unwrap(),
            );
            entries.push(Entry {
                id: id.into(),
                kind,
                text: id.into(),
            });
        }
        let ids = |app: &App| -> Vec<String> {
            let shown = app.transcript.as_ref().unwrap();
            assert_eq!(shown.len(), app.work.rows.len());
            shown.iter().map(|entry| entry.id.clone()).collect()
        };
        app.present_entries(entries.clone());
        assert_eq!(ids(app), ["user", "run-fold:runless:user", "answer"]);
        app.toggle("runless:user", "run-fold:runless:user", cx);
        app.toggle("work-group:one", "work-toggle:work-group:one", cx);
        let open = [
            "user",
            "run-fold:runless:user",
            "work-toggle:work-group:one",
            "work-details:work-group:one",
            "answer",
        ];
        assert_eq!(ids(app), open);
        entries.push(Entry {
            id: "next".into(),
            kind: Kind::User,
            text: "next".into(),
        });
        app.present_entries(entries);
        assert_eq!(ids(app), [&open[..], &["next"]].concat());
    });
}
