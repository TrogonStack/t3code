//! Videos and sounds.
use super::bridge::{self, Event, Listener, Picture, Sound, View};
use super::preview::{Kind, Look, Want, address, can_save};
use super::viewer::Viewer;
use super::*;
use gpui::{Pixels, Task};
use std::ffi::CString;

const TALLEST: f32 = 480.;
const ACTIONS: f32 = 47.5;
const SKIP: f64 = 15.;

pub(super) struct Video {
    pub(super) view: Listener,
    address: Rc<CString>,
    poster: Option<Picture>,
    playing: bool,
    failed: bool,
    _poster: Task<()>,
}

impl Video {
    pub(super) fn new(url: &reqwest::Url, cx: &Context<App>) -> Option<Self> {
        let view = Listener::new(cx);
        let address = address(url)?;
        let (id, wanted) = (view.id, address.clone());
        let _poster = cx.spawn(async move |app, cx| {
            let Some(image) = bridge::poster(wanted, 1200.).await else {
                return;
            };
            super::picture::show(image, id, app, cx).await;
        });
        Some(Self {
            view,
            address,
            poster: None,
            playing: false,
            failed: false,
            _poster,
        })
    }

    pub(super) fn receive(&mut self, event: Event) {
        match event {
            Event::Shown(picture) => self.poster = picture,
            Event::Failed(_) => self.failed = true,
            _ => {}
        }
    }
}

pub(super) struct Audio {
    pub(super) sound: Sound,
    loaded: bool,
    playing: bool,
    at: f64,
    length: f64,
    failed: bool,
}

impl Audio {
    pub(super) fn new(url: &reqwest::Url, cx: &Context<App>) -> Option<Self> {
        Some(Self {
            sound: Sound::open(&address(url)?, cx),
            loaded: false,
            playing: false,
            at: 0.,
            length: 0.,
            failed: false,
        })
    }

    pub(super) fn receive(&mut self, event: Event) {
        match event {
            Event::Progress(at, length) => (self.at, self.length) = (at, length),
            Event::Loaded(length) => {
                self.loaded = true;
                self.length = length;
            }
            Event::Playing(playing) => self.playing = playing,
            Event::Failed(_) => {
                self.failed = true;
                self.playing = false;
            }
            _ => {}
        }
    }

    fn seek(&mut self, seconds: f64) {
        self.at = seconds.clamp(0., self.length.max(0.));
        self.sound.seek(self.at);
    }

    fn toggle(&mut self) {
        if !self.playing && self.at >= self.length {
            self.seek(0.);
        }
        self.sound.play(!self.playing);
    }
}

