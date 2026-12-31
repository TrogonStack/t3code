use super::{
    terminal::{Screen, Shown},
    *,
};
use crate::net::feed::{Answer, Ask};

/// How far from its end the output still follows new lines.
const FOLLOW_SLACK: f32 = 8.;
const HEIGHT: f32 = 210.;

/// What an open command has printed, which its server keeps telling.
pub(super) struct Stream {
    epoch: u64,
    screen: Screen,
    shown: Option<(bool, Shown)>,
    told: bool,
    running: bool,
    error: Option<String>,
    scroll: gpui::ScrollHandle,
    _reader: gpui::Task<()>,
}

impl App {
    pub(super) fn streams_output(&self, activity: &Activity) -> bool {
        activity.kind == Act::Command
            && self
                .media_scope()
                .and_then(|(env, _)| env.info.as_ref())
                .is_some_and(|info| info.streams_output)
    }

    /// Listens to the open commands, also again after the connection was lost, and to no others.
    pub(in crate::app) fn follow_outputs(&mut self, cx: &mut Context<Self>) {
        if self.work.open.is_empty() && self.work.streams.is_empty() {
            return;
        }
        let Some((env, thread)) = self.media_scope() else {
            return;
        };
        let (epoch, thread) = (env.access.epoch, thread.to_owned());
        let mut wanted = HashMap::new();
        for shown in &self.work.rows {
            let items = match &shown.row {
                Row::Details(items) => items.as_slice(),
                Row::Step { item, .. } => std::slice::from_ref(item),
                _ => continue,
            };
            for item in items {
                if self.work.open.contains(&item.id) && self.streams_output(&item.activity) {
                    wanted.insert(item.id.clone(), shown.entry.id.clone());
                }
            }
        }
        self.work.streams.retain(|id, _| wanted.contains_key(id));
        for (id, row) in wanted {
            let held = self.work.streams.get(&id);
            if held.is_none_or(|stream| stream.epoch != epoch) {
                self.follow_output(id, row, epoch, thread.clone(), cx);
            }
        }
    }

    fn follow_output(
        &mut self,
        id: String,
        row: String,
        epoch: u64,
        thread: String,
        cx: &mut Context<Self>,
    ) {
        let (reply, answers) = async_channel::unbounded();
        let ask = Ask::Output {
            thread,
            item: id.clone(),
        };
        if !self.ask_feed(ask, reply) {
            return;
        }
        let item = id.clone();
        let reader = cx.spawn(async move |this, cx| {
            while let Ok(answer) = answers.recv().await {
                let mut answers = vec![answer]
                    .into_iter()
                    .chain(std::iter::from_fn(|| answers.try_recv().ok()));
                let told = this.update(cx, |app, cx| {
                    let light = app.settings.prefs.appearance.is_light();
                    if let Some(stream) = app.work.streams.get_mut(&item) {
                        answers.by_ref().for_each(|answer| stream.receive(answer));
                        stream.shown = Some((light, stream.screen.show(light)));
                        app.remeasure_row(&row);
                        cx.notify();
                    }
                });
                if told.is_err() {
                    return;
                }
            }
        });
        let old = self.work.streams.remove(&id);
        let stream = Stream {
            epoch,
            told: old.as_ref().is_some_and(|old| old.told),
            running: true,
            error: None,
            scroll: gpui::ScrollHandle::new(),
            _reader: reader,
            shown: None,
            screen: old.map(|old| old.screen).unwrap_or_default(),
        };
        stream.scroll.scroll_to_bottom();
        self.work.streams.insert(id, stream);
    }

    pub(super) fn stream_view(&mut self, id: &str) -> Option<gpui::AnyElement> {
        let p = self.settings.prefs.appearance.palette();
        let light = self.settings.prefs.appearance.is_light();
        let mono = self.settings.prefs.appearance.mono();
        let plain = self.settings.prefs.appearance.font();
        let part = || {
            div()
                .pt(px(5.25))
                .font_family(mono)
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(rgb(p.muted))
        };
        let loading = self.local("Loading output…");
        let failed = self.local("Couldn't load output: {error}");
        let empty = self.local("No output.");
        let earlier = self.local("Earlier output not shown");
        let Some(stream) = self.work.streams.get_mut(id) else {
            return Some(part().child(loading).into_any_element());
        };
        if stream.screen.is_empty() {
            let message = match &stream.error {
                Some(error) => failed.replace("{error}", error),
                None if !stream.told => loading,
                None if stream.running => return None,
                None => empty,
            };
            return Some(part().child(message).into_any_element());
        }
        if stream.shown.as_ref().is_none_or(|(look, _)| *look != light) {
            stream.shown = Some((light, stream.screen.show(light)));
        }
        let (_, (text, spans)) = stream.shown.as_ref()?;
        let text = gpui::StyledText::new(text.clone()).with_highlights(spans.iter().cloned());
        let (scroll, truncated) = (stream.scroll.clone(), stream.screen.truncated);
        let name = format!("output-{id}");
        let scroller = div()
            .id(SharedString::from(name.clone()))
            .debug_selector(move || name)
            .max_h(px(HEIGHT))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .pr(px(8.))
            .when(truncated, |d| {
                d.child(
                    div()
                        .pb(px(1.75))
                        .font_family(plain)
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .child(earlier),
                )
            })
            .child(text);
        Some(part().child(scroller).into_any_element())
    }
}

impl Stream {
    fn receive(&mut self, answer: Answer) {
        match answer {
            Answer::Item(frame) => {
                let at_end = {
                    let below = self.scroll.max_offset().y + self.scroll.offset().y;
                    below <= px(FOLLOW_SLACK)
                };
                if frame["kind"] == "replace" {
                    self.screen = Screen::default();
                }
                self.screen.feed(frame["text"].as_str().unwrap_or_default());
                self.screen.truncated |= frame["truncated"] == true;
                self.running = frame["running"] == true;
                (self.told, self.error) = (true, None);
                if at_end {
                    self.scroll.scroll_to_bottom();
                }
            }
            Answer::Failed(error) => self.error = Some(error),
            Answer::Done(_) => {}
        }
    }
}
