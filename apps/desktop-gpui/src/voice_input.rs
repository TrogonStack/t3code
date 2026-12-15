//! Native local transcription: turns the Voice tab's saved preferences into an environment
//! transcription session. `speechStreaming` is read when a recording starts, like the web's
//! `VoiceInputSession`; capture and transport are effects so tests use synthetic audio and APIs.

use crate::settings_voice::{self, CloudSpeechProvider, SpeechStatus, VoiceSettings, Word};
use async_channel::Sender;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

pub const MAX_RECORDING_SECONDS: usize = 5 * 60;
pub const MAX_RECORDING_SAMPLES: usize = MAX_RECORDING_SECONDS * 16_000;

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptionOptions {
    pub language: String,
    pub translate_to_english: bool,
    pub custom_words: Vec<Word>,
    pub hints: Vec<String>,
    pub remove_filler_words: bool,
    pub correction_word: String,
    pub silence_filtering: bool,
}

impl TranscriptionOptions {
    pub fn from_settings(settings: &VoiceSettings) -> Self {
        Self {
            language: settings.language.clone(),
            translate_to_english: settings.translate_to_english,
            custom_words: settings.words.clone(),
            hints: Vec::new(),
            remove_filler_words: settings.remove_fillers,
            correction_word: settings.correction_word.clone(),
            silence_filtering: settings.silence_filtering,
        }
    }

