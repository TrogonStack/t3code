use super::*;
use crate::net::uploads::Picked;

fn entry(path: &str, directory: bool) -> inspect::Entry {
    inspect::Entry {
        path: path.into(),
        directory,
        ignored: path == "node_modules",
    }
}

fn root() -> inspect::Data {
    inspect::Data::Entries(
        vec![
            entry("src", true),
            entry("node_modules", true),
            entry("docs", true),
            entry("package.json", false),
            entry("README.md", false),
            entry("tsconfig.json", false),
        ],
        false,
    )
}

fn contents(text: &str, truncated: bool) -> inspect::Data {
    inspect::Data::Contents {
        text: text.into(),
        truncated,
        size: if truncated {
            90_000_000
        } else {
            text.len() as u64
        },
    }
}

fn home() -> String {
    let head = "import { Forecast } from \"./forecast\";\n\n// The first screen people see when they open the app, with the forecast of the place they saved last.\nexport function Home({ place }: { place: Place }) {\n\tconst days = useForecast(place, 7);\n  return <Forecast days={days} />;\n}\n\n";
    let rows = (1..=90).map(|day| {
        format!("export const day{day} = {{ label: \"Day {day}\", wind: {day} * 1.5 }};\n")
    });
    head.to_owned() + &rows.collect::<String>()
}

impl Phone {
    pub(super) fn drain(&mut self) {
        self.cx.run_until_parked();
        self.draw();
    }

    fn open_linked(&mut self, path: &str, line: Option<usize>) {
        let view = self.view.clone();
        view.update_in(&mut self.cx, |app, window, cx| {
            app.open_file(path, line, window, cx);
        });
        self.settle();
    }

    fn refused(&mut self, message: &str) {
        let request = self.call(|_, command| match command {
            Command::Inspect(request) => Some(*request),
            _ => None,
        });
        self.apply(
            1,
            Update::Inspect(Box::new(inspect::Reply {
                request,
                result: None,
                problem: Some(inspect::Problem {
                    message: message.into(),
                    failure: None,
                }),
            })),
        );
    }

    fn pull(&mut self, dy: f32) {
        use gpui::TouchPhase::{Ended, Moved, Started};
        for (delta, touch_phase) in [(dy / 2., Started), (dy / 2., Moved), (0., Ended)] {
            self.cx.simulate_event(gpui::ScrollEvent {
                position: point(px(WIDTH / 2.), px(HEIGHT / 2.)),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(delta))),
                touch_phase,
                source: gpui::ScrollSource::Touch,
                ..Default::default()
            });
            self.draw();
        }
    }
}

#[test]
fn thread_files() {
    capture(&[], |phone| {
        phone.short_thread();
        phone.detail(|_| {});
        phone.tap("thread-files");
        phone.shot("files--loading");
        phone.refused("The folder is locked.");
        phone.shot("files--failed");
        phone.tap("thread-files-retry");
        phone.inspected(root());
        phone.tap("thread-file-src");
        phone.shot("files--folder-loading");
        phone.inspected(inspect::Data::Entries(
            vec![entry("src/home.tsx", false), entry("src/wind.ts", false)],
            false,
        ));
        phone.shot("files--tree");
        phone.pull(160.);
        phone.settle();
        phone.shot("files--refreshing");
        phone.inspected(root());
        phone.refused("The folder is locked.");
        phone.settle();
        phone.shot("files--folder-failed");
        phone.tap("thread-file-src/home.tsx");
        phone.settle();
        phone.shot("file--loading");
        phone.inspected(contents(&home(), false));
        phone.drain();
        phone.shot("file--source");
        phone.tap("file-actions");
        phone.shot("file--actions");
        phone.tap("popup-dismiss");
        phone.with_window(|app, window, cx| app.choose_file("file-wrap", window, cx));
        phone.settle();
        phone.shot("file--wrapped");
        phone.pull(160.);
        phone.settle();
        phone.shot("file--refreshing");
        phone.inspected(contents(&home(), true));
        phone.drain();
        phone.settle();
        phone.shot("file--partial");
        phone.tap("back");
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
        phone.shot("files--search");
        phone.type_text("mill");
        phone.settle();
        phone.inspected(inspect::Data::Entries(vec![], false));
        phone.shot("files--no-results");
        phone.tap("back");
        phone.settle();
        phone.with(|app, _| assert!(!app.files.is_open()));
    });
}