/// `m:ss`, as RN shows it.
fn timestamp(seconds: f64) -> String {
    let seconds = if seconds.is_finite() {
        seconds.max(0.) as u64
    } else {
        0
    };
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

impl App {
    fn with_audio(&mut self, action: impl FnOnce(&mut Audio), cx: &mut Context<Self>) {
        if let Some(Viewer {
            shown: Some(preview::Shown::Audio(audio)),
            ..
        }) = self.files.viewer()
        {
            action(audio);
            cx.notify();
        }
    }

    pub(super) fn audio_view(&self, audio: &Audio, top: Pixels, cx: &Context<Self>) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let skip = |id, label: &str, name, by: f64| {
            self.file_button(id, label, Look::Plain)
                .aria_label(self.local(name))
                .map(|button| {
                    if audio.loaded {
                        button.on_click(cx.listener(move |app, _, _, cx| {
                            app.with_audio(|audio| audio.seek(audio.at + by), cx);
                        }))
                    } else {
                        button.opacity(0.5)
                    }
                })
        };
        let label = if audio.playing {
            "Pause"
        } else if audio.loaded {
            "Play"
        } else {
            "Loading…"
        };
        let toggle = self
            .file_button("file-play", label, Look::Secondary)
            .map(|button| {
                if audio.loaded {
                    button.on_click(cx.listener(|app, _, _, cx| {
                        app.with_audio(Audio::toggle, cx);
                    }))
                } else {
                    button.opacity(0.5)
                }
            });
        div()
            .size_full()
            .pt(top)
            .px(px(21.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(17.5))
            .child(text(14., 20., p.muted).child(format!(
                "{} / {}",
                timestamp(audio.at),
                timestamp(audio.length)
            )))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(skip("file-skip-back", "−15s", "Back 15 seconds", -SKIP))
                    .child(toggle)
                    .child(skip("file-skip-forward", "+15s", "Forward 15 seconds", SKIP)),
            )
            .when(audio.failed, |d| {
                d.child(
                    text(14., 20., p.text)
                        .max_w_full()
                        .text_center()
                        .child(self.local("This audio could not be played. Try again or save it to open in another app.")),
                )
                .child(
                    self.file_button("file-retry", "Try again", Look::Secondary)
                        .on_click(cx.listener(|app, _, _, cx| app.retry_preview(cx))),
                )
            })
            .into_any_element()
    }

    fn play_video(&mut self, cx: &mut Context<Self>) {
        let fresh = Listener::new(cx);
        if let Some(Viewer {
            shown: Some(preview::Shown::Video(video)),
            ..
        }) = self.files.viewer()
        {
            if video.failed {
                video.view = fresh;
            }
            (video.playing, video.failed) = (true, false);
            cx.notify();
        }
    }

    pub(super) fn video_view(
        &self,
        viewer: &Viewer,
        video: Option<&Video>,
        top: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let screen = window.viewport_size();
        let below = f32::from(motion::bottom_inset(window, cx)).max(14.);
        let above = f32::from(top) + 14.;
        let room = (f32::from(screen.height) - above - below - ACTIONS).clamp(1., TALLEST);
        let widest = (f32::from(screen.width) - 28.).max(1.);
        let poster = video.and_then(|video| video.poster.as_ref());
        let ratio = poster.map_or(16. / 9., Picture::ratio);
        let height = (widest / ratio).min(room);
        let width = (height * ratio).min(widest);
        let name = viewer.heading("").0;
        let shade = gpui::black().opacity(0.6);
        let frame = div()
            .relative()
            .w(px(width))
            .h(px(height))
            .rounded(px(10.))
            .overflow_hidden()
            .bg(gpui::black());
        let frame = match video {
            Some(video) if video.failed => frame
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(gpui::white())
                .child(div().opacity(0.8).child(self.local("Video unavailable")))
                .child(
                    div()
                        .id("file-retry")
                        .role(gpui::Role::Button)
                        .min_h(px(44.))
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .child(self.local("Retry"))
                        .on_click(cx.listener(|app, _, _, cx| app.play_video(cx))),
                )
                .into_any_element(),
            Some(video) if video.playing => frame
                .child(
                    bridge::place(View::Video, video.view.id, &video.address)
                        .absolute()
                        .size_full(),
                )
                .into_any_element(),
            _ => {
                let frame = frame
                    .children(
                        poster.map(|poster| poster.element().absolute().inset_0().size_full()),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(match video {
                                None => self.spinner(20., 0xffffff, cx).into_any_element(),
                                Some(_) => div()
                                    .size(px(48.))
                                    .rounded_full()
                                    .bg(shade)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icons::feed("play.fill", 28., 0xffffff))
                                    .into_any_element(),
                            }),
                    )
                    .child(
                        div()
                            .absolute()
                            .right(px(7.))
                            .bottom(px(7.))
                            .max_w(gpui::relative(0.75))
                            .rounded(px(5.))
                            .bg(shade)
                            .px(px(7.))
                            .py(px(3.5))
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(gpui::white())
                            .truncate()
                            .child(name.clone()),
                    );
                let label = if video.is_some() {
                    self.local("Play {name}").replace("{name}", &name)
                } else {
                    self.local("Loading video")
                };
                let frame = self
                    .hold_file(frame, cx)
                    .id("file-video")
                    .role(gpui::Role::Button)
                    .aria_label(label);
                if video.is_some() {
                    frame
                        .on_click(cx.listener(|app, _, _, cx| app.play_video(cx)))
                        .into_any_element()
                } else {
                    frame.into_any_element()
                }
            }
        };
        div()
            .size_full()
            .bg(rgb(p.bg))
            .pt(px(above))
            .pb(px(below))
            .px(px(14.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(frame)
            .child(
                div()
                    .mt(px(3.5))
                    .w_full()
                    .flex()
                    .justify_end()
                    .items_center()
                    .children(can_save(viewer).then(|| self.save_pill(viewer, cx)))
                    .child(self.share_mark(viewer, cx)),
            )
            .into_any_element()
    }

    fn save_pill(&self, viewer: &Viewer, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let saving = matches!(&viewer.job, Some(job) if job.want == Want::Save);
        let (icon, label) = if saving {
            ("tray.and.arrow.down", "Saving…")
        } else if viewer.saved.is_some() {
            ("checkmark", "Saved")
        } else {
            ("tray.and.arrow.down", "Save")
        };
        div()
            .id("file-save")
            .role(gpui::Role::Button)
            .aria_label(self.local(if viewer.kind == Kind::Video {
                "Save video"
            } else {
                "Save image"
            }))
            .min_h(px(44.))
            .flex()
            .items_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.subtle_strong))
                    .px(px(10.5))
                    .py(px(5.25))
                    .child(if saving {
                        self.spinner(14., p.muted, cx).into_any_element()
                    } else {
                        icons::feed(icon, 14., p.text).into_any_element()
                    })
                    .child(
                        text(11., 15., p.text)
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.local(label)),
                    ),
            )
            .when(viewer.job.is_none(), |d| {
                d.on_click(cx.listener(|app, _, _, cx| app.start_file_job(Want::Save, cx)))
            })
    }

    fn share_mark(&self, viewer: &Viewer, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let sharing = matches!(&viewer.job, Some(job) if job.want == Want::Share);
        div()
            .id("file-share")
            .role(gpui::Role::Button)
            .aria_label(self.local("Share"))
            .size(px(44.))
            .flex()
            .items_center()
            .justify_center()
            .child(if sharing {
                self.spinner(16., p.muted, cx).into_any_element()
            } else {
                icons::feed("square.and.arrow.up", 16., p.muted).into_any_element()
            })
            .when(viewer.job.is_none(), |d| {
                d.on_click(cx.listener(|app, _, _, cx| app.start_file_job(Want::Share, cx)))
            })
    }
}
