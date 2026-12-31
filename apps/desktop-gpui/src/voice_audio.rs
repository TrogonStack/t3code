//! Native microphone inventory, capture, and playback for the Voice tab. Production uses cpal;
//! tests inject `VoiceAudio` fakes so no microphone or speaker is touched.

use crate::settings_voice::InputDevice;
use async_channel::Sender;
use cpal::Sample;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub const TRANSCRIPTION_SAMPLE_RATE: u32 = 16_000;
pub const TEST_RECORDING_SECONDS: u32 = 10;

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureEvent {
    /// 16 kHz mono samples in [-1, 1].
    Samples(Vec<f32>),
    Level(f32),
    Error(String),
    Ended,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlaybackEvent {
    Ended,
    Error(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recording {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

impl Recording {
    pub fn duration_secs(&self) -> f32 {
        if self.sample_rate == 0 {
            return 0.;
        }
        self.samples.len() as f32 / self.sample_rate as f32
    }
}

pub trait CaptureHandle {
    fn stop(&mut self);
}

pub trait PlaybackHandle {
    fn play(&mut self) -> Result<(), String>;
    fn pause(&mut self) -> Result<(), String>;
    fn seek(&mut self, seconds: f32);
    fn position(&self) -> f32;
    fn is_playing(&self) -> bool;
    fn stop(&mut self);
}

/// The native work the Voice tab waits on. Tests replace it with synthetic devices and streams.
pub trait VoiceAudio: 'static {
    fn input_devices(&mut self) -> Vec<InputDevice>;
    fn preferred_languages(&self) -> Vec<String>;
    fn start_capture(
        &mut self,
        device_id: Option<&str>,
        events: Sender<CaptureEvent>,
    ) -> Result<Box<dyn CaptureHandle>, String>;
    fn play(
        &mut self,
        recording: &Recording,
        events: Sender<PlaybackEvent>,
    ) -> Result<Box<dyn PlaybackHandle>, String>;
}

/// What `ScopedPanel::new` uses outside tests. It touches no device until a Voice row asks.
pub fn system() -> Box<dyn VoiceAudio> {
    Box::new(SystemAudio::new())
}

/// The default under test: no devices, no microphone, no audio output.
#[cfg(test)]
pub fn detached() -> Box<dyn VoiceAudio> {
    Box::new(DetachedAudio)
}

#[cfg(test)]
pub struct DetachedAudio;

#[cfg(test)]
impl VoiceAudio for DetachedAudio {
    fn input_devices(&mut self) -> Vec<InputDevice> {
        Vec::new()
    }

    fn preferred_languages(&self) -> Vec<String> {
        Vec::new()
    }

    fn start_capture(
        &mut self,
        _: Option<&str>,
        _: Sender<CaptureEvent>,
    ) -> Result<Box<dyn CaptureHandle>, String> {
        Err("Microphone testing is unavailable.".to_owned())
    }

    fn play(
        &mut self,
        _: &Recording,
        _: Sender<PlaybackEvent>,
    ) -> Result<Box<dyn PlaybackHandle>, String> {
        Err("Audio playback is unavailable.".to_owned())
    }
}

pub struct SystemAudio {
    host: std::sync::OnceLock<cpal::Host>,
}

impl SystemAudio {
    pub fn new() -> Self {
        Self {
            host: std::sync::OnceLock::new(),
        }
    }

    fn host(&self) -> &cpal::Host {
        self.host.get_or_init(cpal::default_host)
    }

    fn input(&self, device_id: Option<&str>) -> Result<cpal::Device, String> {
        use cpal::traits::HostTrait;

        let host = self.host();
        match device_id {
            None => self
                .host()
                .default_input_device()
                .ok_or_else(|| "No microphone found.".to_owned()),
            Some(wanted) => named_inputs(host)
                .into_iter()
                .find(|(id, _)| id == wanted)
                .map(|(_, device)| device)
                .ok_or_else(|| "The selected microphone is no longer connected.".to_owned()),
        }
    }
}

impl VoiceAudio for SystemAudio {
    fn input_devices(&mut self) -> Vec<InputDevice> {
        use cpal::traits::HostTrait;

        let default = self
            .host()
            .default_input_device()
            .and_then(|device| cpal::traits::DeviceTrait::name(&device).ok());
        named_inputs(self.host())
            .into_iter()
            .map(|(id, device)| {
                let label = cpal::traits::DeviceTrait::name(&device)
                    .unwrap_or_else(|_| "Microphone".to_owned());
                InputDevice {
                    is_default: default.as_deref() == Some(label.as_str()),
                    id,
                    label,
                }
            })
            .collect()
    }

    fn preferred_languages(&self) -> Vec<String> {
        sys_locale::get_locales()
            .filter_map(|tag| primary_language(&tag))
            .collect()
    }

    fn start_capture(
        &mut self,
        device_id: Option<&str>,
        events: Sender<CaptureEvent>,
    ) -> Result<Box<dyn CaptureHandle>, String> {
        use cpal::traits::{DeviceTrait, StreamTrait};

        let device = self.input(device_id)?;
        let supported = device
            .default_input_config()
            .map_err(|error| format!("Could not read the microphone: {error}"))?;
        let sample_rate = supported.sample_rate().0;
        let channels = usize::from(supported.channels());
        let config: cpal::StreamConfig = supported.clone().into();
        let format = supported.sample_format();
        let stream = match format {
            cpal::SampleFormat::I8 => {
                build_input::<i8>(&device, &config, channels, sample_rate, events.clone())
            }
            cpal::SampleFormat::I16 => {
                build_input::<i16>(&device, &config, channels, sample_rate, events.clone())
            }
            cpal::SampleFormat::I32 => {
                build_input::<i32>(&device, &config, channels, sample_rate, events.clone())
            }
            cpal::SampleFormat::I64 => {
                build_input::<i64>(&device, &config, channels, sample_rate, events.clone())
            }
            cpal::SampleFormat::U8 => {
                build_input::<u8>(&device, &config, channels, sample_rate, events.clone())
            }
            cpal::SampleFormat::U16 => {
                build_input::<u16>(&device, &config, channels, sample_rate, events.clone())
            }
            cpal::SampleFormat::U32 => {
                build_input::<u32>(&device, &config, channels, sample_rate, events.clone())
            }
            cpal::SampleFormat::U64 => {
                build_input::<u64>(&device, &config, channels, sample_rate, events.clone())
            }
            cpal::SampleFormat::F32 => {
                build_input::<f32>(&device, &config, channels, sample_rate, events.clone())
            }
            cpal::SampleFormat::F64 => {
                build_input::<f64>(&device, &config, channels, sample_rate, events.clone())
            }
            _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
        }
        .map_err(|error| format!("Could not open the microphone: {error}"))?;
        stream
            .play()
            .map_err(|error| format!("Could not start the microphone: {error}"))?;
        Ok(Box::new(CpalCapture {
            stream: Some(stream),
            events: Some(events),
        }))
    }

    fn play(
        &mut self,
        recording: &Recording,
        events: Sender<PlaybackEvent>,
    ) -> Result<Box<dyn PlaybackHandle>, String> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

        if recording.samples.is_empty() {
            return Err("There is no recording to play.".to_owned());
        }
        let device = self
            .host()
            .default_output_device()
            .ok_or_else(|| "No audio output found.".to_owned())?;
        let supported = device
            .default_output_config()
            .map_err(|error| format!("Could not read the speaker: {error}"))?;
        let sample_rate = supported.sample_rate().0;
        let channels = usize::from(supported.channels());
        let config: cpal::StreamConfig = supported.clone().into();
        let samples = Arc::new(interleave(
            &resample(
                &recording.samples,
                recording.sample_rate.max(1),
                sample_rate,
            ),
            channels,
        ));
        let frames = samples.len() / channels.max(1);
        let position = Arc::new(AtomicUsize::new(0));
        let playing = Arc::new(AtomicBool::new(true));
        let ended = Arc::new(AtomicBool::new(false));
        let stream = match supported.sample_format() {
            cpal::SampleFormat::I8 => build_output::<i8>(
                &device,
                &config,
                channels,
                samples.clone(),
                position.clone(),
                ended.clone(),
                events.clone(),
            ),
            cpal::SampleFormat::I16 => build_output::<i16>(
                &device,
                &config,
                channels,
                samples.clone(),
                position.clone(),
                ended.clone(),
                events.clone(),
            ),
            cpal::SampleFormat::I32 => build_output::<i32>(
                &device,
                &config,
                channels,
                samples.clone(),
                position.clone(),
                ended.clone(),
                events.clone(),
            ),
            cpal::SampleFormat::I64 => build_output::<i64>(
                &device,
                &config,
                channels,
                samples.clone(),
                position.clone(),
                ended.clone(),
                events.clone(),
            ),
            cpal::SampleFormat::U8 => build_output::<u8>(
                &device,
                &config,
                channels,
                samples.clone(),
                position.clone(),
                ended.clone(),
                events.clone(),
            ),
            cpal::SampleFormat::U16 => build_output::<u16>(
                &device,
                &config,
                channels,
                samples.clone(),
                position.clone(),
                ended.clone(),
                events.clone(),
            ),
            cpal::SampleFormat::U32 => build_output::<u32>(
                &device,
                &config,
                channels,
                samples.clone(),
                position.clone(),
                ended.clone(),
                events.clone(),
            ),
            cpal::SampleFormat::U64 => build_output::<u64>(
                &device,
                &config,
                channels,
                samples.clone(),
                position.clone(),
                ended.clone(),
                events.clone(),
            ),
            cpal::SampleFormat::F32 => build_output::<f32>(
                &device,
                &config,
                channels,
                samples.clone(),
                position.clone(),
                ended.clone(),
                events.clone(),
            ),
            cpal::SampleFormat::F64 => build_output::<f64>(
                &device,
                &config,
                channels,
                samples.clone(),
                position.clone(),
                ended.clone(),
                events.clone(),
            ),
            _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
        }
        .map_err(|error| format!("Could not open the speaker: {error}"))?;
        stream
            .play()
            .map_err(|error| format!("Could not play the recording: {error}"))?;
        Ok(Box::new(CpalPlayback {
            stream: Some(stream),
            position,
            playing,
            frames,
            sample_rate,
            ended,
        }))
    }
}

fn primary_language(tag: &str) -> Option<String> {
    let code = tag
        .trim()
        .to_lowercase()
        .replace('_', "-")
        .split('-')
        .next()
        .unwrap_or_default()
        .to_owned();
    (!code.is_empty()).then_some(code)
}

/// cpal 0.15 names inputs but has no stable id, so the name is the id. Duplicate names get a
/// stable suffix in enumeration order.
fn named_inputs(host: &cpal::Host) -> Vec<(String, cpal::Device)> {
    use cpal::traits::{DeviceTrait, HostTrait};

    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|device| {
            let name = device.name().ok()?;
            let count = seen.entry(name.clone()).or_insert(0);
            *count += 1;
            let id = if *count == 1 {
                name
            } else {
                format!("{name} #{count}")
            };
            Some((id, device))
        })
        .collect()
}

fn build_input<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    sample_rate: u32,
    events: Sender<CaptureEvent>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: cpal::Sample + cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    use cpal::traits::DeviceTrait;

    let mut resampler = LinearResampler::new(sample_rate, TRANSCRIPTION_SAMPLE_RATE);
    let mut meter = LevelMeter::new(sample_rate / 10);
    let callback_events = events.clone();
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let mono = mono_samples(data, channels);
            if let Some(level) = meter.push(&mono) {
                let _ = callback_events.try_send(CaptureEvent::Level(level));
            }
            let samples = resampler.process(&mono);
            for chunk in samples.chunks(1_600) {
                let _ = callback_events.try_send(CaptureEvent::Samples(chunk.to_vec()));
            }
        },
        move |error| {
            let _ = events.try_send(CaptureEvent::Error(error.to_string()));
        },
        None,
    )
}