#[test]
fn linked_file() {
    capture(&[], |phone| {
        phone.short_thread();
        phone.detail(|_| {});
        phone.open_linked("src/home.tsx", Some(60));
        phone.shot("file--opening");
        phone.inspected(inspect::Data::Metadata { directory: false });
        phone.refused("This file is binary, so it has no text to show.");
        phone.shot("file--unavailable");
        phone.tap("back");
        phone.settle();
        phone.open_linked("src/home.tsx", Some(60));
        phone.inspected(inspect::Data::Metadata { directory: false });
        phone.inspected(contents(&home(), false));
        phone.drain();
        phone.shot("file--line");
        phone.tap("back");
        phone.settle();
        phone.open_linked("src", None);
        phone.inspected(inspect::Data::Metadata { directory: true });
        phone.drain();
        phone.inspected(inspect::Data::Entries(vec![entry("wind.ts", false)], false));
        phone.shot("files--linked-folder");
    });
}

fn picture() -> Picked {
    let path = std::env::temp_dir().join(crate::compose::new_id().unwrap());
    let sky = image::RgbImage::from_fn(900, 600, |x, y| {
        image::Rgb([(x / 4) as u8, 120, (255 - y / 3) as u8])
    });
    sky.save_with_format(&path, image::ImageFormat::Png)
        .unwrap();
    Picked {
        reference: None,
        name: "sky.png".into(),
        mime: "image/png".into(),
        size: std::fs::metadata(&path).unwrap().len(),
        path,
        is_pasted_text: false,
    }
}

fn asset(name: &str) -> inspect::Data {
    let url = format!("https://studio.example.test/api/assets/abc/{name}");
    inspect::Data::Asset(url.parse().unwrap())
}

impl Phone {
    fn preview(&mut self, path: &str, data: inspect::Data) {
        self.open_linked(path, None);
        self.inspected(inspect::Data::Metadata { directory: false });
        self.inspected(data);
        self.drain();
        self.settle();
    }

    fn leave(&mut self) {
        self.tap("back");
        self.settle();
    }
}

#[test]
fn file_previews() {
    let guide = "---\ntitle: Wind\n---\n# Reading the wind map\n\nThe map shows **gusts** for the [next hours](wind.ts), and `calm` places stay white.\n\n![Evening sky](img/sky.png)\n\n- [x] Load the forecast\n- [ ] Draw the arrows\n\n| Place | Gusts |\n| --- | --- |\n| Harbor | 42 |\n| Hill | 57 |\n\n```ts\nconst gust = wind.max();\n```\n";
    let table = "Place,Gusts,Note\nHarbor,42,\"Rain, then sun\"\nHill,57,A longer note that needs more than one line in its cell\n".to_owned()
        + &"Bay,12,Calm\n".repeat(120);
    capture(&[], |phone| {
        phone.short_thread();
        phone.detail(|_| {});
        phone.preview("docs/guide.md", contents(guide, false));
        phone.with_window(|app, window, cx| app.choose_file("file-preview", window, cx));
        phone.settle();
        phone.inspected(inspect::Data::File(picture()));
        phone.drain();
        phone.settle();
        phone.shot("preview--markdown");
        phone.tap("file-actions");
        phone.shot("preview--markdown-actions");
        phone.tap("popup-dismiss");
        phone.leave();
        phone.preview("wind.csv", contents(&table, false));
        phone.shot("preview--table");
        phone.leave();
        phone.preview("img/sky.png", inspect::Data::File(picture()));
        phone.shot("preview--image");
        phone.tap("file-actions");
        phone.shot("preview--image-actions");
        phone.tap("popup-dismiss");
        phone.leave();
        phone.preview("docs/plan.pdf", asset("plan.pdf"));
        phone.shot("preview--pdf");
        phone.tap("file-actions");
        phone.shot("preview--pdf-actions");
        phone.tap("popup-dismiss");
        phone.leave();
        phone.preview("site/index.html", asset("index.html"));
        phone.shot("preview--web");
        phone.leave();
        phone.preview("docs/book.epub", asset("book.epub"));
        phone.shot("preview--epub");
        phone.tap("file-actions");
        phone.shot("preview--epub-actions");
        phone.tap("popup-dismiss");
        phone.leave();
        phone.preview("song.mp3", asset("song.mp3"));
        phone.shot("preview--audio");
        phone.leave();
        phone.preview("clip.mp4", asset("clip.mp4"));
        phone.shot("preview--video");
        phone.leave();
        phone.open_linked("clip.mp4", None);
        phone.inspected(inspect::Data::Metadata { directory: false });
        phone.refused("");
        phone.shot("preview--error");
        phone.tap("file-retry");
        phone.inspected(asset("clip.mp4"));
        phone.settle();
        phone.leave();
    });
}