    /// `SpeechTranscriptionOptions` on the environment voice contract.
    pub fn to_json(&self) -> Value {
        let mut options = json!({
            "speechLanguage": self.language,
            "speechTranslateToEnglish": self.translate_to_english,
            "speechCustomWords": settings_voice::encode_words(&self.custom_words),
            "speechRemoveFillerWords": self.remove_filler_words,
            "speechSilenceFiltering": self.silence_filtering,
        });
        let map = options.as_object_mut().expect("options object");
        if !self.hints.is_empty() {
            map.insert("speechHints".to_owned(), json!(self.hints));
        }
        if !self.correction_word.is_empty() {
            map.insert(
                "speechCorrectionWord".to_owned(),
                json!(self.correction_word),
            );
        }
        options
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptionStatus {
    pub supported: bool,
    pub reason: String,
    pub supports_streaming: bool,
    pub supports_buffered_streaming: bool,
    pub supports_translation: bool,
    pub supports_language_detection: bool,
    pub languages: Vec<String>,
}

impl From<&SpeechStatus> for TranscriptionStatus {
    fn from(status: &SpeechStatus) -> Self {
        Self {
            supported: status.supported,
            reason: status.reason.clone(),
            supports_streaming: status.supports_streaming,
            supports_buffered_streaming: status.supports_buffered_streaming,
            supports_translation: status.supports_translation,
            supports_language_detection: status.supports_language_detection,
            languages: status.languages.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SessionEvent {
    Preview {
        committed: String,
        tentative: String,
    },
    Done(String),
    Error(String),
    Cancelled,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TransportEvent {
    Preview {
        committed: String,
        tentative: String,
    },
    Done(String),
    Error(String),
}

/// The environment calls a native transcription session makes. Production sends these over the
/// selected environment's authenticated connection; tests use a fake.
pub trait TranscriptionTransport {
    fn status(&mut self) -> Result<TranscriptionStatus, String>;
    fn start_stream(
        &mut self,
        options: &TranscriptionOptions,
        events: Sender<TransportEvent>,
    ) -> Result<(), String>;
    fn send_audio(&mut self, pcm: &[f32]) -> Result<(), String>;
    fn finish_stream(&mut self) -> Result<(), String>;
    fn cancel_stream(&mut self);
    fn transcribe(
        &mut self,
        pcm: &[f32],
        options: &TranscriptionOptions,
        events: Sender<TransportEvent>,
    ) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionPhase {
    Idle,
    Streaming,
    Batch,
    Finishing,
    Done,
    Cancelled,
    Failed,
}

/// One recording's transcription path. Streaming is chosen only when the saved
/// `speechStreaming` switch and the destination model both allow it.
pub struct TranscriptionSession {
    transport: Box<dyn TranscriptionTransport>,
    options: TranscriptionOptions,
    streaming_enabled: bool,
    streaming: bool,
    phase: SessionPhase,
    pcm: Vec<f32>,
    streamed_samples: usize,
}

impl TranscriptionSession {
    pub fn new(transport: Box<dyn TranscriptionTransport>) -> Self {
        Self {
            transport,
            options: TranscriptionOptions::from_settings(&VoiceSettings::default()),
            streaming_enabled: true,
            streaming: false,
            phase: SessionPhase::Idle,
            pcm: Vec::new(),
            streamed_samples: 0,
        }
    }

    #[allow(dead_code)]
    pub fn phase(&self) -> SessionPhase {
        self.phase
    }

    #[allow(dead_code)]
    pub fn options(&self) -> &TranscriptionOptions {
        &self.options
    }

    /// Whether this recording took the live stream path.
    #[allow(dead_code)]
    pub fn used_streaming(&self) -> bool {
        self.streaming
    }

    pub fn start(
        &mut self,
        settings: &VoiceSettings,
        events: Sender<TransportEvent>,
    ) -> Result<(), String> {
        if !matches!(self.phase, SessionPhase::Idle) {
            return Err("A transcription session has already started.".to_owned());
        }
        self.options = TranscriptionOptions::from_settings(settings);
        self.streaming_enabled = settings.speech_streaming;
        let status = self.transport.status()?;
        if !status.supported {
            self.phase = SessionPhase::Failed;
            return Err(if status.reason.is_empty() {
                "This environment cannot transcribe audio.".to_owned()
            } else {
                status.reason
            });
        }
        // The web's rule: a native streaming model needs the saved switch; a model without
        // native streaming can still use buffered streaming when the server supports it.
        self.streaming = if status.supports_streaming {
            self.streaming_enabled
        } else {
            status.supports_buffered_streaming
        };
        if self.streaming {
            if let Err(error) = self.transport.start_stream(&self.options, events) {
                self.phase = SessionPhase::Failed;
                return Err(error);
            }
            self.phase = SessionPhase::Streaming;
        } else {
            self.phase = SessionPhase::Batch;
        }
        Ok(())
    }

    pub fn push(&mut self, pcm: &[f32]) -> Result<(), String> {
        match self.phase {
            SessionPhase::Streaming => {
                if self.streamed_samples + pcm.len() > MAX_RECORDING_SAMPLES {
                    return Err("Voice recordings are limited to five minutes.".to_owned());
                }
                self.streamed_samples += pcm.len();
                let result = self.transport.send_audio(pcm);
                if result.is_err() {
                    self.phase = SessionPhase::Failed;
                }
                result
            }
            SessionPhase::Batch => {
                let room = MAX_RECORDING_SAMPLES.saturating_sub(self.pcm.len());
                self.pcm.extend_from_slice(&pcm[..pcm.len().min(room)]);
                Ok(())
            }
            _ => Err("Transcription has not started.".to_owned()),
        }
    }

    pub fn finish(&mut self, events: Sender<TransportEvent>) -> Result<(), String> {
        match self.phase {
            SessionPhase::Streaming => {
                self.phase = SessionPhase::Finishing;
                let result = self.transport.finish_stream();
                if result.is_err() {
                    self.phase = SessionPhase::Failed;
                }
                result
            }
            SessionPhase::Batch => {
                self.phase = SessionPhase::Finishing;
                let result = self.transport.transcribe(&self.pcm, &self.options, events);
                if result.is_err() {
                    self.phase = SessionPhase::Failed;
                }
                result
            }
            _ => Err("Transcription has not started.".to_owned()),
        }
    }

    pub fn cancel(&mut self) -> SessionEvent {
        if matches!(
            self.phase,
            SessionPhase::Streaming | SessionPhase::Finishing
        ) {
            self.transport.cancel_stream();
        }
        self.pcm.clear();
        self.streamed_samples = 0;
        self.phase = SessionPhase::Cancelled;
        SessionEvent::Cancelled
    }

    pub fn on_transport_event(&mut self, event: TransportEvent) -> SessionEvent {
        match event {
            TransportEvent::Preview {
                committed,
                tentative,
            } => SessionEvent::Preview {
                committed,
                tentative,
            },
            TransportEvent::Done(text) => {
                self.phase = SessionPhase::Done;
                self.pcm.clear();
                SessionEvent::Done(text)
            }
            TransportEvent::Error(message) => {
                self.phase = SessionPhase::Failed;
                self.pcm.clear();
                SessionEvent::Error(message)
            }
        }
    }
}

/// `encodeSpeechPcmRequest`: a four-byte little-endian options length, UTF-8 options, then PCM.
#[cfg(test)]
pub fn speech_request_body(pcm: &[f32], options: &TranscriptionOptions) -> Vec<u8> {
    frame_speech_request(&pcm_bytes(pcm), &options.to_json())
}

/// The binary body from an already encoded options value (used by the connection transport).
pub fn frame_speech_request(pcm_bytes: &[u8], options: &Value) -> Vec<u8> {
    let metadata = options.to_string();
    let metadata = metadata.as_bytes();
    let mut body = Vec::with_capacity(4 + metadata.len() + pcm_bytes.len());
    body.extend_from_slice(&(metadata.len() as u32).to_le_bytes());
    body.extend_from_slice(metadata);
    body.extend_from_slice(pcm_bytes);
    body
}

pub fn pcm_bytes(pcm: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(std::mem::size_of_val(pcm));
    for sample in pcm {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
pub fn pcm_from_bytes(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

/// The production transport: `Action::VoiceTranscribe` / `Action::VoiceStream` on the
/// environment's authenticated connection. Replies arrive through `on_call`.
#[derive(Clone)]
pub struct EnvironmentTransport {
    pub sender: crate::connection::ActionSender,
    pub token: u64,
    pub status: TranscriptionStatus,
    events: Rc<RefCell<Option<Sender<TransportEvent>>>>,
}

impl EnvironmentTransport {
    pub fn new(
        sender: crate::connection::ActionSender,
        token: u64,
        status: TranscriptionStatus,
    ) -> Self {
        Self {
            sender,
            token,
            status,
            events: Rc::new(RefCell::new(None)),
        }
    }

    pub fn on_call(&self, event: crate::status::CallEvent) {
        let Some(events) = self.events.borrow().clone() else {
            return;
        };
        let terminal = matches!(
            &event,
            crate::status::CallEvent::Done(_) | crate::status::CallEvent::Failed(_)
        );
        let event = match event {
            crate::status::CallEvent::Progress(value) => preview_event(&value),
            crate::status::CallEvent::Done(value) => {
                let text = value
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                TransportEvent::Done(text)
            }
            crate::status::CallEvent::Failed(message) => TransportEvent::Error(message),
        };
        let _ = events.try_send(event);
        if terminal {
            // The connection drops its per-stream sender once the stream ends. A batch
            // transcription has no stream entry, so this is a no-op for it.
            let _ = self
                .sender
                .try_send(crate::connection::Action::VoiceStream {
                    token: self.token,
                    command: crate::connection::VoiceStreamCommand::Cancel,
                });
        }
    }
}

/// A cloud transcription through the selected environment's `/api/voice/cloud/...` route.
#[derive(Clone)]
pub struct CloudTransport {
    pub sender: crate::connection::ActionSender,
    pub token: u64,
    pub provider: CloudSpeechProvider,
    pub model: Option<String>,
    events: Rc<RefCell<Option<Sender<TransportEvent>>>>,
}

impl CloudTransport {
    pub fn new(
        sender: crate::connection::ActionSender,
        token: u64,
        provider: CloudSpeechProvider,
        model: Option<String>,
    ) -> Self {
        Self {
            sender,
            token,
            provider,
            model,
            events: Rc::new(RefCell::new(None)),
        }
    }

    pub fn on_call(&self, event: crate::status::CallEvent) {
        let Some(events) = self.events.borrow().clone() else {
            return;
        };
        let event = match event {
            crate::status::CallEvent::Progress(_) => return,
            crate::status::CallEvent::Done(value) => TransportEvent::Done(
                value
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            ),
            crate::status::CallEvent::Failed(message) => TransportEvent::Error(message),
        };
        let _ = events.try_send(event);
    }
}

impl TranscriptionTransport for CloudTransport {
    fn status(&mut self) -> Result<TranscriptionStatus, String> {
        Ok(TranscriptionStatus {
            supported: true,
            reason: String::new(),
            supports_streaming: false,
            supports_buffered_streaming: false,
            supports_translation: false,
            supports_language_detection: true,
            languages: settings_voice::CLOUD_LANGUAGES
                .iter()
                .map(|code| (*code).to_owned())
                .collect(),
        })
    }

    fn start_stream(
        &mut self,
        _: &TranscriptionOptions,
        _: Sender<TransportEvent>,
    ) -> Result<(), String> {
        Err("This provider transcribes after recording.".to_owned())
    }

    fn send_audio(&mut self, _: &[f32]) -> Result<(), String> {
        Err("This provider transcribes after recording.".to_owned())
    }

    fn finish_stream(&mut self) -> Result<(), String> {
        Err("This provider transcribes after recording.".to_owned())
    }

    fn cancel_stream(&mut self) {}

    fn transcribe(
        &mut self,
        pcm: &[f32],
        options: &TranscriptionOptions,
        events: Sender<TransportEvent>,
    ) -> Result<(), String> {
        *self.events.borrow_mut() = Some(events);
        self.sender
            .try_send(crate::connection::Action::VoiceCloudTranscribe {
                token: self.token,
                provider: self.provider,
                model: self.model.clone(),
                pcm: std::sync::Arc::new(pcm_bytes(pcm)),
                options: options.to_json(),
            })
            .map_err(|_| "The environment is not connected.".to_owned())
    }
}

/// On-device Apple Speech through the macOS helper. It has no streaming or translation route.
#[derive(Clone)]
pub struct AppleTransport {
    pub helper: std::path::PathBuf,
    pub locale: String,
    pub preferred_languages: Vec<String>,
    events: Rc<RefCell<Option<Sender<TransportEvent>>>>,
}

impl AppleTransport {
    pub fn new(
        helper: std::path::PathBuf,
        locale: String,
        preferred_languages: Vec<String>,
    ) -> Self {
        Self {
            helper,
            locale,
            preferred_languages,
            events: Rc::new(RefCell::new(None)),
        }
    }
}

impl TranscriptionTransport for AppleTransport {
    fn status(&mut self) -> Result<TranscriptionStatus, String> {
        Ok(TranscriptionStatus {
            supported: true,
            reason: String::new(),
            supports_streaming: false,
            supports_buffered_streaming: false,
            supports_translation: false,
            supports_language_detection: true,
            languages: Vec::new(),
        })
    }

    fn start_stream(
        &mut self,
        _: &TranscriptionOptions,
        _: Sender<TransportEvent>,
    ) -> Result<(), String> {
        Err("Apple Speech transcribes after recording.".to_owned())
    }

    fn send_audio(&mut self, _: &[f32]) -> Result<(), String> {
        Err("Apple Speech transcribes after recording.".to_owned())
    }

    fn finish_stream(&mut self) -> Result<(), String> {
        Err("Apple Speech transcribes after recording.".to_owned())
    }

    fn cancel_stream(&mut self) {}

    fn transcribe(
        &mut self,
        pcm: &[f32],
        _: &TranscriptionOptions,
        events: Sender<TransportEvent>,
    ) -> Result<(), String> {
        *self.events.borrow_mut() = Some(events.clone());
        let helper = self.helper.clone();
        let locale = self.locale.clone();
        let preferred = self.preferred_languages.clone();
        let pcm = pcm.to_vec();
        std::thread::spawn(move || {
            let event = match crate::apple_speech::transcribe(&helper, &locale, &preferred, &pcm) {
                Ok(text) => TransportEvent::Done(text),
                Err(message) => TransportEvent::Error(message),
            };
            let _ = events.try_send(event);
        });
        Ok(())
    }
}

fn preview_event(value: &Value) -> TransportEvent {
    TransportEvent::Preview {
        committed: value
            .get("committed")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        tentative: value
            .get("tentative")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    }
}

impl TranscriptionTransport for EnvironmentTransport {
    fn status(&mut self) -> Result<TranscriptionStatus, String> {
        Ok(self.status.clone())
    }

    fn start_stream(
        &mut self,
        options: &TranscriptionOptions,
        events: Sender<TransportEvent>,
    ) -> Result<(), String> {
        *self.events.borrow_mut() = Some(events);
        self.sender
            .try_send(crate::connection::Action::VoiceStream {
                token: self.token,
                command: crate::connection::VoiceStreamCommand::Start {
                    options: options.to_json(),
                },
            })
            .map_err(|_| "The environment is not connected.".to_owned())
    }

    fn send_audio(&mut self, pcm: &[f32]) -> Result<(), String> {
        self.sender
            .try_send(crate::connection::Action::VoiceStream {
                token: self.token,
                command: crate::connection::VoiceStreamCommand::Audio(pcm_bytes(pcm)),
            })
            .map_err(|_| "The environment is not connected.".to_owned())
    }

    fn finish_stream(&mut self) -> Result<(), String> {
        self.sender
            .try_send(crate::connection::Action::VoiceStream {
                token: self.token,
                command: crate::connection::VoiceStreamCommand::Finish,
            })
            .map_err(|_| "The environment is not connected.".to_owned())
    }

    fn cancel_stream(&mut self) {
        let _ = self
            .sender
            .try_send(crate::connection::Action::VoiceStream {
                token: self.token,
                command: crate::connection::VoiceStreamCommand::Cancel,
            });
    }

    fn transcribe(
        &mut self,
        pcm: &[f32],
        options: &TranscriptionOptions,
        events: Sender<TransportEvent>,
    ) -> Result<(), String> {
        *self.events.borrow_mut() = Some(events);
        self.sender
            .try_send(crate::connection::Action::VoiceTranscribe {
                token: self.token,
                pcm: std::sync::Arc::new(pcm_bytes(pcm)),
                options: options.to_json(),
            })
            .map_err(|_| "The environment is not connected.".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_voice::VoiceSettings;

    #[derive(Default)]
    struct FakeTransport {
        status: Option<TranscriptionStatus>,
        started: usize,
        audio: Vec<Vec<f32>>,
        finished: usize,
        cancelled: usize,
        transcribed: Vec<Vec<f32>>,
        options: Vec<TranscriptionOptions>,
    }

    impl TranscriptionTransport for FakeTransport {
        fn status(&mut self) -> Result<TranscriptionStatus, String> {
            self.status
                .clone()
                .ok_or_else(|| "status unavailable".to_owned())
        }

        fn start_stream(
            &mut self,
            options: &TranscriptionOptions,
            _: Sender<TransportEvent>,
        ) -> Result<(), String> {
            self.started += 1;
            self.options.push(options.clone());
            Ok(())
        }

        fn send_audio(&mut self, pcm: &[f32]) -> Result<(), String> {
            self.audio.push(pcm.to_vec());
            Ok(())
        }

        fn finish_stream(&mut self) -> Result<(), String> {
            self.finished += 1;
            Ok(())
        }

        fn cancel_stream(&mut self) {
            self.cancelled += 1;
        }

        fn transcribe(
            &mut self,
            pcm: &[f32],
            options: &TranscriptionOptions,
            _: Sender<TransportEvent>,
        ) -> Result<(), String> {
            self.transcribed.push(pcm.to_vec());
            self.options.push(options.clone());
            Ok(())
        }
    }

    fn status(streaming: bool, buffered: bool) -> TranscriptionStatus {
        TranscriptionStatus {
            supported: true,
            reason: String::new(),
            supports_streaming: streaming,
            supports_buffered_streaming: buffered,
            supports_translation: false,
            supports_language_detection: true,
            languages: vec!["en".to_owned()],
        }
    }

    fn settings(streaming: bool) -> VoiceSettings {
        VoiceSettings {
            speech_streaming: streaming,
            ..VoiceSettings::default()
        }
    }

    fn session(status: TranscriptionStatus) -> TranscriptionSession {
        TranscriptionSession::new(Box::new(FakeTransport {
            status: Some(status),
            ..FakeTransport::default()
        }))
    }

    fn events() -> (
        Sender<TransportEvent>,
        async_channel::Receiver<TransportEvent>,
    ) {
        async_channel::unbounded()
    }

    #[test]
    fn streaming_follows_the_saved_switch_for_a_native_streaming_model() {
        let (tx, _rx) = events();
        let mut live = session(status(true, true));
        live.start(&settings(true), tx.clone()).unwrap();
        assert!(live.used_streaming());
        live.push(&[0.1, 0.2]).unwrap();
        live.finish(tx.clone()).unwrap();
        assert_eq!(live.phase(), SessionPhase::Finishing);

        let mut batch = session(status(true, true));
        batch.start(&settings(false), tx.clone()).unwrap();
        assert!(!batch.used_streaming());
        batch.push(&[0.1, 0.2]).unwrap();
        batch.finish(tx).unwrap();
        assert_eq!(batch.phase(), SessionPhase::Finishing);
    }

    #[test]
    fn a_model_without_native_streaming_uses_buffered_streaming_when_available() {
        let (tx, _rx) = events();
        let mut buffered = session(status(false, true));
        buffered.start(&settings(true), tx).unwrap();
        assert!(buffered.used_streaming());
        let mut batch_session = session(status(false, false));
        batch_session.start(&settings(true), events().0).unwrap();
        assert!(!batch_session.used_streaming());
    }

    #[test]
    fn batch_audio_is_bounded_and_cancel_discards_it() {
        let (tx, _rx) = events();
        let mut batch = session(status(true, false));
        batch.start(&settings(false), tx).unwrap();
        assert_eq!(batch.options().language, "auto");
        batch
            .push(&vec![0.25; MAX_RECORDING_SAMPLES + 100])
            .unwrap();
        assert_eq!(batch.pcm.len(), MAX_RECORDING_SAMPLES);
        batch.cancel();
        assert!(batch.pcm.is_empty());
        assert_eq!(batch.phase(), SessionPhase::Cancelled);
    }

    #[test]
    fn streaming_audio_stops_at_five_minutes() {
        let (tx, _rx) = events();
        let mut live = session(status(true, true));
        live.start(&settings(true), tx).unwrap();
        assert!(live.push(&vec![0.0; MAX_RECORDING_SAMPLES + 1]).is_err());
        assert_eq!(live.phase(), SessionPhase::Streaming);
        live.push(&vec![0.0; 1_600]).unwrap();
    }

    #[test]
    fn cancellation_stops_the_stream_and_never_transcribes() {
        let (tx, _rx) = events();
        let mut live = session(status(true, true));
        live.start(&settings(true), tx).unwrap();
        assert_eq!(live.cancel(), SessionEvent::Cancelled);
        assert_eq!(live.phase(), SessionPhase::Cancelled);
        assert!(live.finish(events().0).is_err());
    }

    #[test]
    fn an_unsupported_environment_fails_before_audio_is_sent() {
        let (tx, _rx) = events();
        let mut session = session(TranscriptionStatus {
            supported: false,
            reason: "no engine".to_owned(),
            ..status(true, true)
        });
        assert_eq!(session.start(&settings(true), tx).unwrap_err(), "no engine");
        assert_eq!(session.phase(), SessionPhase::Failed);
    }

    #[test]
    fn the_saved_switch_is_snapshotted_when_recording_starts() {
        let (tx, _rx) = events();
        let mut live = session(status(true, true));
        let mut settings = settings(true);
        live.start(&settings, tx).unwrap();
        settings.speech_streaming = false;
        assert!(live.used_streaming());
        let mut next = session(status(true, true));
        next.start(&settings, events().0).unwrap();
        assert!(!next.used_streaming());
    }

    #[test]
    fn pcm_request_framing_matches_the_shared_contract() {
        let options = TranscriptionOptions {
            language: "fr".to_owned(),
            translate_to_english: false,
            custom_words: vec![Word {
                term: "T3".to_owned(),
                aliases: vec!["tee three".to_owned()],
            }],
            hints: vec!["T3 Code".to_owned()],
            remove_filler_words: true,
            correction_word: "sorry".to_owned(),
            silence_filtering: true,
        };
        let body = speech_request_body(&[0.5, -0.5], &options);
        let length = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
        let decoded: Value = serde_json::from_slice(&body[4..4 + length]).unwrap();
        assert_eq!(decoded["speechLanguage"], "fr");
        assert_eq!(decoded["speechCustomWords"][0]["term"], "T3");
        assert_eq!(decoded["speechHints"][0], "T3 Code");
        assert_eq!(decoded["speechCorrectionWord"], "sorry");
        assert_eq!(
            pcm_from_bytes(&body[4 + length..]),
            vec![0.5, -0.5],
            "the remaining bytes are the raw PCM"
        );
    }
}
