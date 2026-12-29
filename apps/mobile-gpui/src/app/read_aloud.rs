//! Reads a reply aloud, with a voice of the phone or speech that an environment makes.
use super::transcript::{
    spoken::{Lit, Speech, formulas},
    spotlight,
};
use super::*;
use crate::icons;
use crate::net::thread_calls::{Answer, Method};
use gpui::{AnimationExt as _, AsyncApp, Div, Task, WeakEntity};
use serde_json::{Value, json};
use std::{collections::HashMap, ops::Range, rc::Rc, time::Duration, time::Instant};

pub(super) mod player;
mod timing;

use player::{Player, Sound};
use timing::Timing;

const TICK: Duration = Duration::from_millis(50);
const RESTING: Duration = Duration::from_millis(300);
/// How long the feed is left alone after the user scrolled it.
const HANDS_OFF: Duration = Duration::from_secs(3);
const BARS: usize = 24;
pub(super) const SPEEDS: [f32; 4] = [0.75, 1., 1.25, 1.5];
/// The sample in Settings, which is no message.
const PREVIEW: &str = "preview";
const UNREADABLE: &str = "Could not read this response.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Provider {
    #[default]
    Off,
    System,
    Local,
    Xai,
    OpenRouter,
    ElevenLabs,
}

impl Provider {
    pub fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::System => "system",
            Self::Local => "local",
            Self::Xai => "xai",
            Self::OpenRouter => "openrouter",
            Self::ElevenLabs => "elevenlabs",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::System => "System voices",
            Self::Local => "Local model",
            Self::Xai => "Grok TTS",
            Self::OpenRouter => "OpenRouter",
            Self::ElevenLabs => "ElevenLabs",
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub provider: Provider,
    /// The address of the environment that makes the speech.
    pub environment: Option<String>,
    pub model: String,
    pub voice: String,
    pub speed: f32,
    pub skip_code: bool,
    pub background: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            provider: Provider::Off,
            environment: None,
            model: String::new(),
            voice: String::new(),
            speed: 1.,
            skip_code: true,
            background: true,
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    reading: Option<Reading>,
    scrolled: Option<Instant>,
    warmed: Option<(String, String, Instant)>,
    warming: Option<async_channel::Receiver<Answer>>,
    pub panel: settings::read_aloud::State,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Status {
    Loading,
    Playing,
    Paused,
}

struct Reading {
    id: SharedString,
    settings: Preferences,
    speech: Option<Rc<Speech>>,
    catalog: Option<Rc<Value>>,
    paused: bool,
    status: Status,
    spoken_at: usize,
    chunk: Option<Chunk>,
    lit: Option<Lit>,
    meter: [f32; BARS],
    level: f32,
    ticks: u32,
    _task: Task<()>,
}

/// A part of the speech that is heard in one go.
struct Chunk {
    range: Range<usize>,
    /// The character it starts to sound at. What comes before only gave the voice its context.
    from: usize,
    player: Player,
    made: Option<Made>,
}

/// What an environment made.
struct Made {
    token: String,
    timing: Timing,
    speed: f32,
    in_file: bool,
    _follow: Task<()>,
}

enum Beat {
    After(Duration),
    Over,
    Failed,
}

fn system_rate(speed: f32) -> f32 {
    let rate = if speed > 1. {
        1. + (speed.min(4.) - 1.) / 3.
    } else {
        speed
    };
    rate * 0.5
}

/// The number in a speed the way the app's language writes it.
pub(super) fn speed_label(speed: f32, lang: &str) -> String {
    let number = speed.to_string();
    let comma = !matches!(lang, "en" | "zh" | "ja" | "ko");
    let number = if comma {
        number.replace('.', ",")
    } else {
        number
    };
    format!("{number}×")
}

fn applies_speed(catalog: &Value, model: &str) -> bool {
    let models = catalog["models"].as_array();
    let model = models.and_then(|all| all.iter().find(|entry| entry["id"] == model));
    model
        .and_then(|entry| entry["speedAppliedByProvider"].as_bool())
        .unwrap_or(catalog["speedAppliedByProvider"] == true)
}

impl App {
    /// The place being read in a reply, once its words can be tapped.
    pub(super) fn reading(&self, row: &SharedString) -> Option<Option<Lit>> {
        let reading = self.aloud.reading.as_ref()?;
        (reading.id == *row && reading.speech.is_some()).then_some(reading.lit)
    }

    pub(super) fn stop_reading(&mut self, cx: &mut Context<Self>) {
        if self.aloud.reading.take().is_some() {
            spotlight::forget(cx);
            cx.notify();
        }
    }

