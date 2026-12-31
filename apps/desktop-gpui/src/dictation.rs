//! Composer dictation: microphone capture into the same native transcription session the Voice
//! tab uses. Local environments stream when their model and `speechStreaming` allow it; cloud
//! and Apple Speech are batch routes.

use crate::connection::ActionSender;
use crate::settings_voice::{Destination, VoiceSettings, preferred_microphone};
use crate::voice_audio::{CaptureEvent, CaptureHandle, VoiceAudio};
use crate::voice_input::{
    AppleTransport, CloudTransport, EnvironmentTransport, SessionEvent, TranscriptionSession,
    TranscriptionStatus, TransportEvent,
};
use async_channel::{Receiver, Sender};

/// Kept below the Issues and pop-out call ranges.
pub const TOKEN_BASE: u64 = 1 << 28;
const TOKEN_SPAN: u64 = 1 << 20;

pub fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_BASE + TOKEN_SPAN).contains(&token)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Level(f32),
    Preview {
        committed: String,
        tentative: String,
    },
    Done(String),
    Error(String),
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Recording,
    Finishing,
}

#[derive(Clone)]
enum Transport {
    Environment(EnvironmentTransport),
    Cloud(CloudTransport),
    Apple(AppleTransport),
}

pub struct Dictation {
    audio: Box<dyn VoiceAudio>,
    capture: Option<Box<dyn CaptureHandle>>,
    capture_events: Option<Receiver<CaptureEvent>>,
    session: Option<TranscriptionSession>,
    transport: Option<Transport>,
    transport_events: Option<Receiver<TransportEvent>>,
    transport_tx: Option<Sender<TransportEvent>>,
    pub phase: Phase,
    pub token: Option<u64>,
    pub level: f32,
}

impl Dictation {
    pub fn new(audio: Box<dyn VoiceAudio>) -> Self {
        Self {
            audio,
            capture: None,
            capture_events: None,
            session: None,
            transport: None,
            transport_events: None,
            transport_tx: None,
            phase: Phase::Idle,
            token: None,
            level: 0.,
        }
    }

    pub fn active(&self) -> bool {
        self.phase != Phase::Idle
    }

    pub fn preferred_languages(&mut self) -> Vec<String> {
        self.audio.preferred_languages()
    }

    fn stop_capture(&mut self) {
        if let Some(mut capture) = self.capture.take() {
            capture.stop();
        }
        self.capture_events = None;
    }

    fn clear_session(&mut self) {
        self.session = None;
        self.transport = None;
        self.transport_events = None;
        self.transport_tx = None;
        self.token = None;
    }

    fn reset(&mut self) {
        self.stop_capture();
        if let Some(mut session) = self.session.take() {
            session.cancel();
        }
        self.clear_session();
        self.phase = Phase::Idle;
        self.level = 0.;
    }

    pub fn start(
        &mut self,
        settings: &VoiceSettings,
        destination: &Destination,
        sender: Option<ActionSender>,
        token: u64,
        status: Option<TranscriptionStatus>,
        apple_helper: Option<std::path::PathBuf>,
        preferred_languages: Vec<String>,
    ) -> Result<(), String> {
        self.reset();
        let transport = match destination {
            Destination::Environment { .. } => {
                let sender =
                    sender.ok_or_else(|| "The environment is not connected.".to_owned())?;
                let status =
                    status.ok_or_else(|| "Transcription models are still loading.".to_owned())?;
                Transport::Environment(EnvironmentTransport::new(sender, token, status))
            }
            Destination::Cloud {
                provider, model, ..
            } => {
                let sender =
                    sender.ok_or_else(|| "The environment is not connected.".to_owned())?;
                Transport::Cloud(CloudTransport::new(sender, token, *provider, model.clone()))
            }
            Destination::Device => {
                let helper = apple_helper
                    .ok_or_else(|| "Apple Speech is not available on this Mac.".to_owned())?;
                Transport::Apple(AppleTransport::new(
                    helper,
                    settings.language.clone(),
                    preferred_languages,
                ))
            }
        };
        let (transport_tx, transport_rx) = async_channel::unbounded();
        let boxed: Box<dyn crate::voice_input::TranscriptionTransport> = match &transport {
            Transport::Environment(transport) => Box::new(transport.clone()),
            Transport::Cloud(transport) => Box::new(transport.clone()),
            Transport::Apple(transport) => Box::new(transport.clone()),
        };
        let mut session = TranscriptionSession::new(boxed);
        session.start(settings, transport_tx.clone())?;
        let devices = self.audio.input_devices();
        let microphone = preferred_microphone(&settings.order(), &devices);
        let device_id = match microphone {
            crate::settings_voice::Mic::Device { id, .. } => Some(id),
            crate::settings_voice::Mic::Default => None,
        };
        let (capture_tx, capture_rx) = async_channel::unbounded();
        let capture = match self.audio.start_capture(device_id.as_deref(), capture_tx) {
            Ok(capture) => capture,
            Err(error) => {
                session.cancel();
                return Err(error);
            }
        };
        self.capture = Some(capture);
        self.capture_events = Some(capture_rx);
        self.session = Some(session);
        self.transport = Some(transport);
        self.transport_events = Some(transport_rx);
        self.transport_tx = Some(transport_tx);
        self.token = Some(token);
        self.phase = Phase::Recording;
        Ok(())
    }