fn build_output<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    samples: Arc<Vec<f32>>,
    position: Arc<AtomicUsize>,
    ended: Arc<AtomicBool>,
    events: Sender<PlaybackEvent>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: cpal::Sample + cpal::SizedSample,
    T: cpal::FromSample<f32>,
{
    use cpal::traits::DeviceTrait;

    let total = samples.len() / channels.max(1);
    let ended_events = events.clone();
    device.build_output_stream(
        config,
        move |output: &mut [T], _| {
            let frames = output.len() / channels.max(1);
            let start = position.load(Ordering::Relaxed);
            for frame in 0..frames {
                let index = start + frame;
                for channel in 0..channels {
                    let sample = samples
                        .get(index * channels + channel)
                        .copied()
                        .unwrap_or(0.);
                    output[frame * channels + channel] = sample.to_sample();
                }
            }
            let end = (start + frames).min(total);
            position.store(end, Ordering::Relaxed);
            if end >= total && !ended.swap(true, Ordering::Relaxed) {
                let _ = ended_events.try_send(PlaybackEvent::Ended);
            }
        },
        move |error| {
            let _ = events.try_send(PlaybackEvent::Error(error.to_string()));
        },
        None,
    )
}

fn mono_samples<T>(data: &[T], channels: usize) -> Vec<f32>
where
    T: cpal::Sample,
    f32: cpal::FromSample<T>,
{
    let channels = channels.max(1);
    data.chunks(channels)
        .map(|frame| {
            let sum: f32 = frame.iter().map(|sample| sample.to_sample::<f32>()).sum();
            sum / frame.len().max(1) as f32
        })
        .collect()
}