    /// Leaves without a context, for a thread that is closed.
    pub(super) fn drop_reading(&mut self) {
        self.aloud.reading = None;
    }

    pub(super) fn stop_preview(&mut self) {
        if self.previews() {
            self.aloud.reading = None;
        }
    }

    pub(super) fn previews(&self) -> bool {
        let reading = self.aloud.reading.as_ref();
        reading.is_some_and(|reading| reading.id == PREVIEW)
    }

    pub(super) fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.previews() {
            self.stop_reading(cx);
        } else {
            self.toggle_reading(PREVIEW, cx);
        }
    }

    fn pause_reading(&mut self, cx: &mut Context<Self>) {
        if let Some(reading) = &mut self.aloud.reading {
            reading.paused = true;
            reading.status = Status::Paused;
            if let Some(chunk) = &reading.chunk {
                chunk.player.play(false);
            }
            cx.notify();
        }
    }

    fn resume_reading(&mut self, cx: &mut Context<Self>) {
        if self.sound_is_taken() {
            return self.report(
                self.local("Could not read aloud"),
                self.local("Finish recording before reading aloud."),
                cx,
            );
        }
        self.clips.pause();
        if let Some(reading) = &mut self.aloud.reading {
            reading.paused = false;
            reading.status = Status::Loading;
            if let Some(chunk) = &reading.chunk {
                chunk.player.play(true);
                reading.status = Status::Playing;
            }
            cx.notify();
        }
    }

    fn sound_is_taken(&self) -> bool {
        self.dictating()
    }

    pub(super) fn toggle_reading(&mut self, id: &str, cx: &mut Context<Self>) {
        crate::phone::selection_tick();
        if let Some(reading) = self.aloud.reading.as_ref().filter(|r| r.id == id) {
            return match reading.status {
                Status::Paused => self.resume_reading(cx),
                _ => self.stop_reading(cx),
            };
        }
        self.stop_reading(cx);
        spotlight::forget(cx);
        if self.sound_is_taken() {
            return self.reading_failed("Finish recording before reading aloud.", cx);
        }
        self.clips.pause();
        self.aloud.scrolled = None;
        self.aloud.reading = Some(Reading {
            id: id.to_owned().into(),
            settings: self.settings.prefs.read_aloud.clone(),
            speech: None,
            catalog: None,
            paused: false,
            status: Status::Loading,
            spoken_at: 0,
            chunk: None,
            lit: None,
            meter: [0.; BARS],
            level: 0.,
            ticks: 0,
            _task: Task::ready(()),
        });
        let app = cx.weak_entity();
        self.scroll.set_scroll_handler(move |_, _, cx| {
            let _ = app.update(cx, |app, _| app.aloud.scrolled = Some(Instant::now()));
        });
        self.read_on(0, cx);
    }

    /// Reads from a character, in place of whatever is heard now.
    fn read_on(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.aloud.reading else {
            return;
        };
        reading.chunk = None;
        reading.spoken_at = at;
        reading.status = if reading.paused {
            Status::Paused
        } else {
            Status::Loading
        };
        reading._task = cx.spawn(async move |this, cx| {
            let result = speak(&this, at, cx).await;
            let _ = this.update(cx, |app, cx| match result {
                Ok(()) => app.stop_reading(cx),
                Err(message) => {
                    app.stop_reading(cx);
                    app.report(app.local("Could not read aloud"), message, cx);
                }
            });
        });
        cx.notify();
    }

    fn reading_failed(&mut self, message: &str, cx: &mut Context<Self>) {
        self.report(self.local("Could not read aloud"), self.local(message), cx);
    }

    /// Reads from a tapped word.
    pub(super) fn read_from(
        &mut self,
        row: &SharedString,
        seat: u32,
        byte: usize,
        cx: &mut Context<Self>,
    ) {
        let taken = self.sound_is_taken();
        let Some(reading) = self.aloud.reading.as_mut().filter(|r| r.id == *row) else {
            return;
        };
        let Some(speech) = reading.speech.clone() else {
            return;
        };
        let Some(at) = speech.word_at(seat, byte) else {
            return;
        };
        if taken {
            return self.reading_failed("Finish recording before reading aloud.", cx);
        }
        let at = speech.word(at).start;
        reading.paused = false;
        self.aloud.scrolled = None;
        if let Some(chunk) = &reading.chunk
            && (chunk.from..chunk.range.end).contains(&at)
            && let Some(made) = &chunk.made
            && let Some(seconds) = made
                .timing
                .seconds_at(speech.wide(at) - speech.wide(chunk.range.start))
        {
            chunk.player.seek(seconds);
            reading.spoken_at = at;
            return self.resume_reading(cx);
        }
        self.read_on(at, cx);
    }

