use super::feed::{item, run};
use super::*;
use crate::net::fetch::{self, Step};
use crate::net::uploads::Picked;
use std::io::Write;
use std::sync::Arc;
use zip::{
    AesMode,
    write::{SimpleFileOptions, ZipWriter},
};

fn picked(name: &str, mime: &str, contents: &[u8]) -> Picked {
    let path = std::env::temp_dir().join(crate::compose::new_id().unwrap());
    std::fs::write(&path, contents).unwrap();
    Picked {
        path,
        reference: None,
        name: name.into(),
        mime: mime.into(),
        size: contents.len() as u64,
        is_pasted_text: false,
    }
}

const NOTES: &str = "# Field notes\n\nThe wind turned **north** after noon, see [the log](wind.log).\n\n- Harbor: 42 kn\n- Hill: 57 kn\n\n```ts\nconst gust = wind.max();\n```\n";

fn archive(password: Option<&str>) -> Vec<u8> {
    let mut zip = ZipWriter::new(std::io::Cursor::new(vec![]));
    let options = SimpleFileOptions::default();
    let options = match password {
        Some(password) => options.with_aes_encryption(AesMode::Aes256, password),
        None => options,
    };
    let table = "Place,Gusts\nHarbor,42\nHill,57\n";
    for (path, contents) in [
        ("logs/2026/12/harbor.log", "12:00 42 kn\n12:10 44 kn\n"),
        ("logs/2026/12/hill.log", "12:00 57 kn\n"),
        ("src/chart/wind.ts", "export const wind = 42;\n"),
        (
            "src/chart/a-very-long-file-name-that-does-not-fit-in-one-row-of-the-list.tsx",
            "a",
        ),
        ("notes.md", NOTES),
        ("gusts.csv", table),
        ("model.bin", "\0\u{1}\u{2}"),
    ] {
        zip.start_file(path, options).unwrap();
        zip.write_all(contents.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

impl Phone {
    fn fetched(&mut self) -> fetch::Request {
        self.settle();
        self.call(|_, command| match command {
            Command::Fetch(request) => Some(*request),
            _ => None,
        })
    }

    fn told(&mut self, request: &fetch::Request, step: Step) {
        request.reply.try_send(step).unwrap();
        self.drain();
        self.settle();
    }

    fn sent(&mut self) {
        let file = |id: &str, name: &str, mime: &str, size: u64| json!({"type":"file","id":id,"name":name,"mimeType":mime,"sizeBytes":size});
        let zip = "application/zip";
        let files = json!([
            file("logs", "Station logs.zip", zip, 24_800_000),
            file("dump", "Dump.zip", zip, 212_000_000),
            file("notes", "Field notes.md", "text/markdown", 2_400),
            file("gusts", "Gusts.csv", "text/csv", 1_200),
            file("book", "Wind atlas.epub", "application/epub+zip", 4_100_000),
            file("voice", "Harbor.m4a", "audio/mp4", 412_000),
            file("old", "Wind.log", "text/plain", 9_000_000),
        ]);
        let items = vec![
            item(
                "a",
                0,
                "user_message",
                json!({"text":"Read these","attachments":files}),
            ),
            item(
                "a",
                2,
                "assistant_message",
                json!({"text":"They are read."}),
            ),
        ];
        self.items(items, vec![run("a", 1, "completed", 0, Some(3))]);
        self.settle();
    }

    fn close_page(&mut self) {
        self.tap("back");
        self.settle();
    }
}

#[test]
fn zip_archives() {
    capture(&[], |phone| {
        phone.sent();
        phone.shot("zip--tiles");
        phone.tap("view-attachment-logs");
        let request = phone.fetched();
        phone.shot("zip--starting");
        phone.told(&request, Step::Progress(9_400_000));
        phone.shot("zip--progress");
        phone.tap("zip-cancel");
        assert!(request.reply.is_closed(), "a cancelled download stops");
        phone.shot("zip--cancelled");
        phone.tap("zip-retry");
        let request = phone.fetched();
        let file = picked("Station logs.zip", "application/zip", &archive(None));
        phone.told(&request, Step::Done(file));
        phone.shot("zip--entries");
        phone.tap("zip-row-logs/2026/12");
        phone.shot("zip--collapsed");
        phone.tap("zip-filter");
        phone.type_text("wind");
        phone.settle();
        phone.shot("zip--filter");
        phone.type_text("mill");
        phone.settle();
        phone.shot("zip--no-match");
        phone.tap("zip-filter-clear");
        phone.tap("zip-row-notes.md");
        phone.drain();
        phone.settle();
        phone.shot("zip-entry--markdown");
        phone.tap("file-actions");
        phone.shot("zip-entry--actions");
        phone.tap("popup-dismiss");
        phone.with_window(|app, window, cx| app.choose_file("file-source", window, cx));
        phone.settle();
        phone.shot("zip-entry--source");
        phone.close_page();
        phone.tap("zip-row-model.bin");
        phone.drain();
        phone.settle();
        phone.shot("zip-entry--binary");
        phone.close_page();
        phone.close_page();
        phone.tap("view-attachment-dump");
        phone.settle();
        phone.shot("zip--too-large");
        phone.close_page();
        phone.with(|app, _| assert!(!app.files.is_open()));
    });
}

#[test]
fn locked_zip() {
    capture(&[], |phone| {
        phone.sent();
        phone.tap("view-attachment-logs");
        let request = phone.fetched();
        let locked = archive(Some("harbor"));
        phone.told(
            &request,
            Step::Done(picked("a.zip", "application/zip", &locked)),
        );
        phone.shot("zip--password");
        phone.tap("zip-password");
        phone.type_text("hill");
        phone.tap("zip-unlock");
        phone.drain();
        phone.settle();
        phone.shot("zip--wrong-password");
        phone.close_page();
        for (contents, name) in [(&b"not a zip"[..], "zip--broken"), (EMPTY, "zip--empty")] {
            phone.tap("view-attachment-logs");
            let request = phone.fetched();
            phone.told(
                &request,
                Step::Done(picked("a.zip", "application/zip", contents)),
            );
            phone.shot(name);
            phone.close_page();
        }
    });
}

/// The end record of an archive without files.
const EMPTY: &[u8] = b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";

#[test]
fn sent_files() {
    capture(&[], |phone| {
        phone.sent();
        phone.tap("view-attachment-notes");
        let request = phone.fetched();
        phone.shot("attachment--loading");
        phone.told(
            &request,
            Step::Done(picked("a.md", "text/markdown", NOTES.as_bytes())),
        );
        phone.shot("attachment--markdown");
        phone.tap("file-actions");
        phone.shot("attachment--actions");
        phone.tap("popup-dismiss");
        phone.close_page();
        phone.tap("view-attachment-gusts");
        let request = phone.fetched();
        let rows = "Place,Gusts\nHarbor,42\nHill,57\n";
        phone.told(
            &request,
            Step::Done(picked("a.csv", "text/csv", rows.as_bytes())),
        );
        phone.shot("attachment--table");
        phone.close_page();
        phone.tap("view-attachment-old");
        let request = phone.fetched();
        let lines = "12:00 the wind blows from the north at 42 kn\n".repeat(40_000);
        phone.told(
            &request,
            Step::Done(picked("a.log", "text/plain", lines.as_bytes())),
        );
        phone.shot("attachment--partial");
        phone.close_page();
        phone.tap("view-attachment-notes");
        drop(phone.fetched());
        phone.drain();
        phone.settle();
        phone.shot("attachment--unavailable");
        phone.close_page();
        phone.scroll(-800.);
        for (tile, name) in [
            ("view-attachment-book", "attachment--epub"),
            ("view-attachment-voice", "attachment--audio"),
        ] {
            phone.tap(tile);
            let request = phone.fetched();
            let url = "https://studio.example.test/api/assets/abc/file";
            phone.told(&request, Step::Address(url.parse().unwrap()));
            phone.shot(name);
            phone.close_page();
        }
    });
}

#[test]
fn draft_files() {
    capture(&[], |phone| {
        phone.sent();
        for (name, mime, contents, shot) in [
            (
                "Plan.md",
                "text/markdown",
                NOTES.as_bytes(),
                "draft-attachment--markdown",
            ),
            (
                "Logs.zip",
                "application/zip",
                &archive(None),
                "draft-attachment--zip",
            ),
        ] {
            let file = Arc::new(picked(name, mime, contents));
            phone.with_window(|app, window, cx| {
                app.draft.attachments.push(file.clone());
                app.preview_picked(&file, window, cx);
            });
            phone.settle();
            phone.drain();
            phone.settle();
            phone.shot(shot);
            phone.tap("file-actions");
            phone.shot(&format!("{shot}-actions"));
            phone.tap("popup-dismiss");
            phone.with_window(|app, window, cx| app.choose_file("file-remove", window, cx));
            phone.settle();
            phone.with(|app, _| assert!(app.draft.attachments.is_empty() && !app.files.is_open()));
        }
    });
}
