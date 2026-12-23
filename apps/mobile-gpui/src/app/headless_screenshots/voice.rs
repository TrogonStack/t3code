//! Reading a reply aloud, its settings, and dictation that left its draft.
use super::*;
use crate::app::read_aloud::Provider;

#[test]
fn reading_aloud() {
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.thread("done", "Add hourly forecast cards to the home screen");
        phone.with(|app, _| app.settings.prefs.read_aloud.provider = Provider::System);
        phone.apply(1, Update::Media("done".into(), conversation_media()));
        phone.apply(1, Update::Transcript("done".into(), conversation()));
        phone.shot("read-aloud--button");
        phone.tap("read-answer");
        phone.settle();
        phone.with(|app, _| app.hear_word("cards"));
        phone.settle();
        phone.shot("read-aloud--playing");
        phone.tap("reading-speed");
        phone.settle();
        phone.shot("read-aloud--speeds");
    });
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.with(|app, _| app.settings.prefs.read_aloud.provider = Provider::System);
        phone.page(settings::Page::Voice);
        phone.scroll(-600.);
        phone.shot("settings--read-aloud");
        phone.tap("aloud-provider");
        phone.shot("settings--read-aloud-providers");
    });
}

#[test]
fn dictation_away_from_its_draft() {
    capture(&[], |phone| {
        phone.short_thread();
        phone.tap("draft-dictate");
        phone.settle();
        phone.with_window(|app, window, cx| app.back(window, cx));
        phone.settle();
        phone.shot("away-voice--listening");
    });
}

#[test]
fn mcp_apps() {
    use crate::app::mcp_apps::Shown;
    capture(&[], |phone| {
        phone.online(projects(), threads());
        phone.thread("done", "Plan the station visit");
        let media = crate::net::transcript::Media::read(&json!({"kind":"snapshot","projection":{"visibleTurnItems":[
            {"item":{"type":"user_message","id":"ask","text":"Where are the stations?","runId":"r"}},
            {"item":{"type":"dynamic_tool","id":"map","threadId":"done","runId":"r","status":"completed","toolName":"maps.show",
                "updatedAt":ago(3),"output":{"t3McpApp":{"attachmentId":"x","server":"maps","tool":"show",
                "resourceUri":"ui://maps","prefersBorder":true}}}},
            {"item":{"type":"assistant_message","id":"answer","phase":"final_answer","runId":"r"}}
        ]}}))
        .expect("media");
        phone.apply(1, Update::Media("done".into(), media));
        phone.apply(
            1,
            Update::Transcript(
                "done".into(),
                vec![
                    entry("ask", Kind::User, "Where are the stations?"),
                    entry("map", Kind::Work, "maps"),
                    entry("answer", Kind::Assistant, "Here are the three stations."),
                ],
            ),
        );
        phone.draw();
        for (shown, name) in [
            (Shown::Loading, "loading"),
            (Shown::Closed, "closed"),
            (Shown::Unsupported, "unsupported"),
            (Shown::Broken, "broken"),
            (Shown::Full, "full-screen"),
            (Shown::Missing, "unavailable"),
        ] {
            phone.with(|app, cx| app.show_app(shown, cx));
            phone.shot(&format!("mcp-app--{name}"));
        }
    });
}