fn interleave(mono: &[f32], channels: usize) -> Vec<f32> {
    let channels = channels.max(1);
    let mut out = Vec::with_capacity(mono.len() * channels);
    for sample in mono {
        out.extend(std::iter::repeat_n(*sample, channels));
    }
    out
}

#[cfg(test)]
fn level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.;
    }
    (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
}

/// A level meter that reports about ten times a second, not once per audio callback.
struct LevelMeter {
    target: usize,
    frames: usize,
    sum: f32,
}

impl LevelMeter {
    fn new(target: u32) -> Self {
        Self {
            target: target.max(1) as usize,
            frames: 0,
            sum: 0.,
        }
    }

    fn push(&mut self, samples: &[f32]) -> Option<f32> {
        self.frames += samples.len();
        self.sum += samples.iter().map(|sample| sample * sample).sum::<f32>();
        if self.frames < self.target {
            return None;
        }
        let level = (self.sum / self.frames.max(1) as f32).sqrt();
        self.frames = 0;
        self.sum = 0.;
        Some(level)
    }
}

pub fn resample(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == to_rate {
        return input.to_vec();
    }
    let step = from_rate.max(1) as f64 / to_rate.max(1) as f64;
    let len = (input.len() as f64 / step).ceil() as usize;
    let mut out = Vec::with_capacity(len);
    for index in 0..len {
        let position = index as f64 * step;
        let index = position as usize;
        let fraction = (position - index as f64) as f32;
        let current = input[index.min(input.len() - 1)];
        let next = input.get(index + 1).copied().unwrap_or(current);
        out.push(current * (1. - fraction) + next * fraction);
    }
    out
}

