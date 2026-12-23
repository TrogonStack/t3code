//! Sounds and videos that play in their place in a conversation, one at a time.

use super::{link_menu::Target, message_files::Source, *};
use crate::{
    icons,
    net::{media::Asset, uploads::Picked},
};
use appearance::tint;
use gpui::{Div, ObjectFit, RenderImage};
use std::{rc::Rc, sync::Arc, time::Duration};

mod player;

use player::Player;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Audio,
    Video,
}

impl Kind {
    pub fn of(name: &str, mime: &str) -> Option<Self> {
        if mime.starts_with("video/") {
            return Some(Self::Video);
        }
        if mime.starts_with("audio/") {
            return Some(Self::Audio);
        }
        matches!(
            mime,
            "" | "application/octet-stream" | "binary/octet-stream"
        )
        .then(|| Self::named(name))
        .flatten()
    }

    pub fn named(name: &str) -> Option<Self> {
        match extension(name).as_str() {
            "avi" | "m4v" | "mkv" | "mov" | "mp4" | "ogv" | "webm" => Some(Self::Video),
            "mp3" | "wav" | "ogg" | "oga" | "flac" | "aac" | "m4a" | "opus" | "aiff" | "weba" => {
                Some(Self::Audio)
            }
            _ => None,
        }
    }
}