    pub(super) fn set_reading_speed(&mut self, speed: f32, cx: &mut Context<Self>) {
        crate::phone::selection_tick();
        self.settings.prefs.read_aloud.speed = speed;
        self.save_preferences(cx);
        let Some(reading) = &mut self.aloud.reading else {
            return;
        };
        if reading.settings.speed == speed {
            return;
        }
        reading.settings.speed = speed;
        let made = reading.chunk.as_ref().and_then(|chunk| {
            let made = chunk.made.as_ref().filter(|made| made.in_file)?;
            Some((&chunk.player, made.speed))
        });
        if let Some((player, base)) = made {
            player.rate(speed / base);
            cx.notify();
        } else if reading.speech.is_some() {
            let at = reading.spoken_at;
            self.read_on(at, cx);
        }
    }

    pub(super) fn speed_items(&self) -> Vec<popup::Item> {
        let lang = self.language();
        SPEEDS
            .iter()
            .map(|speed| {
                let label = speed_label(*speed, lang);
                let selected = *speed == self.settings.prefs.read_aloud.speed;
                popup::Item::choice(format!("speed-{speed}"), label, selected)
            })
            .collect()
    }

    pub(super) fn choose_speed(&mut self, id: &str, cx: &mut Context<Self>) {
        let speed = id.strip_prefix("speed-").and_then(|s| s.parse().ok());
        if let Some(speed) = speed {
            self.set_reading_speed(speed, cx);
        }
    }

    fn speech_env(&self) -> Option<&Environment> {
        let base = self.settings.prefs.read_aloud.environment.as_ref()?;
        let known =
            |env: &&Environment| env.base == *base && env.status == crate::app::Status::Connected;
        self.environments.iter().find(known)
    }

    pub(super) fn ask_speech(
        &self,
        base: Option<&str>,
        request: Value,
    ) -> Option<async_channel::Receiver<Answer>> {
        let env = self
            .environments
            .iter()
            .find(|env| Some(&*env.base) == base)?;
        self.call_on(env.id, Method::Voice, request)
    }

    /// Loads the local model of the environment while replies are on screen, so that the first one
    /// is heard sooner.
    pub(super) fn warm_reading(&mut self) {
        let prefs = &self.settings.prefs.read_aloud;
        if prefs.provider != Provider::Local {
            return;
        }
        let (Some(env), model) = (self.speech_env(), prefs.model.clone()) else {
            return;
        };
        let base = env.base.clone();
        let warm = self.aloud.warmed.as_ref().is_some_and(|(at, of, when)| {
            *at == base && *of == model && when.elapsed() < Duration::from_secs(240)
        });
        if !warm {
            let path = "/api/voice/synthesis/local/prepare";
            let request = json!({"path": path, "body": {"model": model}, "seconds": 120});
            if let Some(answer) = self.ask_speech(Some(&base), request) {
                // The answer says nothing, but dropping its receiver would end the request.
                self.aloud.warmed = Some((base, model, Instant::now()));
                self.aloud.warming = Some(answer);
            }
        }
    }