/// Streaming linear resampler: keeps the fractional position and tail across callback buffers.
struct LinearResampler {
    step: f64,
    position: f64,
    pending: Vec<f32>,
}

impl LinearResampler {
    fn new(from_rate: u32, to_rate: u32) -> Self {
        Self {
            step: from_rate.max(1) as f64 / to_rate.max(1) as f64,
            position: 0.,
            pending: Vec::new(),
        }
    }

    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        self.pending.extend_from_slice(input);
        let mut out = Vec::new();
        while self.position + 1. < self.pending.len() as f64 {
            let index = self.position as usize;
            let fraction = (self.position - index as f64) as f32;
            out.push(self.pending[index] * (1. - fraction) + self.pending[index + 1] * fraction);
            self.position += self.step;
        }
        let consumed = (self.position as usize).min(self.pending.len());
        if consumed > 0 {
            self.pending.drain(..consumed);
            self.position -= consumed as f64;
        }
        out
    }
}

struct CpalCapture {
    stream: Option<cpal::Stream>,
    events: Option<Sender<CaptureEvent>>,
}

impl CaptureHandle for CpalCapture {
    fn stop(&mut self) {
        self.stream.take();
        if let Some(events) = self.events.take() {
            let _ = events.try_send(CaptureEvent::Ended);
        }
    }
}

impl Drop for CpalCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