fn extension(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Where the bytes of a clip come from.
#[derive(Clone)]
pub(super) enum Clip {
    File(Source),
    /// A file on the host by its asset key, or an address on the web.
    Linked(String),
}

impl Clip {
    fn key(&self) -> String {
        match self {
            Self::File(file) => file.id(),
            Self::Linked(key) => key.clone(),
        }
    }
}

/// What a player reads from. A download is deleted once nothing holds it.
enum Held {
    Own(Picked),
    Shared(Arc<Picked>),
    Web(String),
}

impl Held {
    fn source(&self) -> Option<String> {
        match self {
            Self::Own(file) => file.path.to_str().map(str::to_owned),
            Self::Shared(file) => file.path.to_str().map(str::to_owned),
            Self::Web(url) => Some(url.clone()),
        }
    }
}

enum Stage {
    Loading,
    Failed,
    Ready(Player),
}

struct Current {
    key: String,
    kind: Kind,
    stage: Stage,
    /// Replaced on every press, so that only the last one keeps watching the player.
    watch: Rc<()>,
}

#[derive(Default)]
pub(super) struct State {
    current: Option<Current>,
}

impl State {
    fn stage(&self, key: &str) -> Option<&Stage> {
        let current = self.current.as_ref().filter(|current| current.key == key)?;
        Some(&current.stage)
    }

    pub(super) fn pause(&self) {
        if let Some(Stage::Ready(player)) = self.current.as_ref().map(|current| &current.stage) {
            player.play(false);
        }
    }

    pub(super) fn plays(&self) -> bool {
        let stage = self.current.as_ref().map(|current| &current.stage);
        matches!(stage, Some(Stage::Ready(player)) if player.progress().plays)
    }

    pub(super) fn end_frame(&self) -> Option<impl IntoElement + use<>> {
        match self.current.as_ref()? {
            Current {
                kind: Kind::Video,
                stage: Stage::Ready(player),
                ..
            } => Some(player.end_frame()),
            _ => None,
        }
    }
}

fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// A video as its message shows it.
pub(super) struct Tile {
    pub clip: Clip,
    pub name: String,
    pub width: f32,
    pub radius: f32,
    pub poster: Option<Arc<RenderImage>>,
    pub target: Option<Target>,
}

impl App {
    fn hidden_on_host(&self, clip: &Clip) -> bool {
        let Clip::Linked(key) = clip else {
            return false;
        };
        Asset::read(key).is_some_and(|asset| asset.is_file()) && !self.reads_files()
    }

    pub(super) fn press_clip(&mut self, clip: &Clip, kind: Kind, cx: &mut Context<Self>) {
        let key = clip.key();
        match self.clips.stage(&key) {
            Some(Stage::Loading) => return,
            Some(Stage::Ready(player)) => {
                let now = player.progress();
                if !now.failed {
                    player.play(!now.plays);
                    self.watch_clip(cx);
                    cx.notify();
                    return;
                }
            }
            Some(Stage::Failed) | None => {}
        }
        let watch = Rc::new(());
        let current = Rc::downgrade(&watch);
        self.clips.current = Some(Current {
            key,
            kind,
            stage: Stage::Loading,
            watch,
        });
        cx.notify();
        let (ready, download) = match clip {
            Clip::File(Source::Waiting(file)) => (Some(Held::Shared(file.clone())), None),
            Clip::File(Source::Sent(file)) => (None, self.fetch_file(file)),
            Clip::Linked(key) if Asset::read(key).is_some() => (None, self.remote_file(key, false)),
            Clip::Linked(url) => (Some(Held::Web(url.clone())), None),
        };
        if ready.is_some() {
            self.start_clip(ready, cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            let file = match download {
                Some(rx) => rx.recv().await.ok(),
                None => None,
            };
            let _ = this.update(cx, |app, cx| {
                if current.upgrade().is_some() {
                    app.start_clip(file.map(Held::Own), cx);
                }
            });
        })
        .detach();
    }

    fn start_clip(&mut self, file: Option<Held>, cx: &mut Context<Self>) {
        let Some(current) = &mut self.clips.current else {
            return;
        };
        let name = match &file {
            Some(Held::Own(file)) => file.name.as_str(),
            Some(Held::Shared(file)) => file.name.as_str(),
            _ => "",
        };
        let extension = extension(name);
        current.stage = file
            .and_then(|file| Player::open(file, &extension))
            .map_or(Stage::Failed, Stage::Ready);
        self.watch_clip(cx);
        cx.notify();
    }

    /// Follows the player while it plays: a sound shows its position, and both may fail.
    fn watch_clip(&mut self, cx: &mut Context<Self>) {
        let Some(current) = &mut self.clips.current else {
            return;
        };
        current.watch = Rc::new(());
        let watch = Rc::downgrade(&current.watch);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let plays = this.update(cx, |app, cx| {
                    let current = app.clips.current.as_mut()?;
                    watch.upgrade()?;
                    let Stage::Ready(player) = &current.stage else {
                        return None;
                    };
                    let now = player.progress();
                    if now.failed {
                        current.stage = Stage::Failed;
                    }
                    if now.failed || current.kind == Kind::Audio {
                        cx.notify();
                    }
                    now.plays.then_some(())
                });
                if !matches!(plays, Ok(Some(()))) {
                    break;
                }
            }
        })
        .detach();
    }

    /// The row of a sound that starts and stops it, below the row that names its file.
    pub(super) fn audio_controls(&self, clip: Clip, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let key = clip.key();
        let stage = self.clips.stage(&key);
        let now = match stage {
            Some(Stage::Ready(player)) => Some(player.progress()),
            _ => None,
        };
        let plays = now.is_some_and(|now| now.plays);
        let length = now.map_or(0., |now| now.length);
        let part = now
            .filter(|now| now.length > 0.)
            .map_or(0., |now| (now.position / now.length).clamp(0., 1.));
        let status = match stage {
            Some(Stage::Failed) => self.local("Unavailable · tap play to retry"),
            Some(Stage::Loading) => self.local("Loading…"),
            _ if length > 0. => format!(
                "{} / {}",
                clock(now.map_or(0., |now| now.position)),
                clock(length)
            ),
            _ => "--:--".to_owned(),
        };
        let label = self.local(match stage {
            Some(Stage::Failed) => "Retry audio",
            _ if plays => "Pause audio",
            _ => "Play audio",
        });
        let selector = format!("play-{key}");
        div()
            .h(px(49.))
            .px(px(10.5))
            .pb(px(7.))
            .flex()
            .items_center()
            .gap(px(10.5))
            .child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector)
                    .role(gpui::Role::Button)
                    .aria_label(label)
                    .flex_none()
                    .size(px(38.5))
                    .rounded(px(7.))
                    .bg(rgb(p.subtle))
                    .active(|d| d.opacity(0.7))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::feed(
                        if plays { "pause" } else { "play" },
                        18.,
                        p.text,
                    ))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.press_clip(&clip, Kind::Audio, cx);
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(
                        div()
                            .h(px(3.5))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(rgb(p.subtle))
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(part as f32))
                                    .rounded_full()
                                    .bg(rgb(p.muted)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(17.))
                            .text_color(rgb(p.muted))
                            .truncate()
                            .child(status),
                    ),
            )
    }

    pub(super) fn video_tile(&self, tile: Tile, cx: &Context<Self>) -> Div {
        let Tile {
            clip,
            name,
            width,
            radius,
            poster,
            target,
        } = tile;
        let key = clip.key();
        let hidden = self.hidden_on_host(&clip);
        let stage = self.clips.stage(&key);
        let player = match stage {
            Some(Stage::Ready(player)) => Some(player),
            _ => None,
        };
        let failed = hidden || matches!(stage, Some(Stage::Failed));
        let loading = matches!(stage, Some(Stage::Loading));
        let idle = player.is_none() && !failed && !loading;
        let label = if failed {
            self.local("Retry video")
        } else if loading {
            self.local("Loading video")
        } else {
            self.local("Play {name}").replace("{name}", &name)
        };
        let selector = format!("video-{key}");
        let center = || {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
        };
        let start = clip.clone();
        let frame = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .relative()
            .w_full()
            .h(px(width * 9. / 16.))
            .rounded(px(radius))
            .bg(rgb(0))
            .children(poster.filter(|_| player.is_none()).map(|poster| {
                gpui::img(poster)
                    .size_full()
                    .rounded(px(radius))
                    .object_fit(ObjectFit::Contain)
            }))
            .children(player.map(|player| player.element(radius, self.media.clear.clone())))
            .when(loading, |d| {
                d.child(center().child(self.spinner(20., 0xffffff, cx)))
            })
            .when(failed, |d| {
                let text = if hidden {
                    let detail = "This connection cannot read host files. Pair again with a new link to view it.";
                    self.local("Video unavailable. {detail}")
                        .replace("{detail}", &self.local(detail))
                } else {
                    self.local("Video unavailable")
                };
                d.child(
                    center()
                        .px(px(14.))
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .text_center()
                        .text_color(tint(0xffffff, 0.8))
                        .child(text)
                        .when(!hidden, |d| {
                            d.child(
                                div()
                                    .mt(px(7.))
                                    .font_weight(crate::MEDIUM)
                                    .text_color(rgb(0xffffff))
                                    .child(self.local("Retry")),
                            )
                        }),
                )
            })
            .when(idle, |d| {
                d.child(
                    center().child(
                        div()
                            .size(px(42.))
                            .rounded_full()
                            .bg(tint(0, 0.6))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icons::composer_action("play.fill", 28., 0xffffff)),
                    ),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(7.))
                        .bottom(px(7.))
                        .max_w(px(width * 0.75))
                        .px(px(7.))
                        .py(px(3.5))
                        .rounded(px(3.5))
                        .bg(tint(0, 0.6))
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .text_color(rgb(0xffffff))
                        .truncate()
                        .child(name),
                )
            })
            .when(player.is_none() && !hidden, |d| {
                d.role(gpui::Role::Button)
                    .aria_label(label)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.press_clip(&start, Kind::Video, cx);
                    }))
            });
        let app = cx.weak_entity();
        let held = target.clone();
        let frame = link_menu::on_hold_first(
            div().w(px(width)).child(frame),
            move |anchor, window, cx| {
                let Some(target) = held.clone() else {
                    return false;
                };
                app.update(cx, |app, cx| app.hold(target, anchor, window, cx))
                    .unwrap_or_default()
            },
        );
        div()
            .flex()
            .flex_col()
            .max_w_full()
            .child(frame)
            .children(target.and_then(|target| self.media_bar(target, cx)))
    }

    /// A sound or a video that the text of a message shows as if it were an image.
    pub(super) fn linked_clip(
        &self,
        row: &SharedString,
        shown: &transcript::Clip,
        radius: f32,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let transcript::Clip { key, name, kind } = shown;
        let clip = Clip::Linked(key.clone());
        if *kind == Kind::Video {
            let tile = Tile {
                clip,
                name: name.to_owned(),
                width: width.min(480.),
                radius,
                poster: None,
                target: Some(Target::Picture {
                    row: row.clone(),
                    key: key.to_owned(),
                }),
            };
            return self.video_tile(tile, cx);
        }
        let hosted = Asset::read(key).is_some();
        let (row, open, share) = (row.clone(), key.to_owned(), key.to_owned());
        let head = self
            .file_head(
                key.to_owned(),
                name.to_owned(),
                self.local("Audio"),
                false,
                cx,
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                app.clips.pause();
                if hosted {
                    app.open_asset(&open, &row, window, cx);
                } else {
                    cx.open_url(&open);
                }
            }));
        let app = cx.weak_entity();
        let head = link_menu::on_hold_first(div().flex().child(head), move |_, window, cx| {
            hosted
                && app
                    .update(cx, |app, cx| app.share_asset(&share, window, cx))
                    .is_ok()
        });
        self.file_frame()
            .child(head)
            .child(self.audio_controls(clip, cx))
    }
}