    /// Keeps up with the player: the word heard, its loudness, and when it stopped by itself.
    fn follow_sound(&mut self, cx: &mut Context<Self>) -> Beat {
        let taken = self.sound_is_taken() || self.clips.plays();
        let still = motion::reduce_motion(cx);
        let Some(reading) = &mut self.aloud.reading else {
            return Beat::Over;
        };
        let (Some(chunk), Some(speech)) = (&reading.chunk, &reading.speech) else {
            return Beat::Over;
        };
        let (sound, at) = chunk.player.state();
        let status = match sound {
            Sound::Failed => return Beat::Failed,
            Sound::Over => return Beat::Over,
            Sound::Still => Status::Paused,
            Sound::Plays => Status::Playing,
            Sound::Waits if reading.status == Status::Playing => Status::Playing,
            Sound::Waits => Status::Loading,
        };
        if taken && status != Status::Paused {
            self.pause_reading(cx);
            return Beat::After(RESTING);
        }
        reading.paused = status == Status::Paused;
        let start = speech.wide(chunk.range.start);
        let word = match &chunk.made {
            None => Some(speech.word(speech.narrow(speech.wide(chunk.from) + at as usize))),
            Some(made) => made.timing.word_at(at).map(|word| {
                speech.narrow(start + word.units.start)..speech.narrow(start + word.units.end)
            }),
        };
        if let Some(word) = &word {
            reading.spoken_at = word.start.max(chunk.from);
        }
        let lit = match word {
            Some(word) => speech.lit(word),
            None => reading.lit,
        };
        let mut changed = reading.status != status || reading.lit != lit;
        reading.status = status;
        reading.lit = lit;
        reading.ticks = reading.ticks.wrapping_add(1);
        // Ten steps a second look alive, and each one draws the whole screen.
        if !still && status == Status::Playing && reading.ticks.is_multiple_of(2) {
            let target = chunk
                .made
                .as_ref()
                .map_or(0., |made| made.timing.level_at(at));
            let fall = if target > reading.level { 75. } else { 200. };
            let level = target + (reading.level - target) * (-100f32 / fall).exp();
            if (level - reading.level).abs() > 0.001 || reading.meter.iter().any(|l| *l > 0.01) {
                reading.meter.rotate_left(1);
                if let Some(last) = reading.meter.last_mut() {
                    *last = level;
                }
                reading.level = level;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
        Beat::After(if status == Status::Paused {
            RESTING
        } else {
            TICK
        })
    }

    /// The part of the feed that no header or composer covers, as its top and height.
    fn reading_view(&self) -> (f32, f32) {
        let bounds = self.scroll.viewport_bounds();
        let (top, bottom) = self.work.insets.get();
        let height = f32::from(bounds.size.height) - top - bottom;
        (f32::from(bounds.top()) + top, height)
    }

    /// Where the line being read is now, as its top and height.
    fn line_read(&self, cx: &gpui::App) -> Option<(f32, f32)> {
        let spot = spotlight::last(cx)?;
        let moved = self.scroll.scroll_px_offset_for_scrollbar().y - spot.scrolled;
        Some((
            f32::from(spot.bounds.top() + moved),
            f32::from(spot.bounds.size.height),
        ))
    }

    /// Tells whether the line being read is above or below what the feed shows.
    fn reading_away(&self, cx: &gpui::App) -> Option<bool> {
        let (view, height) = self.reading_view();
        let (top, line) = self.line_read(cx)?;
        if top + line < view {
            Some(true)
        } else {
            (top > view + height).then_some(false)
        }
    }

    /// Keeps the line being read on screen, unless the user has just scrolled away from it.
    pub(super) fn follow_reading(&mut self, cx: &mut Context<Self>) {
        let away = self.reading_away(cx).is_some();
        if let Some(at) = self.aloud.scrolled {
            if at.elapsed() < HANDS_OFF || away {
                return cx.notify();
            }
            self.aloud.scrolled = None;
        }
        let ((view, height), Some((top, line))) = (self.reading_view(), self.line_read(cx)) else {
            return;
        };
        if top < view + height * 0.2 || top + line > view + height * 0.8 {
            self.bring_line(top, view + height * 0.4, cx);
        }
    }

    fn bring_line(&mut self, top: f32, target: f32, cx: &mut Context<Self>) {
        if (top - target).abs() >= 1. {
            self.scroll.scroll_by(px(top - target));
            cx.notify();
        }
    }

    fn jump_to_reading(&mut self, cx: &mut Context<Self>) {
        crate::phone::selection_tick();
        self.aloud.scrolled = None;
        let (view, height) = self.reading_view();
        if let Some((top, _)) = self.line_read(cx) {
            self.bring_line(top, view + height * 0.4, cx);
        }
    }

    pub(super) fn read_button(&self, id: &str, cx: &Context<Self>) -> Option<gpui::Stateful<Div>> {
        if self.settings.prefs.read_aloud.provider == Provider::Off {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        let status = self.aloud.reading.as_ref().filter(|r| r.id == id);
        let label = match status.map(|reading| reading.status) {
            None => "Read aloud",
            Some(Status::Loading) => "Cancel speech generation",
            Some(Status::Playing) => "Stop reading",
            Some(Status::Paused) => "Resume reading",
        };
        let color = if status.is_some() { p.text } else { p.tertiary };
        let row = id.to_owned();
        Some(
            conversation::meta_button(
                format!("read-{id}"),
                self.local(label),
                icons::feed("speaker.wave.2", 13., color),
            )
            .size(px(24.5))
            .on_click(cx.listener(move |app, _, _, cx| app.toggle_reading(&row, cx))),
        )
    }

    /// The player above the composer.
    pub(super) fn reading_bar(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let reading = self.aloud.reading.as_ref()?;
        let p = self.settings.prefs.appearance.palette();
        let still = motion::reduce_motion(cx);
        let button = |id: &'static str, label: String| {
            div()
                .id(id)
                .debug_selector(|| id.into())
                .role(gpui::Role::Button)
                .aria_label(label)
                .size(px(38.5))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
        };
        let lead = match reading.status {
            Status::Loading => div()
                .size(px(38.5))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(self.spinner(16., p.muted, cx))
                .into_any_element(),
            Status::Playing => button("reading-pause", self.local("Pause reading"))
                .child(icons::feed("pause.fill", 13., p.tertiary))
                .on_click(cx.listener(|app, _, _, cx| {
                    crate::phone::selection_tick();
                    app.pause_reading(cx);
                }))
                .into_any_element(),
            Status::Paused => button("reading-resume", self.local("Resume reading"))
                .child(icons::feed("play.fill", 13., p.tertiary))
                .on_click(cx.listener(|app, _, _, cx| {
                    crate::phone::selection_tick();
                    app.resume_reading(cx);
                }))
                .into_any_element(),
        };
        let text = |label: String| {
            div()
                .min_w_0()
                .truncate()
                .text_size(px(14.))
                .line_height(px(19.))
                .font_weight(crate::MEDIUM)
                .text_color(rgb(p.text))
                .child(label)
        };
        let title = match self.reading_away(cx) {
            Some(above) if reading.lit.is_some() => div()
                .id("reading-jump")
                .debug_selector(|| "reading-jump".into())
                .role(gpui::Role::Button)
                .aria_label(self.local("Jump to current"))
                .h_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(3.5))
                .child(icons::feed(
                    if above { "arrow.up" } else { "arrow.down" },
                    12.,
                    p.text,
                ))
                .child(text(self.local("Jump to current")))
                .on_click(cx.listener(|app, _, _, cx| app.jump_to_reading(cx)))
                .into_any_element(),
            _ => text(self.local(match reading.status {
                Status::Loading => "Preparing to read",
                Status::Playing => "Reading aloud",
                Status::Paused => "Paused",
            }))
            .into_any_element(),
        };
        let plays = reading.status == Status::Playing;
        let wave = div()
            .h(px(16.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(1.75))
            .children(reading.meter.iter().map(|level| {
                let level = if plays { *level } else { 0. };
                let height = if still { 0.4 } else { level.clamp(0.2, 1.) };
                div()
                    .w(px(1.75))
                    .h(px(16. * height))
                    .rounded_full()
                    .bg(rgb(p.text))
                    .opacity(0.3 + 0.55 * level.min(1.))
            }));
        let speed = speed_label(reading.settings.speed, self.language());
        let label = self
            .local("Playback speed: {speed}×")
            .replace("{speed}×", &speed);
        let speed = self.opens_popup(
            button("reading-speed", label)
                .w(px(59.5))
                .justify_end()
                .gap(px(3.5))
                .text_size(px(14.))
                .line_height(px(19.))
                .font_weight(crate::MEDIUM)
                .text_color(rgb(p.text))
                .child(speed)
                .child(icons::feed("chevron.down", 10., p.muted)),
            popup::Kind::Speed,
            false,
            cx,
        );
        let bar = div()
            .debug_selector(|| "reading-bar".into())
            .h(px(38.5 + 4.))
            .px(px(3.5))
            .flex()
            .items_center()
            .map(|d| self.composer_surface(d, 22.))
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(title),
            )
            .child(wave)
            .child(speed)
            .child(
                button("reading-stop", self.local("Stop reading"))
                    .child(icons::feed("stop.fill", 13., p.tertiary))
                    .on_click(cx.listener(|app, _, _, cx| {
                        crate::phone::selection_tick();
                        app.stop_reading(cx);
                    })),
            );
        let bar = div().px(px(10.5)).pb(px(7.)).child(bar);
        Some(if still {
            bar.into_any_element()
        } else {
            bar.with_animation(
                "reading-bar-in",
                gpui::Animation::new(Duration::from_millis(180)),
                |bar, shown| bar.opacity(shown),
            )
            .into_any_element()
        })
    }

    /// Why an environment did not make speech, in the app's language.
    fn speech_refusal(
        &self,
        answer: Result<Answer, async_channel::RecvError>,
    ) -> Result<Value, String> {
        let failure = match answer {
            Ok(Ok(value)) => return Ok(value),
            Ok(Err(failure)) => failure,
            Err(_) => return Err(self.local(UNREADABLE)),
        };
        let provider = self.aloud.reading.as_ref().map(|r| r.settings.provider);
        let name = provider.map_or("", Provider::label);
        let known = failure.tag.as_deref() == Some("SpeechSynthesisError");
        let message = match failure.message.as_str() {
            _ if !known => UNREADABLE,
            "missing-key" => "Add your {name} API key in Settings → Voice.",
            "unreadable-key" => {
                "Unlock the API key vault on the selected environment. No text was sent to {name}."
            }
            "key-changed" => "The {name} API key changed. Start reading again.",
            "rejected-key" => "{name} rejected the API key. Check its permissions and billing.",
            "rate-limit" => "{name} reached a usage limit. Try again later.",
            "model-unavailable" => "Choose an available {name} speech model in Settings → Voice.",
            "missing-model" => "Download a local speech model in Settings → Voice.",
            _ => "{name} could not generate speech. Try again later.",
        };
        Err(self.local(message).replace("{name}", &self.local(name)))
    }

    /// Asks for the words of the formulas in the reply being read.
    fn ask_formulas(&mut self) -> Option<(Vec<String>, async_channel::Receiver<Answer>)> {
        let blocks = self.reading_blocks()?;
        let found = formulas(&blocks);
        let base = self.settings.prefs.read_aloud.environment.clone();
        let base = base.or_else(|| {
            let owner = self.opened()?.owner;
            let env = self.environments.iter().find(|env| env.id == owner)?;
            Some(env.base.clone())
        });
        if found.is_empty() {
            return None;
        }
        let asked: Vec<_> = found.iter().take(1000).collect();
        let list: Vec<_> = asked
            .iter()
            .map(|(tex, display)| json!({"tex": tex, "display": display}))
            .collect();
        let request = json!({
            "path": "/api/voice/synthesis/math",
            "body": {"formulas": list, "language": self.language()},
        });
        let answer = self.ask_speech(base.as_deref(), request)?;
        Some((
            asked.into_iter().map(|(tex, _)| tex.clone()).collect(),
            answer,
        ))
    }
}

type Heard<T> = Result<T, String>;

/// Reads until the reply is over, or answers why it could not in the app's language.
async fn speak(app: &WeakEntity<App>, at: usize, cx: &mut AsyncApp) -> Heard<()> {
    macro_rules! with {
        ($body:expr) => {
            match app.update(cx, $body) {
                Ok(value) => value,
                Err(_) => return Ok(()),
            }
        };
    }
    let speech = match with!(|app: &mut App, _| app.aloud.reading.as_ref()?.speech.clone()) {
        Some(speech) => speech,
        None => {
            let mut words = HashMap::new();
            if let Some((formulas, answer)) = with!(|app: &mut App, _| app.ask_formulas())
                && let Ok(Ok(answer)) = answer.recv().await
            {
                let said = answer["words"].as_array().into_iter().flatten();
                for (tex, said) in formulas.into_iter().zip(said) {
                    if let Some(said) = said.as_str() {
                        words.insert(tex, said.to_owned());
                    }
                }
            }
            let speech = with!(|app: &mut App, cx: &mut Context<App>| {
                let blocks = app.reading_blocks()?;
                let reading = app.aloud.reading.as_mut()?;
                let speech = Rc::new(Speech::new(&blocks, reading.settings.skip_code, &words));
                reading.speech = Some(speech.clone());
                cx.notify();
                Some(speech)
            });
            match speech {
                Some(speech) => speech,
                None => return Ok(()),
            }
        }
    };
    let Some(settings) =
        with!(|app: &mut App, _| Some(app.aloud.reading.as_ref()?.settings.clone()))
    else {
        return Ok(());
    };
    let (start, limit) = if settings.provider == Provider::System {
        (at, 3500)
    } else {
        (if at > 0 { speech.sentence_start(at) } else { 0 }, 32000)
    };
    for range in speech.pieces(start, limit) {
        if range.end <= at {
            continue;
        }
        let from = at.max(range.start);
        if settings.provider == Provider::System {
            with!(|app: &mut App, _| app.say(&speech, from..range.end));
        } else {
            make(app, &speech, range, from, cx).await?;
        }
        loop {
            let beat = with!(|app: &mut App, cx: &mut Context<App>| app.follow_sound(cx));
            match beat {
                Beat::After(wait) => cx.background_executor().timer(wait).await,
                Beat::Over => break,
                Beat::Failed => {
                    return Err(with!(
                        |app: &mut App, _| app.local("Could not play the generated speech.")
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Has the environment make a part of the speech, and starts to play it.
async fn make(
    app: &WeakEntity<App>,
    speech: &Rc<Speech>,
    range: Range<usize>,
    from: usize,
    cx: &mut AsyncApp,
) -> Heard<()> {
    let gone = |_| String::new();
    let catalog = app.update(cx, |app, _| app.aloud.reading.as_ref()?.catalog.clone());
    let catalog = match catalog.map_err(gone)? {
        Some(catalog) => catalog,
        None => {
            let asked = |app: &mut App, _: &mut Context<App>| {
                let id = app.reading_prefs().provider.id();
                app.ask_reading(json!({"path": format!("/api/voice/synthesis/{id}/models")}))
            };
            let answer = app.update(cx, asked).map_err(gone)??.recv().await;
            let catalog = app
                .update(cx, |app, _| app.speech_refusal(answer))
                .map_err(gone)??;
            if let Some(error) = catalog["error"].as_str() {
                return Err(error.to_owned());
            }
            let catalog = Rc::new(catalog);
            let kept = catalog.clone();
            let _ = app.update(cx, |app, _| {
                app.aloud.reading.as_mut()?.catalog = Some(kept);
                Some(())
            });
            catalog
        }
    };
    let text = speech.text(range.clone());
    let said = text.clone();
    let lead = speech.wide(from) - speech.wide(range.start);
    let (answer, speed) = app
        .update(cx, |app, _| {
            let prefs = app.reading_prefs();
            let model = Some(prefs.model.as_str()).filter(|model| !model.is_empty());
            let model = model
                .or(catalog["defaultModel"].as_str())
                .unwrap_or_default();
            let mut body = json!({
                "text": text,
                "model": model,
                "voice": prefs.voice,
                "speed": prefs.speed,
                "language": "auto",
            });
            if lead > 0 {
                body["from"] = json!(lead);
            }
            let path = format!("/api/voice/synthesis/{}/stream", prefs.provider.id());
            let speed = if applies_speed(&catalog, model) {
                prefs.speed
            } else {
                1.
            };
            let request = json!({"path": path, "body": body, "seconds": 130});
            Ok::<_, String>((app.ask_reading(request)?, speed))
        })
        .map_err(gone)??;
    let answer = answer.recv().await;
    let (token, source, file) = app
        .update(cx, |app, _| {
            let answer = app.speech_refusal(answer)?;
            let token = answer["token"].as_str().unwrap_or_default().to_owned();
            let safe: String = url::form_urlencoded::byte_serialize(token.as_bytes()).collect();
            let path = format!("/api/voice/synthesis/audio?token={safe}");
            // AVPlayer plays a stream of unknown length at its own speed only, so any other needs
            // the whole sound first.
            let file = (app.reading_prefs().speed - speed)
                .abs()
                .gt(&0.001)
                .then(|| app.ask_reading(json!({"path": path, "save": true, "seconds": 300})))
                .transpose()?;
            let base = app.reading_prefs().environment.clone().unwrap_or_default();
            Ok::<_, String>((token, format!("{base}{path}"), file))
        })
        .map_err(gone)??;
    let in_file = file.is_some();
    let source = match file {
        Some(file) => {
            let answer = file.recv().await;
            let path = app
                .update(cx, |app, _| app.speech_refusal(answer))
                .map_err(gone)??;
            path.as_str().unwrap_or_default().to_owned()
        }
        None => source,
    };
    app.update(cx, |app, cx| {
        let artist = app.local("Read aloud");
        let taken = app.sound_is_taken();
        let failed = app.local("Could not play the generated speech.");
        let Some(reading) = &mut app.aloud.reading else {
            return Err(failed);
        };
        let rate = reading.settings.speed / speed;
        let background = reading.settings.background;
        let player = Player::open(&source, in_file, &artist, rate, background).ok_or(failed)?;
        if !reading.paused && !taken {
            player.play(true);
        }
        let follow = follow_words(token.clone(), said, cx);
        reading.chunk = Some(Chunk {
            range,
            from,
            player,
            made: Some(Made {
                token,
                timing: Timing::default(),
                speed,
                in_file,
                _follow: follow,
            }),
        });
        Ok(())
    })
    .map_err(gone)?
}

/// Learns when each word of a sound is heard while the environment still makes it.
fn follow_words(token: String, text: String, cx: &mut Context<App>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        let mut after = (0, 0);
        loop {
            let answer = this.update(cx, |app, _| {
                let body = json!({"token": token, "after": after.0, "levelsAfter": after.1});
                let path = "/api/voice/synthesis/timings";
                app.ask_reading(json!({"path": path, "body": body, "seconds": 60}))
            });
            let Ok(Ok(answer)) = answer else { return };
            let Ok(Ok(answer)) = answer.recv().await else {
                return;
            };
            let more = this.update(cx, |app, _| {
                let chunk = app.aloud.reading.as_mut()?.chunk.as_mut()?;
                let made = chunk.made.as_mut().filter(|made| made.token == token)?;
                let done = made.timing.learn(&answer, &text);
                (!done).then(|| made.timing.after())
            });
            let Ok(Some(next)) = more else { return };
            if next == after {
                cx.background_executor().timer(RESTING).await;
            }
            after = next;
        }
    })
}

impl App {
    fn reading_prefs(&self) -> &Preferences {
        match &self.aloud.reading {
            Some(reading) => &reading.settings,
            None => &self.settings.prefs.read_aloud,
        }
    }

    fn ask_reading(&self, request: Value) -> Heard<async_channel::Receiver<Answer>> {
        self.ask_speech(self.reading_prefs().environment.as_deref(), request)
            .ok_or_else(|| {
                self.local("Connect to the read-aloud environment selected in Settings → Voice.")
            })
    }

    /// The reply being read, the way the transcript shows it.
    fn reading_blocks(&mut self) -> Option<Rc<[transcript::Block]>> {
        if self.previews() {
            return Some(transcript::blocks(&self.local(
                "This is T3 Code. Your agent’s response is ready to read aloud.",
            )));
        }
        let id = &self.aloud.reading.as_ref()?.id;
        let entry = self.transcript.as_ref()?.iter().find(|e| e.id == **id)?;
        let entry = self.linked_entry(entry);
        let math = self.settings.prefs.appearance.math;
        Some(self.markdown.blocks(&entry, math))
    }

    /// Says a part of the speech with a voice of the phone.
    fn say(&mut self, speech: &Speech, range: Range<usize>) {
        let taken = self.sound_is_taken();
        let Some(reading) = &mut self.aloud.reading else {
            return;
        };
        let (text, prefs) = (speech.text(range.clone()), &reading.settings);
        let rate = system_rate(prefs.speed);
        let player = Player::say(&text, &prefs.voice, rate, prefs.background);
        if let Some(player) = &player
            && !reading.paused
            && !taken
        {
            player.play(true);
        }
        reading.chunk = player.map(|player| Chunk {
            from: range.start,
            range,
            player,
            made: None,
        });
    }
}

#[cfg(test)]
impl App {
    /// Moves the fake voice to the first place it says a word.
    pub(super) fn hear_word(&self, word: &str) {
        let reading = self.aloud.reading.as_ref().unwrap();
        let (speech, chunk) = (reading.speech.as_ref(), reading.chunk.as_ref());
        let (speech, chunk) = (speech.unwrap(), chunk.unwrap());
        let text = speech.text(chunk.range.clone());
        let at = text[..text.find(word).unwrap()].encode_utf16().count();
        chunk.player.fake.set((Sound::Plays, at as f64));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{advance_motion, draw, tap};

    #[gpui::test]
    fn a_reply_is_read_paused_and_read_on_from_another_word(cx: &mut gpui::TestAppContext) {
        let (commands, _calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            let mut env = Environment::new(1, "https://example.test".into());
            env.status = crate::app::Status::Connected;
            env.access.read = true;
            env.rows.push(ThreadRow {
                id: "a".into(),
                ..Default::default()
            });
            app.environments.push(env);
            app.settings.prefs.read_aloud.provider = Provider::System;
            app.open(1, "a".into(), "First".into(), cx);
            let entry = Entry {
                id: "answer".into(),
                kind: Kind::Assistant,
                text: "First **words**.\n\n```sh\nls\n```\n\nThen the last ones.".into(),
            };
            app.apply(1, Update::Transcript("a".into(), vec![entry]), cx);
            app.toggle_reading("answer", cx);
            app
        });
        advance_motion(cx, 100);
        let row = SharedString::from("answer");
        view.update(cx, |app, cx| {
            app.hear_word("last");
            app.follow_sound(cx);
            let reading = app.aloud.reading.as_ref().unwrap();
            assert_eq!(reading.status, Status::Playing);
            let speech = reading.speech.clone().unwrap();
            assert_eq!(speech.text(speech.word(reading.spoken_at)), "last");
            assert!(app.reading(&row).unwrap().is_some());
        });
        draw(cx);
        tap(cx, "reading-pause");
        advance_motion(cx, 400);
        view.update(cx, |app, cx| {
            assert!(app.aloud.reading.as_ref().unwrap().paused);
            // Tapping a word reads from there, also while it is paused.
            app.read_from(&row, 0, 0, cx);
        });
        advance_motion(cx, 100);
        view.update(cx, |app, _| {
            let reading = app.aloud.reading.as_ref().unwrap();
            assert_eq!((reading.status, reading.spoken_at), (Status::Playing, 0));
            let chunk = reading.chunk.as_ref().unwrap();
            chunk.player.fake.set((Sound::Over, 0.));
        });
        advance_motion(cx, 100);
        view.update(cx, |app, _| assert!(app.aloud.reading.is_none()));
    }
}