    fn finish_session(&mut self) {
        self.stop_capture();
        self.clear_session();
        self.phase = Phase::Idle;
        self.level = 0.;
    }

    pub fn finish(&mut self) -> Vec<Event> {
        let mut events = self.tick();
        self.stop_capture();
        if self.phase != Phase::Recording {
            return events;
        }
        self.phase = Phase::Finishing;
        let (Some(session), Some(transport_tx)) = (&mut self.session, self.transport_tx.clone())
        else {
            self.phase = Phase::Idle;
            return events;
        };
        if let Err(error) = session.finish(transport_tx) {
            self.finish_session();
            events.push(Event::Error(error));
        }
        events
    }

    pub fn cancel(&mut self) -> Vec<Event> {
        if !self.active() {
            return Vec::new();
        }
        self.reset();
        vec![Event::Cancelled]
    }

    pub fn on_call(&mut self, token: u64, event: crate::status::CallEvent) {
        if self.token != Some(token) {
            return;
        }
        match &self.transport {
            Some(Transport::Environment(transport)) => transport.on_call(event),
            Some(Transport::Cloud(transport)) => transport.on_call(event),
            Some(Transport::Apple(_)) | None => {}
        }
    }

    pub fn tick(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        if let Some(receiver) = self.capture_events.clone() {
            while let Ok(event) = receiver.try_recv() {
                match event {
                    CaptureEvent::Samples(samples) => {
                        if let Some(session) = self.session.as_mut()
                            && let Err(error) = session.push(&samples)
                        {
                            self.finish_session();
                            events.push(Event::Error(error));
                        }
                    }
                    CaptureEvent::Level(level) => {
                        self.level = level;
                        events.push(Event::Level(level));
                    }
                    CaptureEvent::Error(error) => {
                        self.finish_session();
                        events.push(Event::Error(error));
                    }
                    CaptureEvent::Ended => {}
                }
            }
        }
        if let Some(receiver) = self.transport_events.clone() {
            while let Ok(event) = receiver.try_recv() {
                let Some(session) = self.session.as_mut() else {
                    break;
                };
                match session.on_transport_event(event) {
                    SessionEvent::Preview {
                        committed,
                        tentative,
                    } => events.push(Event::Preview {
                        committed,
                        tentative,
                    }),
                    SessionEvent::Done(text) => {
                        events.push(Event::Done(text));
                        self.finish_session();
                    }
                    SessionEvent::Error(error) => {
                        events.push(Event::Error(error));
                        self.finish_session();
                    }
                    SessionEvent::Cancelled => {
                        events.push(Event::Cancelled);
                        self.finish_session();
                    }
                }
            }
        }
        events
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        self.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::Action;
    use crate::settings_voice::{CloudSpeechProvider, InputDevice, VoiceSettings};
    use crate::voice_audio::{PlaybackHandle, Recording};
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct FakeAudioState {
        capture: Option<Sender<CaptureEvent>>,
        stops: usize,
    }

    struct FakeAudio {
        state: Rc<RefCell<FakeAudioState>>,
    }

    struct FakeCapture {
        state: Rc<RefCell<FakeAudioState>>,
    }

    impl CaptureHandle for FakeCapture {
        fn stop(&mut self) {
            let mut state = self.state.borrow_mut();
            state.stops += 1;
            state.capture = None;
        }
    }

    impl VoiceAudio for FakeAudio {
        fn input_devices(&mut self) -> Vec<InputDevice> {
            Vec::new()
        }

        fn preferred_languages(&self) -> Vec<String> {
            vec!["en-US".to_owned()]
        }

        fn start_capture(
            &mut self,
            _: Option<&str>,
            events: Sender<CaptureEvent>,
        ) -> Result<Box<dyn CaptureHandle>, String> {
            self.state.borrow_mut().capture = Some(events);
            Ok(Box::new(FakeCapture {
                state: self.state.clone(),
            }))
        }

        fn play(
            &mut self,
            _: &Recording,
            _: Sender<crate::voice_audio::PlaybackEvent>,
        ) -> Result<Box<dyn PlaybackHandle>, String> {
            Err("no output".to_owned())
        }
    }

    fn audio() -> (Box<dyn VoiceAudio>, Rc<RefCell<FakeAudioState>>) {
        let state = Rc::new(RefCell::new(FakeAudioState::default()));
        (
            Box::new(FakeAudio {
                state: state.clone(),
            }),
            state,
        )
    }

    fn status(streaming: bool) -> TranscriptionStatus {
        TranscriptionStatus {
            supported: true,
            reason: String::new(),
            supports_streaming: streaming,
            supports_buffered_streaming: false,
            supports_translation: true,
            supports_language_detection: true,
            languages: vec!["en".to_owned(), "fr".to_owned()],
        }
    }

    fn settings(streaming: bool) -> VoiceSettings {
        VoiceSettings {
            speech_streaming: streaming,
            language: "fr".to_owned(),
            translate_to_english: true,
            ..VoiceSettings::default()
        }
    }

    fn environment() -> Destination {
        Destination::Environment {
            id: "env".to_owned(),
        }
    }

    #[test]
    fn token_range_does_not_overlap_settings_voice() {
        assert!(owns(TOKEN_BASE));
        assert!(!owns(crate::settings_voice::TOKEN_BASE));
        assert!(!owns(TOKEN_BASE + TOKEN_SPAN));
    }

    #[test]
    fn idle_dictation_ignores_calls_and_cancel() {
        let mut dictation = Dictation::new(crate::voice_audio::detached());
        assert!(dictation.tick().is_empty());
        assert!(dictation.cancel().is_empty());
        dictation.on_call(1, crate::status::CallEvent::Done(serde_json::Value::Null));
        assert_eq!(dictation.phase, Phase::Idle);
    }

    #[test]
    fn local_dictation_streams_audio_and_finishes_on_the_saved_switch() {
        let (audio, state) = audio();
        let (sender, actions) = async_channel::unbounded();
        let mut dictation = Dictation::new(audio);
        dictation
            .start(
                &settings(true),
                &environment(),
                Some(sender),
                7,
                Some(status(true)),
                None,
                Vec::new(),
            )
            .unwrap();
        assert_eq!(dictation.phase, Phase::Recording);
        assert!(matches!(
            actions.try_recv().unwrap(),
            Action::VoiceStream {
                command: crate::connection::VoiceStreamCommand::Start { .. },
                ..
            }
        ));

        state
            .borrow()
            .capture
            .clone()
            .unwrap()
            .try_send(CaptureEvent::Samples(vec![0.1, 0.2]))
            .unwrap();
        assert!(dictation.tick().is_empty());
        assert!(matches!(
            actions.try_recv().unwrap(),
            Action::VoiceStream {
                command: crate::connection::VoiceStreamCommand::Audio(pcm),
                ..
            } if pcm.len() == 8
        ));

        dictation.finish();
        assert!(matches!(
            actions.try_recv().unwrap(),
            Action::VoiceStream {
                command: crate::connection::VoiceStreamCommand::Finish,
                ..
            }
        ));
        assert_eq!(dictation.phase, Phase::Finishing);
        dictation.on_call(7, crate::status::CallEvent::Done(json!({"text": "hello"})));
        let events = dictation.tick();
        assert_eq!(events, vec![Event::Done("hello".to_owned())]);
        assert_eq!(dictation.phase, Phase::Idle);
    }

    #[test]
    fn batch_dictation_carries_language_translate_and_cloud_model() {
        let (local_audio, _) = audio();
        let (sender, actions) = async_channel::unbounded();
        let mut dictation = Dictation::new(local_audio);
        dictation
            .start(
                &settings(false),
                &environment(),
                Some(sender),
                9,
                Some(status(true)),
                None,
                Vec::new(),
            )
            .unwrap();
        dictation.finish();
        let action = actions.try_recv().unwrap();
        assert!(matches!(
            action,
            Action::VoiceTranscribe { options, .. }
                if options["speechLanguage"] == "fr"
                    && options["speechTranslateToEnglish"] == true
        ));

        let (cloud_audio, _) = audio();
        let (sender, actions) = async_channel::unbounded();
        let mut dictation = Dictation::new(cloud_audio);
        let destination = Destination::Cloud {
            environment: "env".to_owned(),
            provider: CloudSpeechProvider::OpenRouter,
            model: Some("openai/whisper-large-v3-turbo".to_owned()),
        };
        dictation
            .start(
                &settings(true),
                &destination,
                Some(sender),
                11,
                None,
                None,
                Vec::new(),
            )
            .unwrap();
        dictation.finish();
        let action = actions.try_recv().unwrap();
        assert!(matches!(
            action,
            Action::VoiceCloudTranscribe { provider, model, options, .. }
                if provider == CloudSpeechProvider::OpenRouter
                    && model.as_deref() == Some("openai/whisper-large-v3-turbo")
                    && options["speechLanguage"] == "fr"
        ));
        dictation.on_call(11, crate::status::CallEvent::Done(json!({"text": "cloud"})));
        assert_eq!(dictation.tick(), vec![Event::Done("cloud".to_owned())]);
    }

    #[test]
    fn apple_dictation_needs_the_helper() {
        let (audio, _) = audio();
        let mut dictation = Dictation::new(audio);
        let error = dictation
            .start(
                &settings(true),
                &Destination::Device,
                None,
                13,
                None,
                None,
                Vec::new(),
            )
            .unwrap_err();
        assert!(error.contains("Apple Speech"));
        assert_eq!(dictation.phase, Phase::Idle);
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use crate::settings_voice::InputDevice;
    use crate::voice_audio::{PlaybackEvent, PlaybackHandle, Recording};
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    pub struct FakeAudioState {
        pub capture: Option<Sender<CaptureEvent>>,
        pub stops: usize,
    }

    pub struct FakeAudio {
        pub state: Rc<RefCell<FakeAudioState>>,
    }

    struct FakeCapture {
        state: Rc<RefCell<FakeAudioState>>,
    }

    impl CaptureHandle for FakeCapture {
        fn stop(&mut self) {
            let mut state = self.state.borrow_mut();
            state.stops += 1;
            state.capture = None;
        }
    }

    impl VoiceAudio for FakeAudio {
        fn input_devices(&mut self) -> Vec<InputDevice> {
            Vec::new()
        }

        fn preferred_languages(&self) -> Vec<String> {
            vec!["en-US".to_owned()]
        }

        fn start_capture(
            &mut self,
            _: Option<&str>,
            events: Sender<CaptureEvent>,
        ) -> Result<Box<dyn CaptureHandle>, String> {
            self.state.borrow_mut().capture = Some(events);
            Ok(Box::new(FakeCapture {
                state: self.state.clone(),
            }))
        }

        fn play(
            &mut self,
            _: &Recording,
            _: Sender<PlaybackEvent>,
        ) -> Result<Box<dyn PlaybackHandle>, String> {
            Err("no output".to_owned())
        }
    }
}