struct CpalPlayback {
    stream: Option<cpal::Stream>,
    position: Arc<AtomicUsize>,
    playing: Arc<AtomicBool>,
    frames: usize,
    sample_rate: u32,
    ended: Arc<AtomicBool>,
}

impl PlaybackHandle for CpalPlayback {
    fn play(&mut self) -> Result<(), String> {
        use cpal::traits::StreamTrait;

        let stream = self
            .stream
            .as_ref()
            .ok_or_else(|| "Playback has ended.".to_owned())?;
        if self.position.load(Ordering::Relaxed) >= self.frames {
            self.position.store(0, Ordering::Relaxed);
            self.ended.store(false, Ordering::Relaxed);
        }
        stream
            .play()
            .map_err(|error| format!("Could not play the recording: {error}"))?;
        self.playing.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn pause(&mut self) -> Result<(), String> {
        use cpal::traits::StreamTrait;

        let stream = self
            .stream
            .as_ref()
            .ok_or_else(|| "Playback has ended.".to_owned())?;
        stream
            .pause()
            .map_err(|error| format!("Could not pause the recording: {error}"))?;
        self.playing.store(false, Ordering::Relaxed);
        Ok(())
    }

    fn seek(&mut self, seconds: f32) {
        let frame = (seconds.max(0.) * self.sample_rate as f32) as usize;
        self.position
            .store(frame.min(self.frames), Ordering::Relaxed);
        self.ended.store(false, Ordering::Relaxed);
    }

    fn position(&self) -> f32 {
        self.position.load(Ordering::Relaxed) as f32 / self.sample_rate.max(1) as f32
    }

    fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    fn stop(&mut self) {
        self.stream.take();
        self.playing.store(false, Ordering::Relaxed);
    }
}

impl Drop for CpalPlayback {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_duration_and_interpolates() {
        let input = vec![0., 1., 0., -1.];
        let up = resample(&input, 4, 8);
        assert_eq!(up.len(), 8);
        assert_eq!(up[0], 0.);
        assert_eq!(up[1], 0.5);
        let down = resample(&input, 4, 2);
        assert_eq!(down.len(), 2);
        assert_eq!(down, vec![0., 0.]);
        assert_eq!(resample(&input, 4, 4), input);
    }

    #[test]
    fn the_streaming_resampler_carries_fractional_samples_across_buffers() {
        let mut resampler = LinearResampler::new(4, 8);
        let first = resampler.process(&[0., 1.]);
        let second = resampler.process(&[0., -1.]);
        let all: Vec<f32> = first.into_iter().chain(second).collect();
        assert_eq!(all.len(), 6);
        assert!(
            all.windows(2)
                .all(|pair| pair[0] != pair[1] || pair[0] == 0.)
        );
        assert!(all.iter().all(|sample| (-1.0..=1.0).contains(sample)));
    }

    #[test]
    fn mono_and_interleaved_frames_round_trip() {
        let stereo = [0.5, -0.5, 0.25, 0.75];
        assert_eq!(mono_samples(&stereo, 2), vec![0., 0.5]);
        assert_eq!(
            interleave(&[0.1, 0.2], 3),
            vec![0.1, 0.1, 0.1, 0.2, 0.2, 0.2]
        );
        assert_eq!(level(&[1., -1.]), 1.);
        assert_eq!(level(&[]), 0.);
        let mut meter = LevelMeter::new(4);
        assert!(meter.push(&[1., -1.]).is_none());
        assert_eq!(meter.push(&[1., -1.]), Some(1.));
        assert!(meter.push(&[]).is_none());
    }

    #[test]
    fn primary_languages_match_the_web_helper() {
        assert_eq!(primary_language("fr-CA"), Some("fr".to_owned()));
        assert_eq!(primary_language("de_DE"), Some("de".to_owned()));
        assert_eq!(primary_language(""), None);
    }

    #[test]
    fn detached_audio_never_opens_a_device() {
        let mut audio = DetachedAudio;
        assert!(audio.input_devices().is_empty());
        assert!(audio.preferred_languages().is_empty());
        assert!(
            audio
                .start_capture(None, async_channel::unbounded().0)
                .is_err()
        );
        assert!(
            audio
                .play(&Recording::default(), async_channel::unbounded().0)
                .is_err()
        );
    }
}
