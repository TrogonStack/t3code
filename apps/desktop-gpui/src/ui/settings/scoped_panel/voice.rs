//! The Voice tab (`VoiceSettingsPanel.tsx`). Device settings persist in `client-settings.json`
//! (`settings_voice::VoiceSettings`); the shared dictionary and the cleanup model are server
//! settings written through `ScopedPanel::write`.

use super::super::components::{
    disclosure, row, row_with_preview, row_with_status_preview, slider,
};
use super::super::devices_panel::widgets::{
    Variant, button, dialog_of, field, icon_button, labeled, spinner,
};
use super::super::model_chips::{ChipHost, Slot};
use super::super::scope_pickers::{self, Picker, PickerStyle};
use super::super::secret_field::{SecretEvent, SecretField, sm_field};
use super::*;
use crate::connection::{Action, Call, OpenRouterSignInRequest};
use crate::localization::{format, format_slots, key_or_text, settings_text as tr};
use crate::permissions::ScopeRequirement;
use crate::settings_labs::{Choice, ChoiceIcon};
use crate::settings_voice::{
    self as voice, CloudSpeechProvider, Destination, Mic, ModelSort, PendingKind,
    SpeechSynthesisProvider, Word,
};
use crate::voice_audio::{self, CaptureEvent, PlaybackEvent, Recording};
use gpui::{Subscription, relative};
use gpui_component::input::{InputEvent, InputState};
use serde_json::{Value, json};
use std::time::Duration;

const MODEL_PROGRESS_POLL: Duration = Duration::from_secs(1);
const FILESYSTEM_READ: &str = "filesystem:read";

const SUCCESS: u32 = 0x10b981;
const RECORDING_LIMIT: Duration = Duration::from_secs(voice_audio::TEST_RECORDING_SECONDS as u64);

pub(super) trait VoiceOAuthEffects: 'static {
    fn open(&mut self, url: &str, cx: &mut App);
}

pub(super) struct GpuiVoiceOAuthEffects;

impl VoiceOAuthEffects for GpuiVoiceOAuthEffects {
    fn open(&mut self, url: &str, cx: &mut App) {
        cx.open_url(url);
    }
}

pub(super) const READ_ALOUD_SPEEDS: [f64; 4] = [0.75, 1., 1.25, 1.5];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ReadAloudChoice {
    Off,
    System,
    Local {
        environment: String,
    },
    Cloud {
        environment: String,
        provider: SpeechSynthesisProvider,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum KeyPurpose {
    Transcription {
        destination: Destination,
    },
    ReadAloud {
        environment: String,
        provider: SpeechSynthesisProvider,
    },
}

pub(super) struct VoiceKeyDialog {
    pub purpose: KeyPurpose,
    pub provider: CloudSpeechProvider,
    pub environment: String,
    pub secret: Entity<SecretField>,
    pub oauth: voice::OpenRouterOAuth,
    pub oauth_code: Entity<InputState>,
    pub saved: Option<bool>,
    pub busy: bool,
    pub remove: bool,
    pub error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

pub(super) struct VoicePreview {
    child: std::process::Child,
    file: Option<std::path::PathBuf>,
}

impl VoicePreview {
    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(file) = self.file.take() {
            let _ = std::fs::remove_file(file);
        }
    }
}

impl Drop for VoicePreview {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MicTest {
    Idle,
    Starting,
    Recording,
    Ready,
}
/// `runtimeModeConfig` icons, in `RUNTIME_MODES` order.
const PERMISSION_ICONS: [Icons; 4] = [
    Icons::Lock,
    Icons::PenLine,
    Icons::ShieldCheck,
    Icons::ShieldOff,
];
const UNAVAILABLE: &str = "Chosen environment (unavailable)";

impl ScopedPanel {
    pub(super) fn voice(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.sync_voice_device_poll(cx);
        self.ensure_apple_speech(cx);
        self.prepare_voice_fields(window, cx);
        self.ensure_voice_models(cx);
        self.sync_voice_memory_poll(cx);
        vec![
            self.voice_input(window, cx),
            self.voice_transcription(window, cx),
            self.voice_dictionary(ctx, window, cx),
            self.voice_cleanup(ctx, window, cx),
            self.voice_read_aloud(window, cx),
        ]
    }

    fn ensure_apple_speech(&mut self, cx: &mut Context<Self>) {
        if self.voice_apple_probed || self.voice_apple_probe.is_some() {
            return;
        }
        self.voice_apple_probed = true;
        let executor = cx.background_executor().clone();
        self.voice_apple_probe = Some(cx.spawn(async move |this, cx| {
            let locales = executor
                .spawn(async move {
                    let Some(helper) = crate::apple_speech::helper_path() else {
                        return Vec::new();
                    };
                    crate::apple_speech::available(&helper).unwrap_or_default()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.voice_apple_probe = None;
                if this.voice_apple_locales != locales {
                    this.voice_apple_locales = locales;
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn menu_labels(&self, pick: Pick, cx: &App) -> Vec<String> {
        match pick {
            Pick::Shortcut => voice::SHORTCUTS
                .iter()
                .map(|(_, label, hint)| format!("{} ({})", shortcut_label(label), tr(hint)))
                .collect(),
            Pick::Destination => self
                .destinations(cx)
                .into_iter()
                .map(|(_, label)| label)
                .collect(),
            Pick::Prompt => vec![tr("Built-in"), key_or_text("d75009ff8e9d41d5", "Custom")],
            Pick::Acceleration => self
                .acceleration_options()
                .into_iter()
                .map(|(value, label)| match value.as_str() {
                    "auto" => key_or_text("bad8d825cfbc6c4c", "Auto"),
                    "cpu" => key_or_text("a249c54a2e2de3b4", "CPU"),
                    _ => label,
                })
                .collect(),
            Pick::UnloadTimeout => voice::UNLOAD_TIMEOUTS
                .iter()
                .map(|(wire, label)| {
                    if *wire == "never" {
                        key_or_text("ffd7e4d13da6ff1c", "Never")
                    } else {
                        tr(label)
                    }
                })
                .collect(),
            Pick::SpeechSort => voice::MODEL_SORTS
                .iter()
                .map(|(_, label)| {
                    if *label == "Most accurate" && !self.voice_languages.is_empty() {
                        let language = voice::language_label(&self.voice_languages[0]);
                        format("23604cafef636979", &[("language", &language)])
                            .unwrap_or_else(|| format!("Most accurate in {language}"))
                    } else {
                        tr(label)
                    }
                })
                .collect(),
            Pick::Language => self
                .language_choices()
                .into_iter()
                .map(|(_, label)| label)
                .collect(),
            Pick::ReadAloudProvider => self
                .read_aloud_choices(cx)
                .into_iter()
                .map(|(_, label)| label)
                .collect(),
            Pick::ReadAloudModel => self
                .voice_synthesis_catalog
                .models
                .iter()
                .map(|model| model.name.clone())
                .collect(),
            Pick::ReadAloudVoice => std::iter::once(key_or_text("3a00471c7a24c9ca", "Default"))
                .chain(self.read_aloud_voices().into_iter().map(|(_, name)| name))
                .collect(),
            Pick::ReadAloudSpeed => READ_ALOUD_SPEEDS
                .iter()
                .map(|speed| format!("{speed}×"))
                .collect(),
            Pick::CloudModel => self
                .voice_cloud_models
                .iter()
                .map(|model| model.name.clone())
                .collect(),
            _ if pick.is_browser() => Self::browser_labels(pick),
            _ => pick.labels().into_iter().map(tr).collect(),
        }
    }

    pub(super) fn menu_icons(&self, pick: Pick, cx: &App) -> Vec<Option<Icons>> {
        match pick {
            Pick::Destination => self
                .destinations(cx)
                .into_iter()
                .map(|(id, label)| match id {
                    None => Some(Icons::MicOff),
                    Some(Destination::Device) => Some(Icons::Laptop),
                    Some(Destination::Cloud { .. }) => Some(Icons::Cloud),
                    Some(Destination::Environment { .. }) if label == UNAVAILABLE => None,
                    Some(_) => Some(Icons::Monitor),
                })
                .collect(),
            Pick::ReadAloudProvider => self
                .read_aloud_choices(cx)
                .into_iter()
                .map(|(choice, _)| match choice {
                    ReadAloudChoice::Off => Some(Icons::MicOff),
                    ReadAloudChoice::System => Some(Icons::Play),
                    ReadAloudChoice::Local { .. } => Some(Icons::Monitor),
                    ReadAloudChoice::Cloud { .. } => Some(Icons::Cloud),
                })
                .collect(),
            Pick::Permissions => PERMISSION_ICONS.iter().copied().map(Some).collect(),
            _ => Vec::new(),
        }
    }

    pub(super) fn menu_headings(&self, pick: Pick, cx: &App) -> Vec<(usize, SharedString)> {
        match pick {
            Pick::Destination => self.destination_headings(cx),
            Pick::ReadAloudProvider => self.read_aloud_headings(cx),
            Pick::Viewport => vec![(2, key_or_text("3417652ae271a7c3", "Standard").into())],
            _ => Vec::new(),
        }
    }

    pub(super) fn trigger_icon(&self, pick: Pick, selected: usize) -> Option<Icons> {
        match pick {
            Pick::Destination if self.grants.destination.is_some() => Some(Icons::Monitor),
            Pick::Destination => Some(Icons::MicOff),
            Pick::Permissions => PERMISSION_ICONS.get(selected).copied(),
            _ => None,
        }
    }

    /// The muted second line of a menu item (the permissions select's `runtimeModeConfig` text).
    pub(super) fn menu_descriptions(&self, pick: Pick, cx: &App) -> Vec<Option<SharedString>> {
        match pick {
            Pick::Permissions => {
                let denials = self.permission_denials(cx);
                crate::settings_threads::RUNTIME_MODES
                    .iter()
                    .enumerate()
                    .map(|(index, mode)| {
                        Some(
                            denials[index]
                                .clone()
                                .map(SharedString::from)
                                .unwrap_or_else(|| tr(mode.description).into()),
                        )
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn trigger_label(
        &self,
        pick: Pick,
        selected: usize,
        labels: &[String],
        unset: &'static str,
    ) -> String {
        match pick {
            Pick::Shortcut => shortcut_label(voice::SHORTCUTS[selected.min(2)].1),
            Pick::Acceleration if selected == Pick::UNSET => tr("Selected GPU"),
            Pick::Viewport => {
                let label = self.browser.settings.viewport.label();
                if label == "Standard" {
                    key_or_text("3417652ae271a7c3", &label)
                } else {
                    tr(&label)
                }
            }
            _ => labels.get(selected).cloned().unwrap_or_else(|| tr(unset)),
        }
    }

    /// Off, Apple Speech, each environment, then each cloud route.
    fn destinations(&self, cx: &App) -> Vec<(Option<Destination>, String)> {
        let environments = &self.scope.read(cx).data().environments;
        let mut out = vec![(None, key_or_text("dae732e30148d98c", "Off"))];
        if !self.voice_apple_locales.is_empty()
            || matches!(self.grants.destination, Some(Destination::Device))
        {
            out.push((Some(Destination::Device), tr("Apple Speech")));
        }
        out.extend(environments.iter().map(|environment| {
            (
                Some(Destination::Environment {
                    id: environment.id.clone(),
                }),
                environment.label.clone(),
            )
        }));
        if let Some(chosen @ Destination::Environment { id }) = &self.grants.destination
            && !environments.iter().any(|e| &e.id == id)
        {
            out.push((Some(chosen.clone()), tr(UNAVAILABLE)));
        }
        let cloud = self.cloud_transcription_environments(cx);
        for environment in &cloud {
            for provider in CloudSpeechProvider::ALL {
                out.push((
                    Some(Destination::Cloud {
                        environment: environment.id.clone(),
                        provider,
                        model: (provider == CloudSpeechProvider::OpenRouter)
                            .then(|| voice::DEFAULT_OPENROUTER_MODEL.to_owned()),
                    }),
                    provider.label().to_owned(),
                ));
            }
        }
        if let Some(chosen @ Destination::Cloud { environment, .. }) = &self.grants.destination
            && !cloud.iter().any(|candidate| &candidate.id == environment)
        {
            out.push((Some(chosen.clone()), tr(UNAVAILABLE)));
        }
        out
    }

    pub(in crate::ui::settings) fn set_voice_cloud_capability(
        &mut self,
        environment: &str,
        supported: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = if supported {
            self.voice_linked_cloud.insert(environment.to_owned())
        } else {
            self.voice_linked_cloud.remove(environment)
        };
        if changed {
            cx.notify();
        }
    }

    fn cloud_transcription_environments<'a>(
        &self,
        cx: &'a App,
    ) -> Vec<&'a crate::settings_labs::Environment> {
        self.scope
            .read(cx)
            .data()
            .environments
            .iter()
            .filter(|environment| {
                environment.connected
                    && if environment.id == "primary" {
                        self.config.cloud_voice_transcription()
                    } else {
                        self.voice_linked_cloud.contains(&environment.id)
                    }
            })
            .collect()
    }

    fn destination_headings(&self, cx: &App) -> Vec<(usize, SharedString)> {
        let environments = &self.scope.read(cx).data().environments;
        let device = !self.voice_apple_locales.is_empty()
            || matches!(self.grants.destination, Some(Destination::Device));
        let mut headings = Vec::new();
        let mut index = 1;
        if device {
            headings.push((index, tr("On this Mac").into()));
            index += 1;
        }
        if !environments.is_empty() {
            headings.push((index, tr("On an environment").into()));
            index += environments.len();
        }
        if self
            .grants
            .destination
            .as_ref()
            .is_some_and(|destination| {
                matches!(destination, Destination::Environment { id } if !environments.iter().any(|e| &e.id == id))
            })
        {
            index += 1;
        }
        for environment in self.cloud_transcription_environments(cx) {
            headings.push((
                index,
                format_slots("0380a55af2abd035", &[&environment.label])
                    .unwrap_or_else(|| format!("Cloud via {}", environment.label))
                    .into(),
            ));
            index += CloudSpeechProvider::ALL.len();
        }
        headings
    }

    pub(in crate::ui::settings) fn voice_destination_environment(&self) -> Option<String> {
        self.grants
            .destination
            .as_ref()
            .and_then(Destination::environment)
            .map(str::to_owned)
    }

    fn voice_local_environment(&self) -> Option<String> {
        match &self.grants.destination {
            Some(Destination::Environment { id }) => Some(id.clone()),
            _ => None,
        }
    }

    fn load_cloud_voice(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.voice_destination_environment() else {
            return;
        };
        self.voice_cloud_error = None;
        self.send_voice(
            &environment,
            PendingKind::CloudKeys,
            json!({"kind": "cloud-keys"}),
        );
        if matches!(
            self.grants.destination,
            Some(Destination::Cloud {
                provider: CloudSpeechProvider::OpenRouter,
                ..
            })
        ) {
            self.send_voice(
                &environment,
                PendingKind::CloudModels,
                json!({"kind": "cloud-models"}),
            );
        }
        cx.notify();
    }

    pub(super) fn update_read_aloud(
        &mut self,
        change: impl FnOnce(&mut voice::ReadAloudSettings),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.voice.read_aloud);
        self.voice.save();
        cx.notify();
    }

    fn load_synthesis_catalog(&mut self, cx: &mut Context<Self>) {
        let settings = self.voice.read_aloud.clone();
        let Some(environment) = settings.environment else {
            return;
        };
        let Some(provider) = SpeechSynthesisProvider::from_wire(&settings.provider) else {
            return;
        };
        self.voice_synthesis_loading = true;
        self.voice_synthesis_catalog = voice::SynthesisCatalog::default();
        if !self.send_voice(
            &environment,
            PendingKind::SynthesisCatalog,
            json!({"kind": "synthesis-catalog", "provider": provider.wire()}),
        ) {
            self.voice_synthesis_loading = false;
            self.voice_synthesis_catalog.error =
                Some("The environment's connection is unavailable.".to_owned());
        }
        cx.notify();
    }

    pub(super) fn open_voice_key_dialog(
        &mut self,
        purpose: KeyPurpose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (environment, provider) = match &purpose {
            KeyPurpose::Transcription {
                destination:
                    Destination::Cloud {
                        environment,
                        provider,
                        ..
                    },
            } => (environment.clone(), *provider),
            KeyPurpose::ReadAloud {
                environment,
                provider,
            } => (
                environment.clone(),
                provider.cloud().unwrap_or(CloudSpeechProvider::OpenRouter),
            ),
            KeyPurpose::Transcription { .. } => return,
        };
        let config = if environment == "primary" {
            Some(&self.config)
        } else {
            self.worktree_environments
                .get(&environment)
                .map(|settings| &settings.config)
        };
        let sources = config
            .map(|config| config.secret_sources().to_vec())
            .unwrap_or_default();
        let existing = config
            .and_then(|config| config.cloud_credential(provider.wire()))
            .cloned();
        let saved = self
            .voice_cloud_keys
            .as_ref()
            .filter(|(keys_environment, _)| *keys_environment == environment)
            .map(|(_, keys)| keys.get(provider))
            .or_else(|| existing.as_ref().map(crate::secret_source::is_set));
        let secret = cx.new(|cx| SecretField::new("voice-cloud-key", tr("API key"), window, cx));
        secret.update(cx, |field, cx| {
            field.set_sources(&sources, cx);
            if let Some(existing) = &existing {
                field.load(existing, window, cx);
            }
        });
        let secret_subscription = cx.subscribe_in(
            &secret,
            window,
            |this, _, event: &SecretEvent, window, cx| match event {
                SecretEvent::Changed => cx.notify(),
                SecretEvent::Submit => this.save_voice_key(window, cx),
                _ => {}
            },
        );
        let oauth_code = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("Code from OpenRouter"))
                .masked(true)
        });
        let oauth_code_subscription =
            cx.subscribe_in(&oauth_code, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.finish_openrouter_code(cx);
                }
            });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.poll_openrouter_sign_in(cx);
            }
        });
        self.discard_openrouter_requests(&environment);
        self.voice_key_dialog = Some(VoiceKeyDialog {
            purpose,
            provider,
            environment: environment.clone(),
            secret,
            oauth: voice::OpenRouterOAuth::new(environment.clone()),
            oauth_code,
            saved,
            busy: false,
            remove: false,
            error: None,
            _subscriptions: vec![secret_subscription, oauth_code_subscription, activation],
        });
        self.voice_cloud_error = None;
        self.send_voice(
            &environment,
            PendingKind::CloudKeys,
            json!({"kind": "cloud-keys"}),
        );
        if provider == CloudSpeechProvider::OpenRouter {
            self.send_voice(
                &environment,
                PendingKind::CloudModels,
                json!({"kind": "cloud-models"}),
            );
        }
        cx.notify();
    }

    fn close_voice_key_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(environment) = self
            .voice_key_dialog
            .as_ref()
            .map(|dialog| dialog.environment.clone())
        {
            self.discard_openrouter_requests(&environment);
        }
        self.voice_key_dialog = None;
        cx.notify();
    }

    fn discard_openrouter_requests(&mut self, environment: &str) {
        self.voice_pending.retain(|_, pending| {
            pending.environment != environment || !pending.kind.is_openrouter()
        });
    }

    pub(super) fn discard_all_openrouter_requests(&mut self) {
        self.voice_pending
            .retain(|_, pending| !pending.kind.is_openrouter());
    }

    fn cancel_openrouter_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.voice_key_dialog.as_ref() else {
            return;
        };
        let environment = dialog.environment.clone();
        let code = dialog.oauth_code.clone();
        self.discard_openrouter_requests(&environment);
        if let Some(dialog) = self.voice_key_dialog.as_mut() {
            dialog.oauth.cancel();
        }
        code.update(cx, |code, cx| code.set_value(String::new(), window, cx));
        cx.notify();
    }

    fn openrouter_can_write(&self, environment: &str, cx: &App) -> bool {
        self.voice_connected(environment, cx)
            && self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .any(|entry| entry.id == environment && entry.writable)
            && self.voice_grants(environment, ScopeRequirement::OrchestrationOperate, cx)
            && self.voice_grants(environment, ScopeRequirement::SettingsWrite, cx)
    }

    fn start_openrouter_sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.voice_key_dialog.as_ref() else {
            return;
        };
        if dialog.provider != CloudSpeechProvider::OpenRouter || dialog.busy {
            return;
        }
        let environment = dialog.environment.clone();
        if !self.openrouter_can_write(&environment, cx) {
            return;
        }
        let Some(dialog) = self.voice_key_dialog.as_mut() else {
            return;
        };
        if !dialog.oauth.begin() {
            return;
        }
        self.discard_openrouter_requests(&environment);
        if !self.send_openrouter(
            &environment,
            PendingKind::OpenRouterStart,
            OpenRouterSignInRequest::Start,
        ) && let Some(dialog) = self.voice_key_dialog.as_mut()
        {
            dialog
                .oauth
                .failed("The environment's connection is unavailable.");
        }
        cx.notify();
    }

    fn poll_openrouter_sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.voice_key_dialog.as_ref() else {
            return;
        };
        if dialog.provider != CloudSpeechProvider::OpenRouter {
            return;
        }
        let environment = dialog.environment.clone();
        if !self.openrouter_can_write(&environment, cx) {
            return;
        }
        let Some(state) = self
            .voice_key_dialog
            .as_mut()
            .and_then(|dialog| dialog.oauth.begin_status())
        else {
            return;
        };
        if !self.send_openrouter(
            &environment,
            PendingKind::OpenRouterStatus,
            OpenRouterSignInRequest::Status { state },
        ) && let Some(dialog) = self.voice_key_dialog.as_mut()
        {
            dialog
                .oauth
                .status_failed("The environment's connection is unavailable.");
        }
        cx.notify();
    }

    fn finish_openrouter_code(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.voice_key_dialog.as_ref() else {
            return;
        };
        if dialog.provider != CloudSpeechProvider::OpenRouter || dialog.busy || dialog.remove {
            return;
        }
        let environment = dialog.environment.clone();
        let code = dialog.oauth_code.read(cx).value().trim().to_owned();
        if code.is_empty() || !self.openrouter_can_write(&environment, cx) {
            return;
        }
        let Some(state) = self
            .voice_key_dialog
            .as_mut()
            .and_then(|dialog| dialog.oauth.begin_finish())
        else {
            return;
        };
        if !self.send_openrouter(
            &environment,
            PendingKind::OpenRouterFinish,
            OpenRouterSignInRequest::Finish { state, code },
        ) && let Some(dialog) = self.voice_key_dialog.as_mut()
        {
            dialog
                .oauth
                .finish_failed("The environment's connection is unavailable.");
        }
        cx.notify();
    }

    fn open_openrouter_authorization_url(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self
            .voice_key_dialog
            .as_ref()
            .filter(|dialog| self.openrouter_can_write(&dialog.environment, cx))
            .and_then(|dialog| dialog.oauth.authorization_url())
            .map(str::to_owned)
        else {
            return;
        };
        self.voice_oauth_effects.open(&url, cx);
    }

    fn save_voice_key(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.voice_key_dialog.as_ref() else {
            return;
        };
        if dialog.busy
            || !matches!(
                dialog.oauth.phase(),
                voice::OpenRouterPhase::Idle | voice::OpenRouterPhase::SignedIn
            )
        {
            return;
        }
        if matches!(dialog.purpose, KeyPurpose::Transcription { .. })
            && !self
                .cloud_transcription_environments(cx)
                .iter()
                .any(|env| env.id == dialog.environment)
        {
            self.close_voice_key_dialog(cx);
            return;
        }
        let key = if dialog.remove {
            Some(Value::Null)
        } else {
            dialog.secret.read(cx).submission(cx)
        };
        let Some(key) = key else {
            if dialog.saved == Some(true) && !dialog.remove {
                self.activate_voice_key_choice(cx);
            }
            return;
        };
        let environment = dialog.environment.clone();
        let provider = dialog.provider;
        if let Some(dialog) = self.voice_key_dialog.as_mut() {
            dialog.busy = true;
            dialog.error = None;
        }
        if !self.send_voice(
            &environment,
            PendingKind::SetCloudKey,
            json!({
                "kind": "set-cloud-key",
                "provider": provider.wire(),
                "key": key,
            }),
        ) {
            if let Some(dialog) = self.voice_key_dialog.as_mut() {
                dialog.busy = false;
                dialog.error = Some("The environment's connection is unavailable.".to_owned());
            }
        }
        cx.notify();
    }

    fn activate_voice_key_choice(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.voice_key_dialog.take() else {
            return;
        };
        match dialog.purpose {
            KeyPurpose::Transcription { destination } => {
                self.grants.destination = Some(destination);
                self.grants.save();
                self.voice_languages.clear();
                self.voice_downloaded_only = false;
                self.voice_languages_open = false;
                self.voice_sort = ModelSort::Recommended;
                self.voice_search_clear = true;
                self.voice_link_clear = true;
                self.reset_voice_models();
                self.load_cloud_voice(cx);
            }
            KeyPurpose::ReadAloud {
                environment,
                provider,
            } => {
                self.update_read_aloud(
                    |settings| {
                        settings.provider = provider.wire().to_owned();
                        settings.environment = Some(environment);
                        settings.model.clear();
                        settings.voice.clear();
                    },
                    cx,
                );
                self.load_synthesis_catalog(cx);
            }
        }
        cx.notify();
    }

    fn openrouter_sign_in_section(
        &self,
        dialog: &VoiceKeyDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let mut body = Vec::new();
        match dialog.oauth.phase() {
            voice::OpenRouterPhase::Idle => {
                let start = view.clone();
                body.push(
                    button(
                        "settings-openrouter-sign-in",
                        Variant::Outline,
                        !dialog.busy && !dialog.remove,
                        cx,
                    )
                    .debug_selector(|| "settings-openrouter-sign-in".to_owned())
                    .child(if dialog.saved == Some(true) {
                        tr("Sign in again")
                    } else {
                        tr("Sign in with OpenRouter")
                    })
                    .on_click(move |_, _, cx| {
                        start.update(cx, |this, cx| this.start_openrouter_sign_in(cx))
                    })
                    .into_any_element(),
                );
            }
            voice::OpenRouterPhase::Starting => {
                body.push(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(spinner(14., theme.muted_foreground))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(tr("Starting the sign-in…")),
                        )
                        .into_any_element(),
                );
            }
            voice::OpenRouterPhase::Waiting => {
                body.push(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "{} {}",
                            tr("Finish signing in on OpenRouter, then come back here."),
                            tr("Close the browser tab if you want to stop.")
                        ))
                        .into_any_element(),
                );
                let open = view.clone();
                let check = view.clone();
                body.push(
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            button(
                                "settings-openrouter-open",
                                Variant::Outline,
                                !dialog.oauth.is_busy(),
                                cx,
                            )
                            .debug_selector(|| "settings-openrouter-open".to_owned())
                            .child(tr("Open sign-in page"))
                            .on_click(move |_, _, cx| {
                                open.update(cx, |this, cx| {
                                    this.open_openrouter_authorization_url(cx)
                                })
                            }),
                        )
                        .child(
                            button(
                                "settings-openrouter-check",
                                Variant::Ghost,
                                !dialog.oauth.is_busy(),
                                cx,
                            )
                            .debug_selector(|| "settings-openrouter-check".to_owned())
                            .child(tr("Check again"))
                            .on_click(move |_, _, cx| {
                                check.update(cx, |this, cx| this.poll_openrouter_sign_in(cx))
                            }),
                        )
                        .into_any_element(),
                );
                if dialog.oauth.checking() {
                    body.push(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr("Checking your sign-in…"))
                            .into_any_element(),
                    );
                }
            }
            voice::OpenRouterPhase::Code => {
                body.push(
                    labeled(
                        tr("Code from OpenRouter"),
                        field(&dialog.oauth_code, dialog.oauth.is_busy(), window, cx),
                    )
                    .into_any_element(),
                );
                let finish = view.clone();
                body.push(
                    button(
                        "settings-openrouter-finish",
                        Variant::Primary,
                        !dialog.oauth.is_busy()
                            && !dialog.oauth_code.read(cx).value().trim().is_empty(),
                        cx,
                    )
                    .debug_selector(|| "settings-openrouter-finish".to_owned())
                    .child(tr("Finish sign-in"))
                    .on_click(move |_, _, cx| {
                        finish.update(cx, |this, cx| this.finish_openrouter_code(cx))
                    })
                    .into_any_element(),
                );
            }
            voice::OpenRouterPhase::Finishing => {
                body.push(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(spinner(14., theme.muted_foreground))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(tr("Finishing the sign-in…")),
                        )
                        .into_any_element(),
                );
            }
            voice::OpenRouterPhase::SignedIn => {}
        }
        if let Some(error) = dialog.oauth.error() {
            body.push(
                div()
                    .text_sm()
                    .text_color(theme.destructive)
                    .child(tr(error))
                    .into_any_element(),
            );
        }
        if !matches!(
            dialog.oauth.phase(),
            voice::OpenRouterPhase::Idle | voice::OpenRouterPhase::SignedIn
        ) {
            let cancel = view.clone();
            body.push(
                button("settings-openrouter-cancel", Variant::Ghost, true, cx)
                    .debug_selector(|| "settings-openrouter-cancel".to_owned())
                    .child(tr("Back to API key"))
                    .on_click(move |_, window, cx| {
                        cancel.update(cx, |this, cx| this.cancel_openrouter_sign_in(window, cx))
                    })
                    .into_any_element(),
            );
        }
        body.push(
            h_flex()
                .items_center()
                .gap_3()
                .child(div().h(px(1.)).flex_1().bg(theme.border))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr("or paste an API key")),
                )
                .child(div().h(px(1.)).flex_1().bg(theme.border))
                .into_any_element(),
        );
        body
    }

    pub(in crate::ui::settings) fn voice_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.voice_key_dialog.as_ref()?;
        let theme = Tokens::of(cx);
        let environment_label = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|environment| environment.id == dialog.environment)
            .map(|environment| environment.label.clone())
            .unwrap_or_else(|| dialog.environment.clone());
        let connected = self.voice_connected(&dialog.environment, cx);
        let can_manage =
            self.voice_grants(
                &dialog.environment,
                ScopeRequirement::OrchestrationOperate,
                cx,
            ) && self.voice_grants(&dialog.environment, ScopeRequirement::SettingsWrite, cx);
        let company = dialog.provider.company();
        let title = if dialog.remove {
            format("822380c2ff0a8309", &[("company", company)])
                .unwrap_or_else(|| format!("Remove the {company} key?"))
        } else {
            match &dialog.purpose {
                KeyPurpose::Transcription { .. } => {
                    format("1802ae99e5708939", &[("name", dialog.provider.label())]).unwrap_or_else(
                        || format!("Use {} for dictation?", dialog.provider.label()),
                    )
                }
                KeyPurpose::ReadAloud { .. } => {
                    format("06b1ecea7b15828d", &[("name", dialog.provider.label())]).unwrap_or_else(
                        || format!("Read replies aloud with {}?", dialog.provider.label()),
                    )
                }
            }
        };
        let description = if dialog.remove {
            format_slots(
                "d714166664a03cf0",
                &[company, "", &environment_label],
            )
            .unwrap_or_else(|| {
                format!(
                    "Everyone using {company} for dictation or read aloud on {environment_label} will lose access."
                )
            })
        } else if matches!(dialog.purpose, KeyPurpose::ReadAloud { .. }) {
            format_slots(
                "6a2aa7285096e11d",
                &[company, "", &environment_label],
            )
            .unwrap_or_else(|| {
                format!(
                    "Replies you play are sent to {company} through {environment_label}, which bills its API key. The key is shared with dictation."
                )
            })
        } else {
            format!(
                "Audio is sent to {company} through {environment_label}, which bills its API key."
            )
        };
        let mut body = Vec::new();
        if !connected {
            body.push(
                div()
                    .text_sm()
                    .child(
                        format_slots("82c3fa468dc6423c", &[&environment_label]).unwrap_or_else(
                            || format!("Connect to {environment_label} to continue."),
                        ),
                    )
                    .into_any_element(),
            );
        } else if dialog.saved.is_none() {
            body.push(
                div()
                    .text_sm()
                    .child(tr("Checking for an API key…"))
                    .into_any_element(),
            );
        } else if can_manage {
            if dialog.provider == CloudSpeechProvider::OpenRouter
                && self.openrouter_can_write(&dialog.environment, cx)
            {
                body.extend(self.openrouter_sign_in_section(dialog, window, cx));
            }
            body.push(dialog.secret.clone().into_any_element());
            if dialog.saved == Some(true) {
                body.push(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr("Leave blank to keep the saved key."))
                        .into_any_element(),
                );
            }
        } else {
            body.push(
                div()
                    .text_sm()
                    .child(
                        format_slots("e3202f9db28aaf1c", &[&environment_label]).unwrap_or_else(
                            || {
                                format!(
                                    "Ask an administrator on {environment_label} to add an API key."
                                )
                            },
                        ),
                    )
                    .into_any_element(),
            );
        }
        if let Some(error) = &dialog.error {
            body.push(
                div()
                    .text_sm()
                    .text_color(theme.destructive)
                    .child(tr(error))
                    .into_any_element(),
            );
        }
        let typed = dialog.secret.read(cx).submission(cx).is_some();
        let oauth_active = !matches!(
            dialog.oauth.phase(),
            voice::OpenRouterPhase::Idle | voice::OpenRouterPhase::SignedIn
        );
        let enabled =
            !dialog.busy && !oauth_active && (dialog.remove || typed || dialog.saved == Some(true));
        let label = if dialog.remove {
            tr("Remove key")
        } else if typed {
            tr("Save and enable")
        } else if dialog.saved == Some(true) {
            "Use this provider".to_owned()
        } else {
            tr("Save and enable")
        };
        let view = cx.entity();
        let cancel = view.clone();
        let mut footer = vec![
            button("settings-voice-key-cancel", Variant::Outline, true, cx)
                .child(key_or_text("c4a614427d045f96", "Cancel"))
                .on_click(move |_, _, cx| {
                    cancel.update(cx, |this, cx| this.close_voice_key_dialog(cx))
                })
                .into_any_element(),
        ];
        if dialog.saved == Some(true) && !dialog.remove && !oauth_active {
            let remove = view.clone();
            footer.push(
                button(
                    "settings-voice-key-remove",
                    Variant::GhostDestructive,
                    !dialog.busy && !oauth_active,
                    cx,
                )
                .debug_selector(|| "settings-voice-key-remove".to_owned())
                .child(tr("Remove key…"))
                .on_click(move |_, _, cx| {
                    remove.update(cx, |this, cx| {
                        if let Some(dialog) = this.voice_key_dialog.as_mut() {
                            dialog.remove = true;
                            dialog.error = None;
                        }
                        cx.notify();
                    })
                })
                .into_any_element(),
            );
        }
        let save_view = view.clone();
        footer.push(
            button("settings-voice-key-save", Variant::Primary, enabled, cx)
                .debug_selector(|| "settings-voice-key-save".to_owned())
                .child(label)
                .on_click(move |_, window, cx| {
                    save_view.update(cx, |this, cx| this.save_voice_key(window, cx))
                })
                .into_any_element(),
        );
        let dismiss = view.clone();
        Some(dialog_of(
            "settings-voice-key-dialog",
            448.,
            title,
            description,
            body,
            footer,
            move |_, cx| dismiss.update(cx, |this, cx| this.close_voice_key_dialog(cx)),
            cx,
        ))
    }

    fn language_model(&self) -> Option<(Vec<String>, bool)> {
        match self.grants.destination.as_ref()? {
            Destination::Device => Some((self.voice_apple_locales.clone(), true)),
            Destination::Cloud { .. } => Some((
                voice::CLOUD_LANGUAGES
                    .iter()
                    .map(|code| (*code).to_owned())
                    .collect(),
                true,
            )),
            Destination::Environment { .. } => {
                let status = self.voice_catalog.status.as_ref()?;
                status
                    .supported
                    .then(|| (status.languages.clone(), status.supports_language_detection))
            }
        }
    }

    pub(super) fn language_choices(&self) -> Vec<(String, String)> {
        let Some((languages, _)) = self.language_model() else {
            return Vec::new();
        };
        let mut choices = vec![("auto".to_owned(), key_or_text("845177f66a2eebea", "Auto"))];
        let mut languages = languages;
        languages.sort_by_key(|code| voice::language_label(code).to_lowercase());
        languages.dedup();
        if self.voice.language != "auto"
            && !languages.iter().any(|code| code == &self.voice.language)
        {
            choices.push((self.voice.language.clone(), {
                let language = voice::language_label(&self.voice.language);
                format("84e474aeafa24ef5", &[("language", &language)])
                    .unwrap_or_else(|| format!("{language} unavailable"))
            }));
        }
        choices.extend(
            languages
                .into_iter()
                .map(|code| (code.clone(), voice::language_label(&code))),
        );
        choices
    }

    pub(super) fn language_row_disabled(&self) -> Vec<bool> {
        let Some((languages, _)) = self.language_model() else {
            return Vec::new();
        };
        self.language_choices()
            .into_iter()
            .map(|(code, _)| code != "auto" && !languages.contains(&code))
            .collect()
    }

    fn current_read_aloud_choice(&self) -> ReadAloudChoice {
        let settings = &self.voice.read_aloud;
        let environment = settings.environment.clone().unwrap_or_default();
        match settings.provider.as_str() {
            "system" => ReadAloudChoice::System,
            "local" => ReadAloudChoice::Local { environment },
            "xai" => ReadAloudChoice::Cloud {
                environment,
                provider: SpeechSynthesisProvider::Xai,
            },
            "openrouter" => ReadAloudChoice::Cloud {
                environment,
                provider: SpeechSynthesisProvider::OpenRouter,
            },
            "elevenlabs" => ReadAloudChoice::Cloud {
                environment,
                provider: SpeechSynthesisProvider::ElevenLabs,
            },
            _ => ReadAloudChoice::Off,
        }
    }

    pub(super) fn read_aloud_choices(&self, cx: &App) -> Vec<(ReadAloudChoice, String)> {
        let environments = &self.scope.read(cx).data().environments;
        let mut choices = vec![
            (ReadAloudChoice::Off, key_or_text("dae732e30148d98c", "Off")),
            (ReadAloudChoice::System, tr("System voices")),
        ];
        for environment in environments {
            choices.push((
                ReadAloudChoice::Local {
                    environment: environment.id.clone(),
                },
                environment.label.clone(),
            ));
        }
        for environment in environments {
            for provider in SpeechSynthesisProvider::CLOUD {
                choices.push((
                    ReadAloudChoice::Cloud {
                        environment: environment.id.clone(),
                        provider,
                    },
                    provider.label().to_owned(),
                ));
            }
        }
        let current = self.current_read_aloud_choice();
        if !matches!(current, ReadAloudChoice::Off | ReadAloudChoice::System)
            && !choices.iter().any(|(choice, _)| *choice == current)
        {
            choices.push((current, tr(UNAVAILABLE)));
        }
        choices
    }

    fn read_aloud_headings(&self, cx: &App) -> Vec<(usize, SharedString)> {
        let environments = &self.scope.read(cx).data().environments;
        let mut headings = vec![(1, tr("On this device").into())];
        let mut index = 2;
        if !environments.is_empty() {
            headings.push((index, tr("On an environment").into()));
            index += environments.len();
        }
        for environment in environments {
            headings.push((
                index,
                format_slots("0380a55af2abd035", &[&environment.label])
                    .unwrap_or_else(|| format!("Cloud via {}", environment.label))
                    .into(),
            ));
            index += SpeechSynthesisProvider::CLOUD.len();
        }
        headings
    }

    fn read_aloud_model(&self) -> String {
        if self.voice.read_aloud.model.is_empty() {
            self.voice_synthesis_catalog.default_model.clone()
        } else {
            self.voice.read_aloud.model.clone()
        }
    }

    fn read_aloud_voices(&self) -> Vec<(String, String)> {
        if self.voice.read_aloud.provider == "system" {
            return Vec::new();
        }
        let model = self.read_aloud_model();
        self.voice_synthesis_catalog
            .model(&model)
            .map(|model| {
                model
                    .voices
                    .iter()
                    .map(|voice| (voice.clone(), model.voice_name(voice)))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn reap_voice_preview(&mut self) {
        if self
            .voice_preview
            .as_mut()
            .is_some_and(|preview| preview.child.try_wait().ok().flatten().is_some())
        {
            self.voice_preview = None;
        }
    }

    pub(super) fn stop_voice_preview(&mut self) {
        if let Some(mut preview) = self.voice_preview.take() {
            preview.stop();
        }
    }

    fn play_preview_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.stop_voice_preview();
        match std::process::Command::new("/usr/bin/afplay")
            .arg(&path)
            .spawn()
        {
            Ok(child) => {
                self.voice_preview = Some(VoicePreview {
                    child,
                    file: Some(path.into()),
                });
                self.voice_preview_error = None;
            }
            Err(_) => {
                let _ = std::fs::remove_file(path);
                self.voice_preview_error =
                    Some("The generated speech could not be played.".to_owned());
            }
        }
        cx.notify();
    }

    fn start_read_aloud_preview(&mut self, cx: &mut Context<Self>) {
        self.stop_voice_preview();
        self.voice_preview_error = None;
        let settings = self.voice.read_aloud.clone();
        let text = "This is T3 Code. Your agent's response is ready to read aloud.";
        if settings.provider == "system" {
            let mut command = std::process::Command::new("/usr/bin/say");
            command
                .arg("-r")
                .arg((175. * settings.speed).round().to_string());
            if !settings.voice.is_empty() {
                command.arg("-v").arg(&settings.voice);
            }
            match command.arg(text).spawn() {
                Ok(child) => {
                    self.voice_preview = Some(VoicePreview { child, file: None });
                }
                Err(_) => {
                    self.voice_preview_error = Some("System voices are not available.".to_owned());
                }
            }
            cx.notify();
            return;
        }
        let Some(environment) = settings.environment.clone() else {
            self.voice_preview_error =
                Some("Connect to the read-aloud environment first.".to_owned());
            cx.notify();
            return;
        };
        let Some(provider) = SpeechSynthesisProvider::from_wire(&settings.provider) else {
            return;
        };
        let request = json!({
            "text": text,
            "model": self.read_aloud_model(),
            "voice": settings.voice,
            "speed": settings.speed,
            "language": settings.language,
        });
        self.voice_synthesis_loading = true;
        if !self.send_voice(
            &environment,
            PendingKind::SynthesisStart,
            json!({
                "kind": "synthesis-start",
                "provider": provider.wire(),
                "request": request,
            }),
        ) {
            self.voice_synthesis_loading = false;
            self.voice_preview_error =
                Some("The environment's connection is unavailable.".to_owned());
        }
        cx.notify();
    }

    pub(super) fn pick_voice(
        &mut self,
        pick: Pick,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pick {
            Pick::Shortcut => {
                let mode = voice::SHORTCUTS[index.min(2)].0.to_owned();
                self.update_voice(|v| v.shortcut = mode, cx);
            }
            Pick::Destination => {
                if let Some((destination, _)) = self.destinations(cx).get(index).cloned()
                    && self.grants.destination != destination
                {
                    if let Some(Destination::Cloud { .. }) = destination {
                        self.open_voice_key_dialog(
                            KeyPurpose::Transcription {
                                destination: destination.clone().expect("cloud destination"),
                            },
                            window,
                            cx,
                        );
                    } else {
                        self.grants.destination = destination;
                        self.grants.save();
                        self.voice_languages.clear();
                        self.voice_downloaded_only = false;
                        self.voice_languages_open = false;
                        self.voice_sort = ModelSort::Recommended;
                        self.voice_search_clear = true;
                        self.voice_link_clear = true;
                        self.reset_voice_models();
                    }
                }
            }
            Pick::Language => {
                if let Some((code, _)) = self.language_choices().get(index).cloned() {
                    self.update_voice(|voice| voice.language = code, cx);
                }
            }
            Pick::ReadAloudProvider => {
                if let Some((choice, _)) = self.read_aloud_choices(cx).get(index).cloned() {
                    match choice {
                        ReadAloudChoice::Off => self.update_read_aloud(
                            |settings| {
                                settings.provider = "off".to_owned();
                                settings.environment = None;
                                settings.model.clear();
                                settings.voice.clear();
                            },
                            cx,
                        ),
                        ReadAloudChoice::System => self.update_read_aloud(
                            |settings| {
                                settings.provider = "system".to_owned();
                                settings.environment = None;
                                settings.model.clear();
                                settings.voice.clear();
                            },
                            cx,
                        ),
                        ReadAloudChoice::Local { environment } => {
                            self.update_read_aloud(
                                |settings| {
                                    settings.provider = "local".to_owned();
                                    settings.environment = Some(environment.clone());
                                    settings.model.clear();
                                    settings.voice.clear();
                                },
                                cx,
                            );
                            self.load_synthesis_catalog(cx);
                        }
                        ReadAloudChoice::Cloud {
                            environment,
                            provider,
                        } => self.open_voice_key_dialog(
                            KeyPurpose::ReadAloud {
                                environment,
                                provider,
                            },
                            window,
                            cx,
                        ),
                    }
                }
            }
            Pick::ReadAloudModel => {
                if let Some(model) = self
                    .voice_synthesis_catalog
                    .models
                    .get(index)
                    .map(|model| model.id.clone())
                {
                    self.update_read_aloud(
                        |settings| {
                            settings.model = model;
                            settings.voice.clear();
                        },
                        cx,
                    );
                }
            }
            Pick::ReadAloudVoice => {
                let voice = if index == 0 {
                    Some(String::new())
                } else {
                    self.read_aloud_voices()
                        .get(index - 1)
                        .map(|(id, _)| id.clone())
                };
                if let Some(voice) = voice {
                    self.update_read_aloud(|settings| settings.voice = voice, cx);
                }
            }
            Pick::ReadAloudSpeed => {
                if let Some(speed) = READ_ALOUD_SPEEDS.get(index) {
                    self.update_read_aloud(|settings| settings.speed = *speed, cx);
                }
            }
            Pick::CloudModel => {
                if let Some(model) = self.voice_cloud_models.get(index) {
                    let model = model.id.clone();
                    if let Some(Destination::Cloud { model: current, .. }) =
                        &mut self.grants.destination
                    {
                        *current = Some(model);
                        self.grants.save();
                    }
                    cx.notify();
                }
            }
            Pick::Acceleration => {
                if let Some((value, _)) = self.acceleration_options().get(index).cloned() {
                    self.voice_effect(
                        PendingKind::Acceleration,
                        json!({"kind": "acceleration", "acceleration": value}),
                        cx,
                    );
                }
            }
            Pick::UnloadTimeout => {
                if let Some((value, _)) = voice::UNLOAD_TIMEOUTS.get(index) {
                    self.voice_effect(
                        PendingKind::UnloadTimeout,
                        json!({"kind": "unload-timeout", "timeout": value}),
                        cx,
                    );
                }
            }
            Pick::SpeechSort => {
                self.voice_sort = ModelSort::from_index(index);
            }
            Pick::Prompt => {
                let custom = index == 1;
                self.update_voice(
                    |v| {
                        v.custom_prompt = custom;
                        if custom && v.instructions.trim().is_empty() {
                            v.instructions = voice::DEFAULT_PROMPT.to_owned();
                        }
                    },
                    cx,
                );
            }
            _ => {}
        }
        self.close_menu(window, cx);
    }

    fn update_voice(&mut self, change: impl FnOnce(&mut VoiceSettings), cx: &mut Context<Self>) {
        change(&mut self.voice);
        self.voice.save();
        cx.notify();
    }

    /// Puts the saved text into the unfocused fields, as the web's controlled inputs show it.
    pub(super) fn sync_voice(&self, window: &mut Window, cx: &mut Context<Self>) {
        let area = &self.instructions;
        let want = self.voice.instructions.clone();
        let focused = area.read(cx).focus_handle(cx).is_focused(window);
        if !focused && area.read(cx).value().as_ref() != want.as_str() {
            area.update(cx, |state, cx| state.set_value(want, window, cx));
        }
        let want = self.voice.correction_word.clone();
        let focused = self.correction.read(cx).focus_handle(cx).is_focused(window);
        if !focused && self.correction.read(cx).value().as_ref() != want.as_str() {
            self.correction
                .update(cx, |state, cx| state.set_value(want, window, cx));
        }
        let want = self.voice.read_aloud.voice.clone();
        let voice_input = &self.voice_read_aloud_voice;
        let focused = voice_input.read(cx).focus_handle(cx).is_focused(window);
        if !focused && voice_input.read(cx).value().as_ref() != want.as_str() {
            voice_input.update(cx, |state, cx| state.set_value(want, window, cx));
        }
    }

    pub(super) fn change_instructions(&mut self, cx: &mut Context<Self>) {
        let text: String = self
            .instructions
            .read(cx)
            .value()
            .chars()
            .take(voice::INSTRUCTIONS_MAX)
            .collect();
        if self.voice.custom_prompt && text != self.voice.instructions {
            self.update_voice(|v| v.instructions = text, cx);
        }
    }

    pub(super) fn commit_correction(&mut self, cx: &mut Context<Self>) {
        let text: String = self
            .correction
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(voice::TERM_MAX)
            .collect();
        if text != self.voice.correction_word {
            self.update_voice(|v| v.correction_word = text, cx);
        }
    }

    fn words(&self, which: Dictionary, ctx: &Ctx) -> Vec<Word> {
        match which {
            Dictionary::Mine => self.voice.words.clone(),
            Dictionary::Shared => voice::words_of(&self.value(Field::SpeechWords, ctx)),
        }
    }

    fn dictionary_disabled(&self, which: Dictionary, ctx: &Ctx, cx: &App) -> bool {
        which == Dictionary::Shared
            && (!ctx.connected
                || self.gate(Field::SpeechWords, cx).is_some()
                || (ctx.in_project && ctx.members.is_empty()))
    }

    fn set_words(&mut self, which: Dictionary, words: Vec<Word>, cx: &mut Context<Self>) {
        match which {
            Dictionary::Mine => self.update_voice(|v| v.words = words, cx),
            Dictionary::Shared => self.write(
                vec![(Field::SpeechWords, Some(voice::encode_words(&words)))],
                cx,
            ),
        }
    }

    pub(super) fn add_words(
        &mut self,
        which: Dictionary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.ctx(cx);
        let editor = &self.editors[which.index()];
        let draft = editor.draft.read(cx).value().to_string();
        let mut words = self.words(which, &ctx);
        let terms = voice::parse_terms(&draft, &words);
        if !voice::can_add(
            &terms,
            words.len(),
            self.dictionary_disabled(which, &ctx, cx),
        ) {
            return;
        }
        words.extend(terms.into_iter().map(|term| Word {
            term,
            aliases: Vec::new(),
        }));
        self.set_words(which, words, cx);
        self.editors[which.index()]
            .draft
            .update(cx, |state, cx| state.set_value("", window, cx));
    }

    pub(super) fn add_alias(
        &mut self,
        which: Dictionary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.ctx(cx);
        let editor = &self.editors[which.index()];
        let Some(index) = editor.alias_for else {
            return;
        };
        let draft = editor.alias.read(cx).value().to_string();
        let Some(next) = voice::add_alias(&self.words(which, &ctx), index, &draft) else {
            return;
        };
        self.editors[which.index()].alias_for = None;
        self.set_words(which, next, cx);
        self.editors[which.index()]
            .alias
            .update(cx, |state, cx| state.set_value("", window, cx));
    }

    pub(super) fn cancel_alias(&mut self, which: Dictionary, cx: &mut Context<Self>) {
        if self.editors[which.index()].alias_for.take().is_some() {
            cx.notify();
        }
    }

    fn begin_alias(
        &mut self,
        which: Dictionary,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = &mut self.editors[which.index()];
        editor.alias_for = Some(index);
        let input = editor.alias.clone();
        input.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn voice_input(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let refresh = {
            let view = view.clone();
            icon_button("settings-refresh-microphones", Variant::Outline, true, cx)
                .tooltip(tooltip(tr("Refresh microphones")))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.voice = VoiceSettings::load();
                        this.refresh_voice_devices(cx);
                        cx.notify();
                    })
                })
                .child(glyph(Icons::RefreshCw, 16., theme.muted_foreground))
                .into_any_element()
        };
        let order = self.voice.order();
        let count = order.len();
        let in_use = voice::preferred_microphone(&order, &self.voice_devices).key();
        let devices_known = voice::devices_known(&self.voice_devices);
        let mut list = v_flex()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border.opacity(0.6));
        for (index, mic) in order.iter().enumerate() {
            let key = mic.key();
            let name = mic.name();
            let is_in_use = key == in_use;
            let not_connected =
                devices_known && !voice::microphone_connected(mic, &self.voice_devices);
            let forget = (*mic != Mic::Default).then(|| {
                let (view, key) = (view.clone(), key.clone());
                icon_button(
                    ("settings-forget-microphone", index),
                    Variant::GhostMuted,
                    true,
                    cx,
                )
                .tooltip(tooltip(
                    format("83cae9e2273bb008", &[("name", &name)])
                        .unwrap_or_else(|| format!("Forget {name}")),
                ))
                .on_click(move |_, _, cx| {
                    let key = key.clone();
                    view.update(cx, |this, cx| {
                        let next = voice::forget_microphone(&this.voice.order(), &key);
                        this.update_voice(|v| v.microphones = next, cx)
                    })
                })
                .child(Icon::new(Icons::X).size(px(14.)))
            });
            let step =
                |id: &'static str, steps: isize, icon: Icons, enabled: bool, label: String| {
                    let (view, key) = (view.clone(), key.clone());
                    icon_button((id, index), Variant::GhostMuted, enabled, cx)
                        .size(px(24.))
                        .debug_selector(move || format!("{id}-{index}"))
                        .tooltip(tooltip(label))
                        .when(enabled, |button| {
                            button.on_click(move |_, _, cx| {
                                let key = key.clone();
                                view.update(cx, |this, cx| {
                                    let next =
                                        voice::move_microphone(&this.voice.order(), &key, steps);
                                    this.update_voice(|v| v.microphones = next, cx)
                                })
                            })
                        })
                        .child(Icon::new(icon).size(px(14.)))
                };
            list = list.child(
                h_flex()
                    .id(("settings-microphone", index))
                    .items_center()
                    .gap_2()
                    .py(px(6.))
                    .pl_3()
                    .pr(px(6.))
                    .when(index > 0, |item| {
                        item.border_t_1().border_color(theme.border.opacity(0.6))
                    })
                    .child(
                        div()
                            .w(px(16.))
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child((index + 1).to_string()),
                    )
                    .child(div().flex_1().min_w_0().text_sm().child(name.clone()))
                    .when(is_in_use, |item| {
                        item.child(
                            div()
                                .debug_selector(move || {
                                    format!("settings-microphone-in-use-{index}")
                                })
                                .rounded(px(4.))
                                .bg(gpui::rgb(SUCCESS).opacity(0.12))
                                .px_1()
                                .text_size(px(11.))
                                .text_color(gpui::rgb(if theme.dark { 0x34d399 } else { 0x047857 }))
                                .child(key_or_text("d6d44db75e57322b", "In use")),
                        )
                    })
                    .when(not_connected && !is_in_use, |item| {
                        item.child(
                            div()
                                .debug_selector(move || {
                                    format!("settings-microphone-disconnected-{index}")
                                })
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(tr("Not connected")),
                        )
                    })
                    .child(
                        div()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(theme.muted_foreground.opacity(0.7))
                            .child(Icon::new(Icons::GripVertical).size(px(14.))),
                    )
                    .child(
                        h_flex()
                            .gap(px(2.))
                            .child(step(
                                "settings-move-microphone-up",
                                -1,
                                Icons::ArrowUp,
                                index > 0,
                                format("77ed3a8ee4c895f3", &[("name", &name)])
                                    .unwrap_or_else(|| format!("Move {name} up")),
                            ))
                            .child(step(
                                "settings-move-microphone-down",
                                1,
                                Icons::ArrowDown,
                                index + 1 < count,
                                format("efea9381e4240de0", &[("name", &name)])
                                    .unwrap_or_else(|| format!("Move {name} down")),
                            ))
                            .child(match forget {
                                Some(forget) => forget.into_any_element(),
                                None => div().size(px(24.)).into_any_element(),
                            }),
                    ),
            );
        }
        let microphone = row_with_preview(
            tr("Microphone"),
            tr("Voice input uses the first connected microphone in this list."),
            None,
            refresh,
            div().mt_3().pb_2().child(list).into_any_element(),
            self.wide,
            cx,
        )
        .debug_selector(|| format!("voice-row-{}", tr("Microphone")));
        let test = self.voice_microphone_test(window, cx);
        let selected = voice::shortcut_index(&self.voice.shortcut);
        let hint = tr(voice::SHORTCUTS[selected].2);
        let shortcut = row(
            tr("Dictation shortcut"),
            format!("{hint}."),
            None,
            self.select(Pick::Shortcut, selected, 192., None, cx),
            self.wide,
            cx,
        );
        let _ = window;
        section(
            key_or_text("5012753505e77a68", "Input"),
            group(
                vec![
                    microphone.into_any_element(),
                    test.into_any_element(),
                    shortcut.into_any_element(),
                ],
                cx,
            ),
        )
        .into_any_element()
    }

    fn voice_microphone_test(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let phase = self.voice_mic_test;
        let view = cx.entity();
        let control = match phase {
            MicTest::Starting => button("settings-test-microphone", Variant::Outline, false, cx)
                .debug_selector(|| "settings-test-microphone".to_owned())
                .child(glyph(Icons::Mic, 16., theme.muted_foreground).mx(px(-2.)))
                .child(tr("Opening…"))
                .into_any_element(),
            MicTest::Recording => button("settings-test-microphone", Variant::Outline, true, cx)
                .debug_selector(|| "settings-test-microphone".to_owned())
                .on_click({
                    let view = view.clone();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| this.stop_mic_test(cx));
                    }
                })
                .child(glyph(Icons::Square, 16., theme.foreground).mx(px(-2.)))
                .child(key_or_text("0be6b2546df12f66", "Stop"))
                .into_any_element(),
            MicTest::Idle | MicTest::Ready => {
                let again = phase == MicTest::Ready;
                button("settings-test-microphone", Variant::Outline, true, cx)
                    .debug_selector(|| "settings-test-microphone".to_owned())
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.start_mic_test(cx));
                        }
                    })
                    .child(
                        glyph(
                            if again { Icons::RotateCcw } else { Icons::Mic },
                            16.,
                            theme.foreground,
                        )
                        .mx(px(-2.)),
                    )
                    .child(if again {
                        tr("Record again")
                    } else {
                        tr("Record")
                    })
                    .into_any_element()
            }
        };
        let cancel = || {
            let view = view.clone();
            icon_button(
                "settings-test-microphone-cancel",
                Variant::GhostMuted,
                true,
                cx,
            )
            .debug_selector(|| "settings-test-microphone-cancel".to_owned())
            .tooltip(tooltip(tr("Cancel microphone test")))
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.cancel_mic_test(cx));
            })
            .child(Icon::new(Icons::X).size(px(14.)))
            .into_any_element()
        };
        let preview =
            if let Some(error) = self.voice_mic_error.clone() {
                Some(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(gpui::rgb(0xef4444))
                                .child(tr(&error)),
                        )
                        .child(cancel())
                        .into_any_element(),
                )
            } else {
                match phase {
                    MicTest::Starting => Some(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr("Opening microphone…")),
                            )
                            .child(cancel())
                            .into_any_element(),
                    ),
                    MicTest::Recording => Some(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().size(px(6.)).rounded_full().bg(gpui::rgb(0xef4444)))
                            .child(
                                div()
                                    .w(px(96.))
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(theme.muted_foreground.opacity(0.2))
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(self.voice_mic_level.clamp(0., 1.)))
                                            .rounded_full()
                                            .bg(theme.primary),
                                    ),
                            )
                            .child(
                                div()
                                    .ml_auto()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "{} / {}",
                                        format_time(self.voice_mic_elapsed.as_secs_f32()),
                                        format_time(voice_audio::TEST_RECORDING_SECONDS as f32)
                                    )),
                            )
                            .child(cancel())
                            .into_any_element(),
                    ),
                    MicTest::Ready => self.voice_recording.clone().map(|recording| {
                        let duration = recording.duration_secs();
                        let position = self.voice_playback_position.min(duration.max(0.));
                        let playing = self.voice_playback_playing;
                        let play_view = view.clone();
                        let seek_view = view.clone();
                        let discard_view = view.clone();
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                icon_button(
                                    "settings-test-microphone-play",
                                    Variant::Outline,
                                    true,
                                    cx,
                                )
                                .debug_selector(|| "settings-test-microphone-play".to_owned())
                                .tooltip(tooltip(if playing {
                                    tr("Pause recording")
                                } else {
                                    tr("Play recording")
                                }))
                                .on_click(move |_, _, cx| {
                                    play_view.update(cx, |this, cx| this.toggle_playback(cx));
                                })
                                .child(
                                    Icon::new(if playing { Icons::Pause } else { Icons::Play })
                                        .size(px(14.)),
                                ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .debug_selector(|| {
                                        "settings-test-microphone-position".to_owned()
                                    })
                                    .child(slider(
                                        "settings-test-microphone-position",
                                        crate::settings_appearance::Slide {
                                            min: 0,
                                            max: (duration * 1000.).round().max(1.) as u32,
                                            step: 10,
                                            default: 0,
                                        },
                                        (position * 1000.).round() as u32,
                                        std::rc::Rc::new(move |value, _, cx| {
                                            seek_view.update(cx, |this, cx| {
                                                this.seek_playback(value as f32 / 1000., cx);
                                            });
                                        }),
                                        window,
                                        cx,
                                    )),
                            )
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                format!("{} / {}", format_time(position), format_time(duration)),
                            ))
                            .child(
                                icon_button(
                                    "settings-test-microphone-discard",
                                    Variant::GhostMuted,
                                    true,
                                    cx,
                                )
                                .debug_selector(|| "settings-test-microphone-discard".to_owned())
                                .tooltip(tooltip(tr("Discard recording")))
                                .on_click(move |_, _, cx| {
                                    discard_view.update(cx, |this, cx| {
                                        this.discard_recording(cx);
                                    });
                                })
                                .child(Icon::new(Icons::X).size(px(14.))),
                            )
                            .into_any_element()
                    }),
                    MicTest::Idle => None,
                }
            };
        let title = tr("Test microphone");
        let description =
            tr("Record ten seconds and play it back. The audio stays on this device.");
        match preview {
            Some(preview) => row_with_preview(
                title,
                description,
                None,
                control,
                div().mt_3().pb_2().child(preview).into_any_element(),
                self.wide,
                cx,
            )
            .into_any_element(),
            None => row(title, description, None, control, self.wide, cx).into_any_element(),
        }
    }

    fn sync_voice_device_poll(&mut self, cx: &mut Context<Self>) {
        if !self.voice_active {
            self.voice_device_poll = None;
            return;
        }
        if self.voice_device_poll.is_some() {
            return;
        }
        self.refresh_voice_devices(cx);
        self.voice_device_poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update(cx, |this, cx| this.refresh_voice_devices(cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub(super) fn refresh_voice_devices(&mut self, cx: &mut Context<Self>) {
        let devices = self.voice_audio.input_devices();
        let changed = devices != self.voice_devices;
        self.voice_devices = devices;
        let order = self.voice.order();
        let remembered = voice::remember_microphones(&order, &self.voice_devices);
        if remembered != order {
            self.update_voice(|settings| settings.microphones = remembered, cx);
        } else if changed {
            cx.notify();
        }
    }

    fn start_mic_test(&mut self, cx: &mut Context<Self>) {
        self.cancel_mic_test(cx);
        self.voice_mic_error = None;
        self.voice_mic_test = MicTest::Starting;
        let order = self.voice.order();
        let preferred = voice::preferred_microphone(&order, &self.voice_devices);
        let device_id = match preferred {
            Mic::Device { id, .. } => Some(id),
            Mic::Default => None,
        };
        let (events, receiver) = async_channel::unbounded();
        match self.voice_audio.start_capture(device_id.as_deref(), events) {
            Ok(capture) => {
                self.voice_capture = Some(capture);
                self.voice_capture_events = Some(receiver.clone());
                self.voice_capture_buffer.clear();
                self.voice_mic_elapsed = Duration::ZERO;
                self.voice_mic_test = MicTest::Recording;
                self.start_capture_pump(receiver, cx);
                self.start_mic_timer(cx);
                self.refresh_voice_devices(cx);
            }
            Err(message) => {
                self.voice_mic_test = MicTest::Idle;
                self.voice_mic_error = Some(microphone_error(&message));
            }
        }
        cx.notify();
    }

    fn start_capture_pump(
        &mut self,
        receiver: async_channel::Receiver<CaptureEvent>,
        cx: &mut Context<Self>,
    ) {
        self.voice_capture_pump = Some(cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                if this
                    .update(cx, |this, cx| this.on_capture_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn on_capture_event(&mut self, event: CaptureEvent, cx: &mut Context<Self>) {
        match event {
            CaptureEvent::Samples(samples) => {
                if self.voice_mic_test == MicTest::Recording {
                    self.voice_capture_buffer.extend(samples);
                }
            }
            CaptureEvent::Level(level) => {
                self.voice_mic_level = level;
                cx.notify();
            }
            CaptureEvent::Error(message) => {
                self.voice_mic_error = Some(microphone_error(&message));
                self.finish_mic_test(cx);
            }
            CaptureEvent::Ended => {
                if self.voice_mic_test == MicTest::Recording {
                    self.finish_mic_test(cx);
                }
            }
        }
    }

    fn start_mic_timer(&mut self, cx: &mut Context<Self>) {
        self.voice_mic_timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let keep = this
                    .update(cx, |this, cx| {
                        if this.voice_mic_test != MicTest::Recording {
                            return false;
                        }
                        this.voice_mic_elapsed += Duration::from_millis(100);
                        if this.voice_mic_elapsed >= RECORDING_LIMIT {
                            this.finish_mic_test(cx);
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn stop_capture(&mut self) {
        if let Some(mut capture) = self.voice_capture.take() {
            capture.stop();
        }
        self.voice_capture_events = None;
    }

    fn stop_mic_test(&mut self, cx: &mut Context<Self>) {
        self.voice_capture_pump = None;
        self.voice_mic_timer = None;
        self.stop_capture();
        self.finish_mic_test(cx);
    }

    fn finish_mic_test(&mut self, cx: &mut Context<Self>) {
        if self.voice_mic_test != MicTest::Recording {
            return;
        }
        self.stop_capture();
        let samples = std::mem::take(&mut self.voice_capture_buffer);
        self.voice_mic_level = 0.;
        if samples.is_empty() {
            self.voice_mic_test = MicTest::Idle;
            if self.voice_mic_error.is_none() {
                self.voice_mic_error = Some(tr("No audio was recorded. Try again."));
            }
        } else {
            self.voice_recording = Some(Recording {
                samples,
                sample_rate: voice_audio::TRANSCRIPTION_SAMPLE_RATE,
            });
            self.voice_mic_test = MicTest::Ready;
        }
        cx.notify();
    }

    pub(super) fn cancel_mic_test(&mut self, cx: &mut Context<Self>) {
        self.voice_capture_pump = None;
        self.voice_mic_timer = None;
        self.stop_capture();
        self.stop_playback();
        self.voice_capture_buffer.clear();
        self.voice_recording = None;
        self.voice_mic_error = None;
        self.voice_mic_level = 0.;
        self.voice_mic_elapsed = Duration::ZERO;
        self.voice_playback_position = 0.;
        self.voice_mic_test = MicTest::Idle;
        cx.notify();
    }

    fn start_playback(&mut self, cx: &mut Context<Self>) {
        self.stop_playback();
        let Some(recording) = self.voice_recording.clone() else {
            return;
        };
        let (events, receiver) = async_channel::unbounded();
        match self.voice_audio.play(&recording, events) {
            Ok(playback) => {
                self.voice_playback = Some(playback);
                self.voice_playback_events = Some(receiver.clone());
                self.voice_playback_position = 0.;
                self.voice_playback_playing = true;
                self.start_playback_pump(receiver, cx);
                self.start_playback_timer(cx);
            }
            Err(message) => {
                self.voice_mic_error = Some(message);
            }
        }
        cx.notify();
    }

    fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        let Some(playback) = self.voice_playback.as_mut() else {
            self.start_playback(cx);
            return;
        };
        let result = if playback.is_playing() {
            playback.pause()
        } else {
            playback.play()
        };
        match result {
            Ok(()) => self.voice_playback_playing = playback.is_playing(),
            Err(message) => self.voice_mic_error = Some(message),
        }
        cx.notify();
    }

    fn seek_playback(&mut self, seconds: f32, cx: &mut Context<Self>) {
        if let Some(playback) = self.voice_playback.as_mut() {
            playback.seek(seconds);
            self.voice_playback_position = seconds;
        }
        cx.notify();
    }

    fn start_playback_pump(
        &mut self,
        receiver: async_channel::Receiver<PlaybackEvent>,
        cx: &mut Context<Self>,
    ) {
        self.voice_playback_pump = Some(cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                if this
                    .update(cx, |this, cx| this.on_playback_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn on_playback_event(&mut self, event: PlaybackEvent, cx: &mut Context<Self>) {
        match event {
            PlaybackEvent::Ended => {
                if let Some(playback) = self.voice_playback.as_ref() {
                    self.voice_playback_position = playback.position();
                }
                self.voice_playback_playing = false;
                cx.notify();
            }
            PlaybackEvent::Error(message) => {
                self.voice_mic_error = Some(message);
                self.voice_playback_playing = false;
                cx.notify();
            }
        }
    }

    fn start_playback_timer(&mut self, cx: &mut Context<Self>) {
        self.voice_playback_timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let keep = this
                    .update(cx, |this, cx| {
                        let Some(playback) = this.voice_playback.as_ref() else {
                            return false;
                        };
                        this.voice_playback_position = playback.position();
                        let playing = this.voice_playback_playing;
                        if playing {
                            cx.notify();
                        }
                        playing
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    fn stop_playback(&mut self) {
        self.voice_playback_pump = None;
        self.voice_playback_timer = None;
        if let Some(mut playback) = self.voice_playback.take() {
            playback.stop();
        }
        self.voice_playback_events = None;
        self.voice_playback_playing = false;
    }

    fn discard_recording(&mut self, cx: &mut Context<Self>) {
        self.stop_playback();
        self.voice_recording = None;
        self.voice_playback_position = 0.;
        self.voice_mic_error = None;
        self.voice_mic_test = MicTest::Idle;
        cx.notify();
    }

    fn voice_transcription(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let destinations = self.destinations(cx);
        let selected = destinations
            .iter()
            .position(|(id, _)| *id == self.grants.destination)
            .unwrap_or(0);
        let destination_value = self.grants.destination.clone();
        let is_device = matches!(destination_value, Some(Destination::Device));
        let cloud_provider = destination_value.as_ref().and_then(Destination::provider);
        let select = self.select(Pick::Destination, selected, 224., None, cx);
        let destination_control = match &destination_value {
            Some(destination @ Destination::Cloud { .. }) => {
                let view = view.clone();
                let destination = destination.clone();
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(select)
                    .child(
                        icon_button("settings-voice-manage-key", Variant::Ghost, true, cx)
                            .debug_selector(|| "settings-voice-manage-key".to_owned())
                            .tooltip(tooltip(tr("Manage key")))
                            .on_click(move |_, window, cx| {
                                let destination = destination.clone();
                                view.update(cx, |this, cx| {
                                    this.open_voice_key_dialog(
                                        KeyPurpose::Transcription { destination },
                                        window,
                                        cx,
                                    )
                                })
                            })
                            .child(Icon::new(Icons::KeyRound).size(px(14.))),
                    )
                    .into_any_element()
            }
            _ => select,
        };
        let destination = row(
            tr("Transcribe with"),
            tr("Where your speech is turned into text."),
            None,
            destination_control,
            self.wide,
            cx,
        );
        let silence = self.voice.silence_filtering;
        let silence_view = view.clone();
        let silence_reason = if is_device {
            Some(tr("Apple Speech handles silence itself."))
        } else if cloud_provider == Some(CloudSpeechProvider::OpenAi) {
            Some(tr("OpenAI handles silence itself."))
        } else {
            None
        };
        let silence_enabled = silence_reason.is_none();
        let silence_row = row(
            tr("Silence filtering"),
            if is_device {
                tr("Apple Speech handles silence itself.")
            } else if cloud_provider == Some(CloudSpeechProvider::OpenAi) {
                tr("OpenAI handles silence itself.")
            } else {
                tr("Skip silence and background noise before transcribing.")
            },
            None,
            Self::inert(
                "settings-speech-silence-filtering",
                silence_reason,
                switch(
                    "settings-speech-silence-filtering",
                    silence,
                    Rc::new(move |_, cx| {
                        if !silence_enabled {
                            return;
                        }
                        silence_view.update(cx, |this, cx| {
                            this.update_voice(|v| v.silence_filtering = !silence, cx)
                        })
                    }),
                    window,
                    cx,
                ),
            ),
            self.wide,
            cx,
        );
        let fillers = self.voice.remove_fillers;
        let filler_reason = is_device.then(|| tr("Not available with Apple Speech."));
        let filler_enabled = filler_reason.is_none();
        let filler_row = row(
            tr("Remove filler words"),
            if is_device {
                tr("Not available with Apple Speech.")
            } else {
                tr("Drop \u{201c}um\u{201d} and \u{201c}uh\u{201d} from transcripts.")
            },
            None,
            Self::inert(
                "settings-remove-filler-words",
                filler_reason,
                switch(
                    "settings-remove-filler-words",
                    fillers,
                    Rc::new(move |_, cx| {
                        if !filler_enabled {
                            return;
                        }
                        view.update(cx, |this, cx| {
                            this.update_voice(|v| v.remove_fillers = !fillers, cx)
                        })
                    }),
                    window,
                    cx,
                ),
            ),
            self.wide,
            cx,
        );
        let mut rows = vec![
            destination.into_any_element(),
            silence_row.into_any_element(),
            filler_row.into_any_element(),
        ];
        if let Some(language) = self.voice_language_row(window, cx) {
            rows.push(language);
        }
        if let Some(translate) = self.voice_translate_row(window, cx) {
            rows.push(translate);
        }
        if let Some(model) = self.voice_openrouter_row(window, cx) {
            rows.push(model);
        }
        if let Some(models) = self.voice_models_row(window, cx) {
            rows.push(models);
        }
        if let Some(advanced) = self.voice_advanced(window, cx) {
            rows.push(advanced);
        }
        section(tr("Transcription"), group(rows, cx)).into_any_element()
    }

    fn voice_language_row(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let destination = self.grants.destination.as_ref()?;
        let model = self.language_model();
        if model.is_none() {
            if matches!(destination, Destination::Environment { .. })
                && self.voice_catalog.environment.is_some()
            {
                return Some(
                    row(
                        tr("Language"),
                        tr("Checking which languages the model supports…"),
                        None,
                        div().into_any_element(),
                        self.wide,
                        cx,
                    )
                    .into_any_element(),
                );
            }
            return None;
        }
        let detection = model.is_some_and(|(_, detection)| detection);
        let choices = self.language_choices();
        let selected = choices
            .iter()
            .position(|(code, _)| code == &self.voice.language)
            .unwrap_or(0);
        let description = match destination {
            Destination::Device => {
                tr("Automatic uses your Mac’s language. The first use of a language downloads it.")
            }
            Destination::Cloud { .. } => tr("The provider detects your language automatically."),
            Destination::Environment { .. } if detection => {
                tr("The selected model detects the language automatically.")
            }
            Destination::Environment { .. } => tr("This model uses one fixed language."),
        };
        Some(
            row(
                tr("Language"),
                description,
                None,
                self.select(Pick::Language, selected, 192., None, cx),
                self.wide,
                cx,
            )
            .into_any_element(),
        )
    }

    fn voice_translate_row(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !matches!(
            self.grants.destination,
            Some(Destination::Environment { .. })
        ) {
            return None;
        }
        let status = self.voice_catalog.status.as_ref()?;
        if !status.supported || !status.supports_translation {
            return None;
        }
        let view = cx.entity();
        let checked = self.voice.translate_to_english;
        let control = switch(
            "settings-speech-translate",
            checked,
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.update_voice(|voice| voice.translate_to_english = !checked, cx)
                })
            }),
            window,
            cx,
        );
        #[cfg(test)]
        let control = div()
            .w(px(30.))
            .h(px(18.))
            .debug_selector(|| "settings-speech-translate".to_owned())
            .child(control)
            .into_any_element();
        Some(
            row(
                tr("Translate to English"),
                tr("Speak any language and get English text."),
                None,
                control,
                self.wide,
                cx,
            )
            .into_any_element(),
        )
    }

    fn voice_openrouter_row(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(
            destination @ Destination::Cloud {
                provider: CloudSpeechProvider::OpenRouter,
                ..
            },
        ) = &self.grants.destination
        else {
            return None;
        };
        let current = destination
            .model()
            .unwrap_or(voice::DEFAULT_OPENROUTER_MODEL)
            .to_owned();
        let control = if self.voice_cloud_models.is_empty() {
            if self.voice_cloud_error.is_some() {
                let view = cx.entity();
                button(
                    "settings-openrouter-models-retry",
                    Variant::Outline,
                    true,
                    cx,
                )
                .child(tr("Retry loading models"))
                .on_click(move |_, _, cx| view.update(cx, |this, cx| this.load_cloud_voice(cx)))
                .into_any_element()
            } else {
                div()
                    .text_sm()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(tr("Loading transcription models…"))
                    .into_any_element()
            }
        } else {
            let label = self
                .voice_cloud_models
                .iter()
                .find(|model| model.id == current)
                .map(|model| model.name.clone())
                .unwrap_or_else(|| current.clone());
            let choices = self
                .voice_cloud_models
                .iter()
                .map(|model| Choice {
                    value: model.id.clone(),
                    label: model.name.clone(),
                    secondary: String::new(),
                    offline: false,
                    icon: ChoiceIcon::None,
                })
                .collect();
            let search = self.voice_search.clone();
            let query = if self.voice_cloud_model_open {
                search.read(cx).value().to_string()
            } else {
                String::new()
            };
            let view = cx.entity();
            scope_pickers::picker(
                Picker {
                    id: "settings-openrouter-model",
                    label,
                    icon: None,
                    all: None,
                    choices,
                    selected: current,
                    open: self.voice_cloud_model_open,
                    search: search.clone(),
                    query,
                    on_open: {
                        let view = view.clone();
                        Rc::new(move |open, window, cx| {
                            view.update(cx, |this, cx| {
                                this.voice_cloud_model_open = open;
                                if open {
                                    this.voice_search.update(cx, |state, cx| {
                                        state.set_value(String::new(), window, cx)
                                    });
                                }
                                cx.notify();
                            })
                        })
                    },
                    on_pick: Rc::new(move |model, _, cx| {
                        view.update(cx, |this, cx| this.choose_cloud_model(model, cx))
                    }),
                    style: PickerStyle {
                        select_width: Some(256.),
                        always_search: true,
                        ..PickerStyle::default()
                    },
                },
                window,
                cx,
            )
        };
        #[cfg(test)]
        let control = div()
            .debug_selector(|| "settings-openrouter-model".to_owned())
            .child(control)
            .into_any_element();
        Some(
            row(
                tr("Model"),
                tr("The OpenRouter model that transcribes your dictation."),
                None,
                control,
                self.wide,
                cx,
            )
            .into_any_element(),
        )
    }

    fn choose_cloud_model(&mut self, model: String, cx: &mut Context<Self>) {
        if let Some(Destination::Cloud { model: current, .. }) = &mut self.grants.destination {
            *current = Some(model);
            self.grants.save();
        }
        self.voice_cloud_model_open = false;
        cx.notify();
    }

    fn voice_dictionary(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mine = row_with_preview(
            tr("Your dictionary"),
            tr("Names and terms to spell your way, saved on this device."),
            None,
            div().into_any_element(),
            self.dictionary(Dictionary::Mine, ctx, window, cx),
            self.wide,
            cx,
        );
        let (title, description) = if ctx.in_project {
            (
                tr("Project dictionary"),
                format("52ef3fd63ce86c7e", &[("label", &ctx.label)])
                    .unwrap_or_else(|| format!("Used by everyone who dictates in {}.", ctx.label)),
            )
        } else {
            (
                tr("Shared dictionary"),
                tr("Used by everyone who dictates on this environment."),
            )
        };
        let shared_editor = self.dictionary(Dictionary::Shared, ctx, window, cx);
        let shared = self.setting(
            ids!("speech-project-dictionary"),
            title,
            description,
            Field::SpeechWords,
            None,
            div().into_any_element(),
            Some(shared_editor),
            ctx,
            window,
            cx,
        );
        section(
            tr("Dictionary"),
            group(vec![mine.into_any_element(), shared], cx),
        )
        .into_any_element()
    }

    /// `DictionaryEditor`: an add field, then each word as a chip with its aliases.
    fn dictionary(
        &mut self,
        which: Dictionary,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let disabled = self.dictionary_disabled(which, ctx, cx);
        let words = self.words(which, ctx);
        let editor = &self.editors[which.index()];
        let draft = editor.draft.read(cx).value().to_string();
        let can_add = voice::can_add(&voice::parse_terms(&draft, &words), words.len(), disabled);
        let (add_id, alias_id, remove_id, open_id) = match which {
            Dictionary::Mine => (
                "settings-dictionary-add",
                "settings-dictionary-alias",
                "settings-dictionary-remove",
                "settings-dictionary-alias-open",
            ),
            Dictionary::Shared => (
                "settings-shared-dictionary-add",
                "settings-shared-dictionary-alias",
                "settings-shared-dictionary-remove",
                "settings-shared-dictionary-alias-open",
            ),
        };
        let input = sm_field(&editor.draft, false, false, disabled, window, cx);
        let add_view = view.clone();
        let add = button(add_id, Variant::Outline, can_add, cx)
            .h(px(32.))
            .px(px(11.))
            .gap_2()
            .when(can_add, |button| {
                button.on_click(move |_, window, cx| {
                    add_view.update(cx, |this, cx| this.add_words(which, window, cx))
                })
            })
            .child(glyph(Icons::Plus, 16., theme.muted_foreground).mx(px(-2.)))
            .child(tr("Add"));
        let alias_for = editor.alias_for;
        let mut chips = h_flex().flex_wrap().gap_1p5();
        for (index, word) in words.iter().enumerate() {
            let full = word.aliases.len() >= voice::ALIASES_MAX;
            let remove_view = view.clone();
            let open_view = view.clone();
            let mut chip = h_flex()
                .items_center()
                .gap_1()
                .py(px(2.))
                .pl_2()
                .pr(px(2.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme.border.opacity(0.6))
                .bg(theme.muted.opacity(0.3))
                .text_xs()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(word.term.clone()),
                );
            if !word.aliases.is_empty() {
                chip = chip.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("\u{2190} {}", word.aliases.join(", "))),
                );
            }
            chip = if alias_for == Some(index) {
                chip.child(div().w(px(128.)).child(sm_field(
                    &self.editors[which.index()].alias,
                    false,
                    false,
                    false,
                    window,
                    cx,
                )))
            } else {
                chip.child(
                    button(
                        (open_id, index),
                        Variant::GhostMuted,
                        !full && !disabled,
                        cx,
                    )
                    .h(px(24.))
                    .px(px(7.))
                    .gap_1()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .ml_auto()
                    .when(!full && !disabled, |button| {
                        button.on_click(move |_, window, cx| {
                            open_view
                                .update(cx, |this, cx| this.begin_alias(which, index, window, cx))
                        })
                    })
                    .child(tr("Alias")),
                )
            };
            let _ = alias_id;
            chips = chips.child(
                chip.child(
                    icon_button((remove_id, index), Variant::GhostMuted, !disabled, cx)
                        .size(px(24.))
                        .tooltip(tooltip(
                            format("ca2186d929e928bc", &[("name", &word.term)])
                                .unwrap_or_else(|| format!("Remove {}", word.term)),
                        ))
                        .when(!disabled, |button| {
                            button.on_click(move |_, _, cx| {
                                remove_view.update(cx, |this, cx| {
                                    let ctx = this.ctx(cx);
                                    let mut words = this.words(which, &ctx);
                                    if index < words.len() {
                                        words.remove(index);
                                        this.set_words(which, words, cx);
                                    }
                                })
                            })
                        })
                        .child(Icon::new(Icons::X).size(px(14.))),
                ),
            );
        }
        v_flex()
            .mt_3()
            .pb_2()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(input))
                    .child(add),
            )
            .when(!words.is_empty(), |editor| editor.child(chips))
            .into_any_element()
    }

    fn voice_cleanup(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let enabled = self.grants.cleanup;
        let mut rows = vec![
            row(
                tr("Clean up transcripts"),
                tr("Off by default. Sends the transcript and nearby draft text, never audio, to the cleanup model."),
                None,
                switch(
                    "settings-clean-up-transcripts",
                    enabled,
                    Rc::new(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.grants.cleanup = !enabled;
                            this.grants.save();
                            cx.notify();
                        })
                    }),
                    window,
                    cx,
                ),
                self.wide,
                cx,
            )
            .into_any_element(),
        ];
        if enabled {
            let custom = self.voice.custom_prompt;
            let description = if custom {
                tr("Your own instructions for cleanup.")
            } else {
                tr("Fix punctuation, numbers, lists, and spoken corrections.")
            };
            let select = self.select(Pick::Prompt, usize::from(custom), 128., None, cx);
            rows.push(if custom {
                row_with_preview(
                    tr("Instructions"),
                    description,
                    None,
                    select,
                    self.instructions_area(window, cx),
                    self.wide,
                    cx,
                )
                .into_any_element()
            } else {
                row(tr("Instructions"), description, None, select, self.wide, cx).into_any_element()
            });
            rows.push(self.cleanup_model(ctx, window, cx));
            rows.push(
                row(
                    tr("Correction cue"),
                    tr("The phrase you say to fix a mistake, like \u{201c}scratch that\u{201d}."),
                    None,
                    div()
                        .w(px(160.))
                        .child(sm_field(&self.correction, false, false, false, window, cx))
                        .into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        section(tr("Cleanup"), group(rows, cx)).into_any_element()
    }

    fn instructions_area(&self, window: &Window, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let focused = self
            .instructions
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx);
        let background = if theme.dark {
            theme.input.opacity(0.32)
        } else {
            theme.background
        };
        div()
            .mt_3()
            .pb_2()
            .child(
                div()
                    .w_full()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if focused { theme.ring } else { theme.input })
                    .bg(background)
                    .text_size(px(14.))
                    .child(
                        Textarea::new(&self.instructions)
                            .appearance(false)
                            .bordered(false)
                            .aria_label(tr("Custom cleanup instructions")),
                    ),
            )
            .into_any_element()
    }

    /// `CleanupModelRow`: the web's separate-model switch and picker.
    fn cleanup_model(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let field = Field::SpeechCleanupModel;
        const DESCRIPTION: &str = "Model for transcript cleanup, such as a cheaper or faster one. When disabled, use the text generation model configured for this environment.";
        let control = if !ctx.connected {
            Self::label_control(tr("Connect an environment first."), cx)
        } else {
            let selection = self.value(field, ctx);
            let dedicated = !selection.is_null();
            let on = self
                .config
                .text_generation(&ctx.members, ctx.in_project)
                .unwrap_or(Value::Null);
            let switch = self.toggle(
                "settings-use-a-separate-cleanup-model",
                field,
                dedicated,
                on.clone(),
                Value::Null,
                window,
                cx,
            );
            let name = if dedicated {
                sc::model_label(&selection)
            } else if on.is_null() {
                Some(tr("No text generation providers available."))
            } else {
                None
            };
            h_flex()
                .gap_3()
                .items_center()
                .children(
                    (!dedicated)
                        .then(|| name)
                        .flatten()
                        .map(|name| Self::label_control(name, cx)),
                )
                .children(dedicated.then(|| self.model_chips(Slot::Cleanup, cx)))
                .child(switch)
                .into_any_element()
        };
        self.setting(
            ids!("speech-post-processing-model"),
            tr("Cleanup model"),
            tr(DESCRIPTION),
            field,
            None,
            control,
            None,
            ctx,
            window,
            cx,
        )
    }

    fn voice_sender(&self, environment: &str) -> Option<crate::connection::ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn voice_connected(&self, environment: &str, cx: &App) -> bool {
        self.voice_sender(environment).is_some()
            && self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .any(|entry| entry.id == environment && entry.connected)
    }

    fn voice_grants(&self, environment: &str, requirement: ScopeRequirement, cx: &App) -> bool {
        self.scope
            .read(cx)
            .data()
            .environments
            .iter()
            .any(|env| env.id == environment && env.connected && env.permission.grants(requirement))
    }

    fn voice_can_manage(&self, cx: &App) -> bool {
        self.voice_local_environment().is_some_and(|environment| {
            self.voice_grants(&environment, ScopeRequirement::OrchestrationOperate, cx)
                && self.voice_grants(&environment, ScopeRequirement::SettingsWrite, cx)
        })
    }

    fn voice_can_read_files(&self, cx: &App) -> bool {
        self.voice_local_environment().is_some_and(|environment| {
            self.scope.read(cx).data().environments.iter().any(|env| {
                env.id == environment
                    && env.connected
                    && env.permission.grants_named(FILESYSTEM_READ)
            })
        })
    }

    fn voice_linking_supported(&self) -> bool {
        self.voice_catalog
            .status
            .as_ref()
            .is_some_and(|status| status.supports_model_linking)
    }

    fn voice_can_link(&self, cx: &App) -> bool {
        voice::can_link_existing_model(
            self.voice_can_manage(cx),
            self.voice_can_read_files(cx),
            self.voice_linking_supported(),
        )
    }

    fn voice_controls_locked(&self) -> bool {
        self.voice_busy
            || self.voice_download.is_some()
            || self
                .voice_catalog
                .models
                .iter()
                .any(|model| model.state == "downloading" || model.state == "verifying")
    }

    fn ensure_voice_models(&mut self, cx: &App) {
        let Some(environment) = self.voice_local_environment() else {
            return;
        };
        if !self.voice_connected(&environment, cx)
            || !self.voice_grants(&environment, ScopeRequirement::OrchestrationOperate, cx)
        {
            self.reset_voice_models();
            return;
        }
        if self.voice_catalog.environment.as_deref() == Some(environment.as_str())
            || self.voice_loading.as_deref() == Some(environment.as_str())
        {
            return;
        }
        self.reset_voice_models();
        self.voice_loading = Some(environment.clone());
        let status = self.send_voice(&environment, PendingKind::Status, json!({"kind": "status"}));
        let models = self.send_voice(&environment, PendingKind::Models, json!({"kind": "models"}));
        if !status || !models {
            self.voice_loading = None;
            self.voice_catalog.environment = Some(environment);
            self.voice_catalog.error =
                Some("The environment's connection is unavailable.".to_owned());
        }
    }

    pub(super) fn reset_voice_models(&mut self) {
        self.cancel_native_transcription();
        self.voice_catalog = voice::Catalog::default();
        self.voice_languages_initialized = false;
        self.voice_pending.clear();
        self.voice_loading = None;
        self.voice_notice = None;
        self.voice_busy = false;
        self.voice_download = None;
        self.voice_memory_poll = None;
        self.voice_memory_unavailable = false;
        self.stop_model_progress();
    }

    pub(in crate::ui::settings) fn set_voice_active(&mut self, active: bool) {
        self.voice_active = active;
        if !active {
            self.cancel_native_transcription();
            self.voice_device_poll = None;
            self.stop_voice_memory_poll();
            self.stop_model_progress();
            self.voice_capture_pump = None;
            if let Some(mut capture) = self.voice_capture.take() {
                capture.stop();
            }
            self.voice_capture_events = None;
            self.voice_capture_buffer.clear();
            self.voice_mic_timer = None;
            self.voice_playback_pump = None;
            if let Some(mut playback) = self.voice_playback.take() {
                playback.stop();
            }
            self.voice_playback_timer = None;
            self.voice_playback_events = None;
            self.voice_playback_playing = false;
            self.voice_mic_test = MicTest::Idle;
            self.voice_mic_error = None;
            self.voice_mic_level = 0.;
            self.voice_recording = None;
            self.discard_all_openrouter_requests();
            self.voice_key_dialog = None;
            self.stop_voice_preview();
            self.voice_preview_error = None;
            self.voice_synthesis_loading = false;
        }
    }

    /// Starts the native local transcription session a composer will drive. It snapshots
    /// `speechStreaming` and the selected environment, and keeps running until finish, cancel,
    /// or that environment changes.
    #[allow(dead_code)]
    pub(in crate::ui::settings) fn start_native_transcription(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let environment = self
            .voice_local_environment()
            .ok_or_else(|| "Voice transcription is off.".to_owned())?;
        let status = self
            .voice_catalog
            .status
            .clone()
            .ok_or_else(|| "Transcription models are still loading.".to_owned())?;
        if !status.supported {
            return Err(if status.reason.is_empty() {
                "This environment cannot transcribe audio.".to_owned()
            } else {
                status.reason
            });
        }
        let sender = self
            .voice_sender(&environment)
            .ok_or_else(|| tr("The environment is not connected."))?;
        self.cancel_native_transcription();
        let token = self.next_token;
        self.next_token += 1;
        let transport =
            crate::voice_input::EnvironmentTransport::new(sender, token, (&status).into());
        let mut session =
            crate::voice_input::TranscriptionSession::new(Box::new(transport.clone()));
        let (events, receiver) = async_channel::unbounded();
        session.start(&self.voice, events.clone())?;
        self.voice_session = Some(session);
        self.voice_session_transport = Some(transport);
        self.voice_session_events = Some(events);
        self.voice_session_token = Some(token);
        self.voice_session_pump = Some(cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                let done = this
                    .update(cx, |this, _| {
                        let Some(session) = this.voice_session.as_mut() else {
                            return true;
                        };
                        matches!(
                            session.on_transport_event(event),
                            crate::voice_input::SessionEvent::Done(_)
                                | crate::voice_input::SessionEvent::Error(_)
                        )
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
        Ok(())
    }

    #[allow(dead_code)]
    pub(in crate::ui::settings) fn push_native_transcription_audio(
        &mut self,
        pcm: &[f32],
    ) -> Result<(), String> {
        self.voice_session
            .as_mut()
            .ok_or_else(|| "Transcription has not started.".to_owned())?
            .push(pcm)
    }

    #[allow(dead_code)]
    pub(in crate::ui::settings) fn finish_native_transcription(&mut self) -> Result<(), String> {
        let events = self
            .voice_session_events
            .clone()
            .ok_or_else(|| "Transcription has not started.".to_owned())?;
        self.voice_session
            .as_mut()
            .ok_or_else(|| "Transcription has not started.".to_owned())?
            .finish(events)
    }

    pub(super) fn cancel_native_transcription(&mut self) {
        self.voice_session_pump = None;
        self.voice_session_token = None;
        self.voice_session_transport = None;
        self.voice_session_events = None;
        if let Some(mut session) = self.voice_session.take() {
            session.cancel();
        }
    }

    fn stop_voice_memory_poll(&mut self) {
        self.voice_memory_poll = None;
        self.voice_pending
            .retain(|_, pending| pending.kind != PendingKind::MemoryStatus);
    }

    fn sync_voice_memory_poll(&mut self, cx: &mut Context<Self>) {
        let has_memory_status = self
            .voice_catalog
            .status
            .as_ref()
            .is_some_and(|status| status.supported && status.load_state.is_some());
        if !self.voice_active || !self.advanced_open || !has_memory_status {
            self.stop_voice_memory_poll();
        } else if self.voice_memory_poll.is_none() {
            self.voice_memory_poll = Some(cx.spawn(async move |panel, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if panel
                        .update(cx, |this, cx| this.poll_voice_memory(cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
    }

    fn poll_voice_memory(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.voice_local_environment() else {
            return;
        };
        if !self.voice_active
            || !self.advanced_open
            || !self.voice_connected(&environment, cx)
            || !self.voice_grants(&environment, ScopeRequirement::OrchestrationOperate, cx)
            || self.voice_controls_locked()
            || self.voice_pending.values().any(|pending| {
                matches!(
                    pending.kind,
                    PendingKind::Status | PendingKind::MemoryStatus
                )
            })
        {
            return;
        }
        if !self.send_voice(
            &environment,
            PendingKind::MemoryStatus,
            json!({"kind": "status"}),
        ) {
            self.voice_memory_unavailable = true;
            cx.notify();
        }
    }

    fn prepare_voice_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.voice_search_clear {
            self.voice_search_clear = false;
            self.voice_search
                .update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        if self.voice_link_clear {
            self.voice_link_clear = false;
            self.voice_link_path
                .update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
    }

    pub(super) fn submit_voice_link(&mut self, cx: &mut Context<Self>) {
        if !self.voice_can_link(cx) || self.voice_controls_locked() {
            return;
        }
        let raw = self.voice_link_path.read(cx).value().to_string();
        let Ok(path) = voice::environment_link_path(&raw) else {
            return;
        };
        self.voice_effect(PendingKind::Link, json!({"kind": "link", "path": path}), cx);
    }

    fn send_voice(&mut self, environment: &str, kind: PendingKind, payload: Value) -> bool {
        let Some(sender) = self.voice_sender(environment) else {
            return false;
        };
        let token = self.next_token;
        self.next_token += 1;
        if sender
            .try_send(Action::Call {
                token,
                call: Call::VoiceEffect,
                payload,
            })
            .is_err()
        {
            return false;
        }
        self.voice_pending.insert(
            token,
            voice::Pending {
                environment: environment.to_owned(),
                kind,
                sender: sender.clone(),
            },
        );
        true
    }

    fn send_openrouter(
        &mut self,
        environment: &str,
        kind: PendingKind,
        request: OpenRouterSignInRequest,
    ) -> bool {
        let Some(sender) = self.voice_sender(environment) else {
            return false;
        };
        let token = self.next_token;
        self.next_token += 1;
        if sender
            .try_send(Action::OpenRouterSignIn { token, request })
            .is_err()
        {
            return false;
        }
        self.voice_pending.insert(
            token,
            voice::Pending {
                environment: environment.to_owned(),
                kind,
                sender: sender.clone(),
            },
        );
        true
    }

    fn voice_effect(&mut self, kind: PendingKind, payload: Value, cx: &mut Context<Self>) {
        if kind == PendingKind::Link {
            if !self.voice_can_link(cx) {
                return;
            }
        } else if !self.voice_can_manage(cx) {
            return;
        }
        // Cancel stays available while a download is reported; every other effect waits.
        if kind == PendingKind::Cancel {
            if self.voice_busy {
                return;
            }
        } else if self.voice_controls_locked() {
            return;
        }
        let Some(environment) = self.voice_local_environment() else {
            return;
        };
        self.voice_pending
            .retain(|_, pending| pending.kind != PendingKind::MemoryStatus);
        if kind == PendingKind::Download {
            self.voice_download = payload
                .get("modelId")
                .and_then(Value::as_str)
                .map(str::to_owned);
        } else if !matches!(kind, PendingKind::Cancel) {
            self.voice_busy = true;
        }
        if !self.send_voice(&environment, kind, payload) {
            self.voice_busy = false;
            self.voice_download = None;
            self.voice_notice = Some("The environment's connection is unavailable.".to_owned());
        } else if kind == PendingKind::Download {
            self.kick_model_progress(cx);
        }
        cx.notify();
    }

    fn voice_download_active(&self) -> bool {
        self.voice_download.is_some()
            || self
                .voice_catalog
                .models
                .iter()
                .any(|model| model.state == "downloading" || model.state == "verifying")
    }

    fn stop_model_progress(&mut self) {
        self.voice_progress_generation = self.voice_progress_generation.wrapping_add(1);
        self.voice_progress_wait = false;
        self.voice_pending
            .retain(|_, pending| pending.kind != PendingKind::ModelsProgress);
    }

    fn request_model_progress(&mut self, cx: &App) -> bool {
        if !self.voice_active
            || self
                .voice_pending
                .values()
                .any(|pending| pending.kind == PendingKind::ModelsProgress)
        {
            return false;
        }
        let Some(environment) = self.voice_local_environment() else {
            return false;
        };
        if !self.voice_connected(&environment, cx)
            || !self.voice_grants(&environment, ScopeRequirement::OrchestrationOperate, cx)
        {
            return false;
        }
        self.send_voice(
            &environment,
            PendingKind::ModelsProgress,
            json!({"kind": "models-progress"}),
        )
    }

    /// Asks for byte counts immediately. Later refreshes wait, so an open download does not spin.
    fn kick_model_progress(&mut self, cx: &mut Context<Self>) {
        if self.voice_download_active() {
            let _ = self.request_model_progress(cx);
        }
    }

    fn schedule_model_progress(&mut self, cx: &mut Context<Self>) {
        if !self.voice_active || !self.voice_download_active() || self.voice_progress_wait {
            return;
        }
        if self
            .voice_pending
            .values()
            .any(|pending| pending.kind == PendingKind::ModelsProgress)
        {
            return;
        }
        self.voice_progress_wait = true;
        self.voice_progress_generation = self.voice_progress_generation.wrapping_add(1);
        let generation = self.voice_progress_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MODEL_PROGRESS_POLL).await;
            let _ = this.update(cx, |this, cx| {
                if this.voice_progress_generation != generation {
                    return;
                }
                this.voice_progress_wait = false;
                if !this.voice_download_active() {
                    return;
                }
                let _ = this.request_model_progress(cx);
            });
        })
        .detach();
    }

    pub(super) fn settle_voice(
        &mut self,
        token: u64,
        event: &crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pending) = self.voice_pending.remove(&token) else {
            return false;
        };
        if pending.kind.is_openrouter() {
            self.settle_openrouter(pending, event, cx);
            cx.notify();
            return true;
        }
        let model_kind = matches!(
            pending.kind,
            PendingKind::Status
                | PendingKind::MemoryStatus
                | PendingKind::Models
                | PendingKind::ModelsProgress
                | PendingKind::Download
                | PendingKind::Remove
                | PendingKind::Select
                | PendingKind::Cancel
                | PendingKind::Link
                | PendingKind::Acceleration
                | PendingKind::Unload
                | PendingKind::UnloadTimeout
        );
        let relevant = self.voice_destination_environment().as_deref()
            == Some(pending.environment.as_str())
            || (!model_kind
                && (self
                    .voice_key_dialog
                    .as_ref()
                    .is_some_and(|dialog| dialog.environment == pending.environment)
                    || self.voice.read_aloud.environment.as_deref()
                        == Some(pending.environment.as_str())));
        if !relevant {
            cx.notify();
            return true;
        }
        if !self.voice_grants(
            &pending.environment,
            ScopeRequirement::OrchestrationOperate,
            cx,
        ) {
            self.reset_voice_models();
            cx.notify();
            return true;
        }
        match event {
            crate::status::CallEvent::Failed(message) => self.voice_failed(&pending, message, cx),
            crate::status::CallEvent::Done(value) => self.voice_done(&pending, value, cx),
            crate::status::CallEvent::Progress(_) => {}
        }
        cx.notify();
        true
    }

    fn settle_openrouter(
        &mut self,
        pending: voice::Pending,
        event: &crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.voice_key_dialog.as_ref() else {
            return;
        };
        if dialog.environment != pending.environment
            || dialog.provider != CloudSpeechProvider::OpenRouter
        {
            return;
        }
        let environment = pending.environment.clone();
        if !self
            .voice_sender(&environment)
            .is_some_and(|sender| sender.same_channel(&pending.sender))
        {
            if let Some(dialog) = self.voice_key_dialog.as_mut() {
                dialog
                    .oauth
                    .failed("The environment's connection changed. Sign in again.");
            }
            return;
        }
        if !self.openrouter_can_write(&environment, cx) {
            self.discard_openrouter_requests(&environment);
            if let Some(dialog) = self.voice_key_dialog.as_mut() {
                dialog
                    .oauth
                    .failed("OpenRouter sign-in is no longer authorized on this environment.");
            }
            return;
        }
        match pending.kind {
            PendingKind::OpenRouterStart => match event {
                crate::status::CallEvent::Done(value) => {
                    match voice::decode_openrouter_start(value) {
                        Some(start) => {
                            let url = start.authorization_url.clone();
                            if let Some(dialog) = self.voice_key_dialog.as_mut() {
                                dialog.oauth.started(start);
                            }
                            self.voice_oauth_effects.open(&url, cx);
                        }
                        None => {
                            if let Some(dialog) = self.voice_key_dialog.as_mut() {
                                dialog.oauth.failed(
                                    "The environment returned an invalid sign-in response.",
                                );
                            }
                        }
                    }
                }
                crate::status::CallEvent::Failed(message) => {
                    if let Some(dialog) = self.voice_key_dialog.as_mut() {
                        dialog.oauth.failed(message.clone());
                    }
                }
                crate::status::CallEvent::Progress(_) => {}
            },
            PendingKind::OpenRouterStatus => match event {
                crate::status::CallEvent::Done(value) => {
                    let Some(status) = voice::decode_openrouter_status(value) else {
                        if let Some(dialog) = self.voice_key_dialog.as_mut() {
                            dialog
                                .oauth
                                .status_failed("The environment's answer could not be read.");
                        }
                        return;
                    };
                    let signed_in = self
                        .voice_key_dialog
                        .as_mut()
                        .is_some_and(|dialog| dialog.oauth.checked(status));
                    if signed_in {
                        self.complete_openrouter_sign_in(cx);
                    }
                }
                crate::status::CallEvent::Failed(message) => {
                    if let Some(dialog) = self.voice_key_dialog.as_mut() {
                        dialog.oauth.status_failed(message.clone());
                    }
                }
                crate::status::CallEvent::Progress(_) => {}
            },
            PendingKind::OpenRouterFinish => match event {
                crate::status::CallEvent::Done(_) => {
                    if let Some(dialog) = self.voice_key_dialog.as_mut() {
                        dialog.oauth.finish_succeeded();
                    }
                    self.complete_openrouter_sign_in(cx);
                }
                crate::status::CallEvent::Failed(message) => {
                    if let Some(dialog) = self.voice_key_dialog.as_mut() {
                        dialog.oauth.finish_failed(message.clone());
                    }
                }
                crate::status::CallEvent::Progress(_) => {}
            },
            _ => {}
        }
    }

    fn complete_openrouter_sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.voice_key_dialog.as_ref() else {
            return;
        };
        if dialog.provider != CloudSpeechProvider::OpenRouter {
            return;
        }
        let environment = dialog.environment.clone();
        let read_aloud = matches!(dialog.purpose, KeyPurpose::ReadAloud { .. });
        self.discard_openrouter_requests(&environment);
        let mut keys = self
            .voice_cloud_keys
            .take()
            .filter(|(keys_environment, _)| *keys_environment == environment)
            .map(|(_, keys)| keys)
            .unwrap_or_default();
        keys.openrouter = true;
        self.voice_cloud_keys = Some((environment.clone(), keys));
        if read_aloud {
            let _ = self.send_voice(
                &environment,
                PendingKind::CloudKeys,
                json!({"kind": "cloud-keys"}),
            );
        }
        self.activate_voice_key_choice(cx);
    }

    fn voice_failed(&mut self, pending: &voice::Pending, message: &str, cx: &mut Context<Self>) {
        match pending.kind {
            PendingKind::MemoryStatus => {
                self.voice_memory_unavailable = true;
            }
            PendingKind::Status | PendingKind::Models
                if self.voice_catalog.environment.is_none() =>
            {
                self.voice_catalog.error = Some(message.to_owned());
                self.voice_catalog.models.clear();
                self.voice_catalog.status = None;
                self.finish_voice_load(&pending.environment);
            }
            PendingKind::Status | PendingKind::Models => {
                self.voice_notice = Some(message.to_owned());
            }
            PendingKind::ModelsProgress => self.schedule_model_progress(cx),
            PendingKind::CloudKeys | PendingKind::CloudModels => {
                self.voice_cloud_error = Some(message.to_owned());
            }
            PendingKind::SetCloudKey => {
                if let Some(dialog) = self.voice_key_dialog.as_mut() {
                    dialog.busy = false;
                    dialog.error = Some(message.to_owned());
                }
            }
            PendingKind::SynthesisCatalog => {
                self.voice_synthesis_loading = false;
                self.voice_synthesis_catalog.error = Some(message.to_owned());
            }
            PendingKind::SynthesisStart => {
                self.voice_synthesis_loading = false;
                self.voice_preview_error = Some(message.to_owned());
            }
            _ => {
                self.voice_busy = false;
                self.voice_download = None;
                self.voice_notice = Some(message.to_owned());
            }
        }
    }

    fn voice_done(&mut self, pending: &voice::Pending, value: &Value, cx: &mut Context<Self>) {
        let environment = pending.environment.as_str();
        match pending.kind {
            PendingKind::Status => match voice::decode_status(value) {
                Some(status) => {
                    self.voice_catalog.status = Some(status);
                    self.voice_memory_unavailable = false;
                    self.finish_voice_load(environment);
                }
                None => {
                    self.voice_failed(pending, "The environment's answer could not be read.", cx)
                }
            },
            PendingKind::MemoryStatus => {
                let memory = voice::decode_status(value)
                    .filter(|status| status.supported)
                    .and_then(|status| status.load_state);
                self.voice_memory_unavailable = memory.is_none();
                if let Some(load_state) = memory
                    && let Some(status) = self.voice_catalog.status.as_mut()
                {
                    status.load_state = Some(load_state);
                }
            }
            PendingKind::Models => match voice::decode_models(value) {
                Some(models) => {
                    self.voice_catalog.models = models;
                    self.maybe_default_voice_language();
                    self.finish_voice_load(environment);
                    self.kick_model_progress(cx);
                }
                None => {
                    self.voice_failed(pending, "The environment's answer could not be read.", cx)
                }
            },
            PendingKind::ModelsProgress => match voice::decode_models(value) {
                Some(models) => {
                    self.voice_catalog.models =
                        voice::merge_catalog_benchmarks(&self.voice_catalog.models, models);
                    self.schedule_model_progress(cx);
                }
                None => self.schedule_model_progress(cx),
            },
            PendingKind::Download
            | PendingKind::Remove
            | PendingKind::Select
            | PendingKind::Cancel
            | PendingKind::Link => {
                self.stop_model_progress();
                if pending.kind == PendingKind::Cancel {
                    self.voice_pending
                        .retain(|_, pending| pending.kind != PendingKind::Download);
                }
                self.voice_busy = false;
                self.voice_download = None;
                if pending.kind == PendingKind::Link {
                    self.voice_link_clear = true;
                }
                match voice::decode_models(value) {
                    Some(models) => {
                        self.voice_catalog.models =
                            voice::merge_catalog_benchmarks(&self.voice_catalog.models, models);
                        self.voice_notice = None;
                        let _ = self.send_voice(
                            environment,
                            PendingKind::Status,
                            json!({"kind": "status"}),
                        );
                        self.kick_model_progress(cx);
                    }
                    None => {
                        self.voice_notice =
                            Some("The environment's answer could not be read.".to_owned());
                    }
                }
            }
            PendingKind::Acceleration | PendingKind::UnloadTimeout => {
                self.voice_busy = false;
                match voice::decode_status(value) {
                    Some(status) => {
                        self.voice_catalog.status = Some(status);
                        self.voice_memory_unavailable = false;
                        self.voice_notice = None;
                    }
                    None => {
                        self.voice_notice =
                            Some("The environment's answer could not be read.".to_owned());
                    }
                }
            }
            PendingKind::Unload => {
                self.voice_busy = false;
                self.voice_notice = None;
                let _ =
                    self.send_voice(environment, PendingKind::Status, json!({"kind": "status"}));
            }
            PendingKind::CloudKeys => match voice::CloudKeys::decode(value) {
                Some(keys) => {
                    self.voice_cloud_error = None;
                    if let Some(dialog) = self.voice_key_dialog.as_mut()
                        && dialog.environment == environment
                    {
                        dialog.saved = Some(keys.get(dialog.provider));
                        dialog.error = None;
                    }
                    self.voice_cloud_keys = Some((environment.to_owned(), keys));
                }
                None => {
                    self.voice_cloud_error =
                        Some("The environment's answer could not be read.".to_owned());
                }
            },
            PendingKind::CloudModels => match voice::decode_cloud_models(value) {
                Some(models) => {
                    self.voice_cloud_error = None;
                    self.voice_cloud_models = models;
                }
                None => {
                    self.voice_cloud_error =
                        Some("The environment's answer could not be read.".to_owned());
                }
            },
            PendingKind::SetCloudKey => {
                let remove = self
                    .voice_key_dialog
                    .as_ref()
                    .is_some_and(|dialog| dialog.remove);
                if remove {
                    self.close_voice_key_dialog(cx);
                } else {
                    self.activate_voice_key_choice(cx);
                }
                self.send_voice(
                    environment,
                    PendingKind::CloudKeys,
                    json!({"kind": "cloud-keys"}),
                );
            }
            PendingKind::SynthesisCatalog => {
                self.voice_synthesis_loading = false;
                match voice::SynthesisCatalog::decode(value) {
                    Some(mut catalog) => {
                        catalog.environment = Some(environment.to_owned());
                        catalog.provider =
                            SpeechSynthesisProvider::from_wire(&self.voice.read_aloud.provider);
                        self.voice_synthesis_catalog = catalog;
                    }
                    None => {
                        self.voice_synthesis_catalog.error =
                            Some("The environment's answer could not be read.".to_owned());
                    }
                }
            }
            PendingKind::SynthesisStart => {
                self.voice_synthesis_loading = false;
                match value.get("path").and_then(Value::as_str) {
                    Some(path) => self.play_preview_file(path.to_owned(), cx),
                    None => {
                        self.voice_preview_error =
                            Some("The environment's answer could not be read.".to_owned());
                    }
                }
            }
            PendingKind::OpenRouterStart
            | PendingKind::OpenRouterStatus
            | PendingKind::OpenRouterFinish => {}
        }
    }

    fn finish_voice_load(&mut self, environment: &str) {
        let waiting = self.voice_pending.values().any(|pending| {
            pending.environment == environment
                && matches!(pending.kind, PendingKind::Status | PendingKind::Models)
        });
        if waiting {
            return;
        }
        self.voice_catalog.environment = Some(environment.to_owned());
        if self.voice_loading.as_deref() == Some(environment) {
            self.voice_loading = None;
        }
    }

    fn acceleration_options(&self) -> Vec<(String, String)> {
        self.voice_catalog
            .status
            .as_ref()
            .filter(|status| status.supported)
            .map(voice::acceleration_options)
            .unwrap_or_default()
    }

    fn acceleration_index(&self) -> usize {
        let Some(status) = self.voice_catalog.status.as_ref() else {
            return 0;
        };
        self.acceleration_options()
            .iter()
            .position(|(value, _)| value == &status.acceleration)
            .unwrap_or(Pick::UNSET)
    }

    fn unload_index(&self) -> usize {
        let current = self
            .voice_catalog
            .status
            .as_ref()
            .map(|status| status.unload_timeout.as_str())
            .unwrap_or("min_5");
        voice::UNLOAD_TIMEOUTS
            .iter()
            .position(|(wire, _)| *wire == current)
            .unwrap_or(0)
    }

    fn voice_models_row(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(environment) = self.voice_local_environment() else {
            return None;
        };
        let row = if !self.voice_connected(&environment, cx) {
            row(
                tr("Models"),
                tr("Connect an environment first."),
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
        } else if !self.voice_grants(&environment, ScopeRequirement::OrchestrationOperate, cx) {
            row(
                tr("Models"),
                tr("This connection cannot read transcription models."),
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
        } else if let Some(error) = self.voice_catalog.error.clone() {
            row(
                tr("Models"),
                error,
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
        } else if self.voice_catalog.environment.is_none() {
            row(
                tr("Models"),
                tr("Loading transcription models…"),
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
        } else if let Some(status) = self.voice_catalog.status.clone() {
            if !status.supported {
                row(
                    tr("Models"),
                    format("49948e775d2c43a0", &[("reason", &status.reason)]).unwrap_or_else(
                        || {
                            format!(
                                "This environment can’t transcribe audio: {}.",
                                status.reason
                            )
                        },
                    ),
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                )
            } else {
                return Some(self.voice_model_browser(window, cx));
            }
        } else {
            row(
                tr("Models"),
                tr("Loading transcription models…"),
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
        };
        Some(row.into_any_element())
    }

    fn visible_voice_models(&self, cx: &App) -> Vec<voice::Model> {
        let search = self.voice_search.read(cx).value().to_string();
        let tier = self
            .voice_catalog
            .status
            .as_ref()
            .map(|status| status.benchmark_tier.as_str())
            .filter(|tier| !tier.is_empty());
        let accuracy = self
            .voice_languages
            .first()
            .map(String::as_str)
            .unwrap_or("en");
        voice::filter_models(
            &self.voice_catalog.models,
            &voice::ModelFilter {
                search: &search,
                languages: &self.voice_languages,
                downloaded_only: self.voice_downloaded_only,
                sort: self.voice_sort,
                accuracy_language: accuracy,
                benchmark_tier: tier,
            },
        )
    }

    fn voice_language_codes(&self) -> Vec<String> {
        let mut languages = Vec::new();
        for model in &self.voice_catalog.models {
            for language in &model.languages {
                if !languages.contains(language) {
                    languages.push(language.clone());
                }
            }
        }
        let preferred = self
            .voice_audio
            .preferred_languages()
            .iter()
            .filter_map(|tag| voice::primary_language(tag))
            .collect::<Vec<_>>();
        voice::order_languages(&languages, &preferred)
    }

    /// The web model browser opens on the first system-preferred language the catalog supports.
    /// A user's explicit choice (including All languages) wins for the rest of this catalog.
    fn maybe_default_voice_language(&mut self) {
        if self.voice_languages_initialized {
            return;
        }
        self.voice_languages_initialized = true;
        let mut supported = Vec::new();
        for model in &self.voice_catalog.models {
            for language in &model.languages {
                if !supported.contains(language) {
                    supported.push(language.clone());
                }
            }
        }
        let preferred = self.voice_audio.preferred_languages();
        if let Some(language) = voice::first_preferred_language(&supported, &preferred) {
            self.voice_languages = vec![language];
        }
    }

    fn voice_model_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let manage = self.voice_can_manage(cx);
        let locked = self.voice_controls_locked();
        let models = self.visible_voice_models(cx);
        let catalog_empty = self.voice_catalog.models.is_empty();
        let mut list = v_flex()
            .id("speech-models")
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border.opacity(0.6));
        if models.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_3()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(if catalog_empty {
                        tr("No transcription models.")
                    } else {
                        tr("No models match.")
                    }),
            );
        }
        for (index, model) in models.iter().enumerate() {
            let mut shown = model.clone();
            if self.voice_download.as_deref() == Some(shown.id.as_str())
                && shown.state == "downloadable"
            {
                shown.state = "downloading".to_owned();
            }
            let progress = voice::progress_label(&shown.state, shown.downloaded, shown.size);
            let detail = match &progress {
                Some(progress) => format!("{progress} · {}", voice::format_size(shown.size)),
                None => voice::format_size(shown.size),
            };
            let actions = self.voice_model_actions(index, &shown, manage, locked, &view, cx);
            let mut detail_row = div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(detail);
            if progress.is_some() {
                detail_row = detail_row
                    .debug_selector(move || format!("settings-speech-model-progress-{index}"));
            }
            let mut body = div().flex_1().min_w_0().child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(shown.name.clone()),
            );
            if !shown.description.is_empty() {
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(shown.description.clone()),
                );
            }
            if let Some(path) = shown.linked_from.clone() {
                body = body.child(
                    div().text_xs().text_color(theme.muted_foreground).child(
                        format_slots("41713934f94f2521", &[&path])
                            .unwrap_or_else(|| format!("Using your file at {path}")),
                    ),
                );
            }
            body = body.child(detail_row);
            list = list.child(
                h_flex()
                    .id(("settings-speech-model", index))
                    .items_center()
                    .gap_2()
                    .py(px(8.))
                    .px_3()
                    .when(index > 0, |item| {
                        item.border_t_1().border_color(theme.border.opacity(0.6))
                    })
                    .child(body)
                    .child(actions),
            );
        }
        let notice = self.voice_notice.clone().map(SharedString::from);
        let toolbar = self.voice_model_toolbar(window, cx);
        let link = self.voice_link_form(manage, locked, window, cx);
        row_with_status_preview(
            tr("Models"),
            "Download a model onto the environment, or use a model file already on that machine. Transcription uses the selected model.",
            notice,
            div().into_any_element(),
            div()
                .mt_3()
                .pb_2()
                .child(toolbar)
                .child(list)
                .child(link)
                .into_any_element(),
            self.wide,
            cx,
        )
        .into_any_element()
    }

    fn voice_model_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let languages_open = self.voice_languages_open;
        let selected = self.voice_languages.clone();
        let label = if selected.is_empty() {
            tr("All languages")
        } else {
            selected
                .iter()
                .map(|code| voice::language_label(code))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let languages = button(
            "settings-speech-model-languages",
            Variant::Outline,
            true,
            cx,
        )
        .debug_selector(|| "settings-speech-model-languages".to_owned())
        .on_click({
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.voice_languages_open = !this.voice_languages_open;
                    cx.notify();
                })
            }
        })
        .child(label);
        let downloaded = self.voice_downloaded_only;
        let downloaded_only = button(
            "settings-speech-model-downloaded",
            if downloaded {
                Variant::Primary
            } else {
                Variant::Outline
            },
            true,
            cx,
        )
        .debug_selector(|| "settings-speech-model-downloaded".to_owned())
        .on_click({
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.voice_downloaded_only = !this.voice_downloaded_only;
                    cx.notify();
                })
            }
        })
        .child(tr("Downloaded only"));
        let mut bar = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .debug_selector(|| "settings-speech-model-search".to_owned())
                    .child(sm_field(
                        &self.voice_search,
                        false,
                        false,
                        false,
                        window,
                        cx,
                    )),
            )
            .child(languages)
            .child(self.select(Pick::SpeechSort, self.voice_sort.index(), 168., None, cx))
            .child(downloaded_only);
        if languages_open {
            let codes = self.voice_language_codes();
            let mut menu = v_flex()
                .id("settings-speech-model-language-list")
                .mt_2()
                .max_h(px(220.))
                .overflow_y_scroll()
                .gap(px(4.));
            let all_view = view.clone();
            menu = menu.child(
                button(
                    "settings-speech-model-language-all",
                    if selected.is_empty() {
                        Variant::Primary
                    } else {
                        Variant::Outline
                    },
                    true,
                    cx,
                )
                .debug_selector(|| "settings-speech-model-language-all".to_owned())
                .on_click(move |_, _, cx| {
                    all_view.update(cx, |this, cx| {
                        this.voice_languages.clear();
                        this.voice_languages_initialized = true;
                        cx.notify();
                    })
                })
                .child(tr("All languages")),
            );
            for code in codes {
                let on = selected.iter().any(|language| language == &code);
                let picked = code.clone();
                let view = view.clone();
                menu = menu.child(
                    button(
                        SharedString::from(format!("settings-speech-model-language-{code}")),
                        if on {
                            Variant::Primary
                        } else {
                            Variant::Outline
                        },
                        true,
                        cx,
                    )
                    .debug_selector({
                        let code = code.clone();
                        move || format!("settings-speech-model-language-{code}")
                    })
                    .on_click(move |_, _, cx| {
                        let picked = picked.clone();
                        view.update(cx, |this, cx| {
                            this.voice_languages_initialized = true;
                            if let Some(index) = this
                                .voice_languages
                                .iter()
                                .position(|language| language == &picked)
                            {
                                this.voice_languages.remove(index);
                            } else {
                                this.voice_languages.push(picked);
                            }
                            cx.notify();
                        })
                    })
                    .child(voice::language_label(&code)),
                );
            }
            bar = v_flex().gap_2().child(bar).child(menu);
        }
        bar.into_any_element()
    }

    fn voice_link_form(
        &mut self,
        manage: bool,
        locked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !voice::show_link_field(
            self.voice_can_read_files(cx),
            self.voice_linking_supported(),
        ) {
            return div().into_any_element();
        }
        let raw = self.voice_link_path.read(cx).value().to_string();
        let enabled = manage
            && !locked
            && self.voice_can_link(cx)
            && voice::environment_link_path(&raw).is_ok();
        let view = cx.entity();
        let mut submit = button("settings-speech-model-link", Variant::Outline, enabled, cx)
            .debug_selector(|| "settings-speech-model-link".to_owned());
        if enabled {
            submit = submit
                .on_click(move |_, _, cx| view.update(cx, |this, cx| this.submit_voice_link(cx)));
        }
        h_flex()
            .mt_2()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .debug_selector(|| "settings-speech-model-link-path".to_owned())
                    .child(sm_field(
                        &self.voice_link_path,
                        true,
                        false,
                        false,
                        window,
                        cx,
                    )),
            )
            .child(submit.child(tr("Use existing")))
            .into_any_element()
    }

    fn voice_model_actions(
        &self,
        index: usize,
        model: &voice::Model,
        manage: bool,
        locked: bool,
        view: &Entity<Self>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let downloading = model.state == "downloading" || model.state == "verifying";
        let mut actions = h_flex().gap(px(6.)).items_center();
        if downloading {
            let enabled = manage && !self.voice_busy;
            let id = model.id.clone();
            let view = view.clone();
            let mut cancel = button(
                ("settings-speech-model-cancel", index),
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(move || format!("settings-speech-model-cancel-{index}"));
            if enabled {
                cancel = cancel.on_click(move |_, _, cx| {
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        this.voice_effect(
                            PendingKind::Cancel,
                            json!({"kind": "cancel", "modelId": id}),
                            cx,
                        )
                    })
                });
            }
            actions = actions.child(cancel.child(key_or_text("c4a614427d045f96", "Cancel")));
        } else if model.state == "downloadable" {
            let enabled = manage && !locked;
            let id = model.id.clone();
            let view = view.clone();
            let mut download = button(
                ("settings-speech-model-download", index),
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(move || format!("settings-speech-model-download-{index}"));
            if enabled {
                download = download.on_click(move |_, _, cx| {
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        this.voice_effect(
                            PendingKind::Download,
                            json!({"kind": "download", "modelId": id}),
                            cx,
                        )
                    })
                });
            }
            actions = actions.child(download.child(tr("Download")));
        } else if model.active {
            actions = actions.child(
                button(
                    ("settings-speech-model-selected", index),
                    Variant::Outline,
                    false,
                    cx,
                )
                .debug_selector(move || format!("settings-speech-model-selected-{index}"))
                .child(tr("Selected")),
            );
        } else if model.state == "installed" {
            let enabled = manage && !locked;
            let id = model.id.clone();
            let view = view.clone();
            let mut use_model = button(
                ("settings-speech-model-use", index),
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(move || format!("settings-speech-model-use-{index}"));
            if enabled {
                use_model = use_model.on_click(move |_, _, cx| {
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        this.voice_effect(
                            PendingKind::Select,
                            json!({"kind": "select", "modelId": id}),
                            cx,
                        )
                    })
                });
            }
            actions = actions.child(use_model.child(tr("Use model")));
        }
        if model.state == "installed" {
            let enabled = manage && !locked;
            let id = model.id.clone();
            let view = view.clone();
            let mut remove = button(
                ("settings-speech-model-remove", index),
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(move || format!("settings-speech-model-remove-{index}"));
            if enabled {
                remove = remove.on_click(move |_, _, cx| {
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        this.voice_effect(
                            PendingKind::Remove,
                            json!({"kind": "remove", "modelId": id}),
                            cx,
                        )
                    })
                });
            }
            actions = actions.child(remove.child(tr("Remove")));
        }
        actions.into_any_element()
    }

    fn voice_read_aloud(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.reap_voice_preview();
        let theme = Tokens::of(cx);
        let settings = self.voice.read_aloud.clone();
        let current = self.current_read_aloud_choice();
        let choices = self.read_aloud_choices(cx);
        let selected = choices
            .iter()
            .position(|(choice, _)| *choice == current)
            .unwrap_or(0);
        let select = self.select(Pick::ReadAloudProvider, selected, 224., None, cx);
        let provider_control = match &current {
            ReadAloudChoice::Cloud {
                environment,
                provider,
            } => {
                let view = cx.entity();
                let environment = environment.clone();
                let provider = *provider;
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(select)
                    .child(
                        icon_button("settings-read-aloud-key", Variant::Ghost, true, cx)
                            .debug_selector(|| "settings-read-aloud-key".to_owned())
                            .tooltip(tooltip(tr("Manage key")))
                            .on_click(move |_, window, cx| {
                                let environment = environment.clone();
                                view.update(cx, |this, cx| {
                                    this.open_voice_key_dialog(
                                        KeyPurpose::ReadAloud {
                                            environment,
                                            provider,
                                        },
                                        window,
                                        cx,
                                    )
                                })
                            })
                            .child(Icon::new(Icons::KeyRound).size(px(14.))),
                    )
                    .into_any_element()
            }
            _ => select,
        };
        let synthesis_provider = SpeechSynthesisProvider::from_wire(&settings.provider);
        let cloud_provider = synthesis_provider.and_then(SpeechSynthesisProvider::cloud);
        let key_missing = cloud_provider.is_some_and(|provider| {
            self.voice_cloud_keys
                .as_ref()
                .filter(|(environment, _)| Some(environment) == settings.environment.as_ref())
                .is_some_and(|(_, keys)| !keys.get(provider))
        });
        let description = if key_missing {
            let company = cloud_provider
                .map(CloudSpeechProvider::company)
                .unwrap_or("this provider");
            div()
                .text_color(theme.destructive)
                .child(format!(
                    "The selected environment has no {company} API key. Add one with the key button."
                ))
                .into_any_element()
        } else if let Some(error) = self
            .voice_synthesis_catalog
            .error
            .as_ref()
            .filter(|_| settings.provider != "off" && settings.provider != "system")
        {
            div()
                .text_color(theme.destructive)
                .child(tr(error))
                .into_any_element()
        } else {
            div()
                .child(
                    tr("Read completed replies with the play button beside Copy. Hosted providers receive the response text through the selected environment; a local model runs on it."),
                )
                .into_any_element()
        };
        let mut rows = vec![
            row(
                tr("Speech provider"),
                description,
                None,
                provider_control,
                self.wide,
                cx,
            )
            .into_any_element(),
        ];
        if settings.provider != "off" {
            let remote = settings.provider != "system";
            let catalog = self.voice_synthesis_catalog.clone();
            let model = self.read_aloud_model();
            if remote && catalog.supports_model_selection && !catalog.models.is_empty() {
                let selected = catalog
                    .models
                    .iter()
                    .position(|entry| entry.id == model)
                    .unwrap_or(0);
                let company = synthesis_provider
                    .map(SpeechSynthesisProvider::label)
                    .unwrap_or("speech");
                rows.push(
                    row(
                        tr("Model"),
                        format("22ad648f364e866c", &[("company", company)]).unwrap_or_else(|| {
                            format!("The {company} model that reads replies aloud.")
                        }),
                        None,
                        self.select(Pick::ReadAloudModel, selected, 256., None, cx),
                        self.wide,
                        cx,
                    )
                    .into_any_element(),
                );
            }
            let voices = self.read_aloud_voices();
            if settings.provider == "system"
                || (catalog.supports_voice_selection && !catalog.models.is_empty())
            {
                let control = if voices.is_empty() {
                    sm_field(
                        &self.voice_read_aloud_voice,
                        false,
                        false,
                        false,
                        window,
                        cx,
                    )
                    .into_any_element()
                } else {
                    let selected = voices
                        .iter()
                        .position(|(id, _)| *id == settings.voice)
                        .map(|index| index + 1)
                        .unwrap_or(0);
                    self.select(Pick::ReadAloudVoice, selected, 224., None, cx)
                };
                rows.push(
                    row(
                        key_or_text("19e2a9ff13a49122", "Voice"),
                        tr("An empty value uses the provider’s default voice."),
                        None,
                        control,
                        self.wide,
                        cx,
                    )
                    .into_any_element(),
                );
            }
            let speed_selected = READ_ALOUD_SPEEDS
                .iter()
                .position(|speed| (*speed - settings.speed).abs() < f64::EPSILON)
                .unwrap_or(1);
            rows.push(
                row(
                    key_or_text("b971c34c2a6001c1", "Speed"),
                    tr("Playback speed."),
                    None,
                    self.select(Pick::ReadAloudSpeed, speed_selected, 112., None, cx),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
            let skip = settings.skip_code_blocks;
            let view = cx.entity();
            rows.push(
                row(
                    tr("Skip code blocks"),
                    tr("Read the prose and inline identifiers without narrating fenced code blocks."),
                    None,
                    switch(
                        "settings-read-aloud-skip-code",
                        skip,
                        Rc::new(move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.update_read_aloud(
                                    |settings| settings.skip_code_blocks = !skip,
                                    cx,
                                )
                            })
                        }),
                        window,
                        cx,
                    ),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
            let playing = self.voice_preview.is_some();
            let preview_view = cx.entity();
            let preview_button = button(
                "settings-read-aloud-preview",
                Variant::Outline,
                !self.voice_synthesis_loading,
                cx,
            )
            .debug_selector(|| "settings-read-aloud-preview".to_owned())
            .child(if playing {
                tr("Stop preview")
            } else if self.voice_synthesis_loading {
                "Generating…".to_owned()
            } else {
                tr("Play preview")
            })
            .on_click(move |_, _, cx| {
                preview_view.update(cx, |this, cx| {
                    if this.voice_preview.is_some() {
                        this.stop_voice_preview();
                        cx.notify();
                    } else {
                        this.start_read_aloud_preview(cx);
                    }
                })
            });
            let preview_description = self
                .voice_preview_error
                .clone()
                .unwrap_or_else(|| tr("Play a short sample using the selected speech provider."));
            rows.push(
                row(
                    key_or_text("c4bc14284dfb850e", "Preview"),
                    preview_description,
                    None,
                    preview_button.into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        section(tr("Read aloud"), group(rows, cx))
            .debug_selector(|| format!("voice-section-{}", tr("Read aloud")))
            .into_any_element()
    }

    fn voice_advanced(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let status = self.voice_catalog.status.clone()?;
        if !status.supported || self.voice_catalog.environment.is_none() {
            return None;
        }
        let view = cx.entity();
        let streaming = self.voice.speech_streaming;
        let allowed = status.supports_streaming;
        let toggle: Toggle = Rc::new(move |_, cx| {
            if !allowed {
                return;
            }
            view.update(cx, |this, cx| {
                this.update_voice(|settings| settings.speech_streaming = !streaming, cx)
            })
        });
        let control = switch("settings-speech-streaming", streaming, toggle, window, cx);
        #[cfg(test)]
        let control = div()
            .w(px(30.))
            .h(px(18.))
            .debug_selector(|| "settings-speech-streaming".to_owned())
            .child(control)
            .into_any_element();
        let description = if allowed {
            tr(
                "Transcribe while recording. Turn off to transcribe after stopping, which may help when live transcription falls behind.",
            )
        } else {
            tr("This model doesn’t support native streaming.")
        };
        let streaming_row = row(
            tr("Streaming transcription"),
            description,
            None,
            control,
            self.wide,
            cx,
        );
        let why = self.voice_mutation_reason(cx);
        let hardware = row(
            tr("Hardware"),
            tr("Auto uses the environment’s GPU when it has one."),
            None,
            self.select(
                Pick::Acceleration,
                self.acceleration_index(),
                288.,
                why.clone(),
                cx,
            ),
            self.wide,
            cx,
        );
        let unload = row(
            tr("Unload model"),
            tr("Release the model’s memory on the environment after it sits idle."),
            None,
            self.select(Pick::UnloadTimeout, self.unload_index(), 288., why, cx),
            self.wide,
            cx,
        );
        let mut rows = vec![
            streaming_row.into_any_element(),
            hardware.into_any_element(),
            unload.into_any_element(),
        ];
        if let Some(load_state) = status.load_state.as_deref() {
            rows.push(self.voice_memory_row(load_state, window, cx));
        }
        let open = self.advanced_open;
        let view = cx.entity();
        Some(disclosure(
            "settings-voice-advanced",
            open,
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.advanced_open = !this.advanced_open;
                    this.sync_voice_memory_poll(cx);
                    cx.notify();
                })
            }),
            rows,
            window,
            cx,
        ))
    }

    fn voice_mutation_reason(&self, cx: &App) -> Option<String> {
        if !self.voice_can_manage(cx) {
            Some("You need permission to change settings on this environment.".to_owned())
        } else if self.voice_controls_locked() {
            Some("A transcription model change is still running.".to_owned())
        } else {
            None
        }
    }

    fn voice_memory_row(
        &mut self,
        load_state: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let enabled = self.voice_can_manage(cx)
            && !self.voice_controls_locked()
            && !self.voice_memory_unavailable
            && load_state == "loaded";
        let view = cx.entity();
        let mut unload = button(
            "settings-speech-model-unload",
            Variant::Outline,
            enabled,
            cx,
        )
        .debug_selector(|| "settings-speech-model-unload".to_owned());
        if enabled {
            unload = unload.on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.voice_effect(PendingKind::Unload, json!({"kind": "unload"}), cx)
                })
            });
        }
        let _ = window;
        row(
            tr("Model memory"),
            if self.voice_memory_unavailable {
                tr("Model memory status is unavailable.")
            } else {
                tr(voice::memory_description(load_state))
            },
            None,
            unload.child(tr("Unload now")).into_any_element(),
            self.wide,
            cx,
        )
        .into_any_element()
    }
}

fn format_time(seconds: f32) -> String {
    let seconds = seconds.max(0.).round() as u32;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn shortcut_label(label: &str) -> String {
    match label {
        "Auto" => key_or_text("d4d5c3f7ad6081dc", label),
        "Hold" => key_or_text("cd68c58680f1bf16", label),
        "Toggle" => key_or_text("71891fc6045ccfaf", label),
        _ => tr(label),
    }
}

fn microphone_error(message: &str) -> String {
    let lower = message.to_lowercase();
    if lower.contains("denied") || lower.contains("permission") || lower.contains("not authorized")
    {
        "Microphone access is off. Enable it in System Settings → Privacy & Security → Microphone."
            .to_owned()
    } else if lower.contains("no microphone") || lower.contains("not found") {
        tr("No microphone found.")
    } else {
        message.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::model_chips::{ChipHost, Slot};
    use super::super::{Action, Call, Page, Pick, ScopeBar, ScopedPanel};
    use super::{KeyPurpose, MicTest, VoiceOAuthEffects, voice};
    use crate::permissions::{PermissionState, SessionGrants};
    use crate::projects::MachineKind;
    use crate::providers::{Mark, PickerInstance, PickerModel};
    use crate::settings_labs::{Environment, ScopeData};
    use crate::settings_source_control::SourceControlConfig;
    use crate::settings_voice::{
        CloudSpeechProvider, Destination, InputDevice, SpeechSynthesisProvider,
    };
    use crate::status::CallEvent;
    use crate::voice_audio::{
        CaptureEvent, CaptureHandle, PlaybackEvent, PlaybackHandle, Recording, VoiceAudio,
    };
    use async_channel::Receiver;
    use gpui::EntityInputHandler;
    use gpui::{AppContext, Entity, IntoElement, ParentElement, Render, Styled, Window, div};
    use serde_json::{Value, json};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    const ENV_ID: &str = "voice-model-env";
    const LINK_ENV: &str = "voice-link-env";

    #[derive(Default)]
    struct FakeAudioState {
        devices: Vec<InputDevice>,
        languages: Vec<String>,
        capture_starts: usize,
        capture_devices: Vec<Option<String>>,
        capture_sender: Option<async_channel::Sender<CaptureEvent>>,
        capture_stops: usize,
        fail_capture: Option<String>,
        plays: usize,
        play_sender: Option<async_channel::Sender<PlaybackEvent>>,
        play_stops: usize,
        position: f32,
        playing: bool,
    }

    #[derive(Clone, Default)]
    struct FakeAudio {
        state: Rc<RefCell<FakeAudioState>>,
    }

    impl VoiceAudio for FakeAudio {
        fn input_devices(&mut self) -> Vec<InputDevice> {
            self.state.borrow().devices.clone()
        }

        fn preferred_languages(&self) -> Vec<String> {
            self.state.borrow().languages.clone()
        }

        fn start_capture(
            &mut self,
            device_id: Option<&str>,
            events: async_channel::Sender<CaptureEvent>,
        ) -> Result<Box<dyn CaptureHandle>, String> {
            let mut state = self.state.borrow_mut();
            state.capture_starts += 1;
            state.capture_devices.push(device_id.map(str::to_owned));
            if let Some(error) = &state.fail_capture {
                return Err(error.clone());
            }
            state.capture_sender = Some(events);
            drop(state);
            Ok(Box::new(FakeCapture {
                state: self.state.clone(),
            }))
        }

        fn play(
            &mut self,
            _: &Recording,
            events: async_channel::Sender<PlaybackEvent>,
        ) -> Result<Box<dyn PlaybackHandle>, String> {
            let mut state = self.state.borrow_mut();
            state.plays += 1;
            state.play_sender = Some(events);
            state.position = 0.;
            state.playing = true;
            drop(state);
            Ok(Box::new(FakePlayback {
                state: self.state.clone(),
            }))
        }
    }

    struct FakeCapture {
        state: Rc<RefCell<FakeAudioState>>,
    }

    impl CaptureHandle for FakeCapture {
        fn stop(&mut self) {
            let mut state = self.state.borrow_mut();
            state.capture_stops += 1;
            state.capture_sender = None;
        }
    }

    struct FakePlayback {
        state: Rc<RefCell<FakeAudioState>>,
    }

    impl PlaybackHandle for FakePlayback {
        fn play(&mut self) -> Result<(), String> {
            self.state.borrow_mut().playing = true;
            Ok(())
        }

        fn pause(&mut self) -> Result<(), String> {
            self.state.borrow_mut().playing = false;
            Ok(())
        }

        fn seek(&mut self, seconds: f32) {
            self.state.borrow_mut().position = seconds;
        }

        fn position(&self) -> f32 {
            self.state.borrow().position
        }

        fn is_playing(&self) -> bool {
            self.state.borrow().playing
        }

        fn stop(&mut self) {
            let mut state = self.state.borrow_mut();
            state.play_stops += 1;
            state.playing = false;
        }
    }

    fn advance(cx: &gpui::VisualTestContext, duration: Duration) {
        cx.run_until_parked();
        cx.advance_clock(duration);
        cx.run_until_parked();
    }

    struct LinkedSender(&'static str);

    impl Drop for LinkedSender {
        fn drop(&mut self) {
            crate::environments::set_sender_for_test(self.0, None);
        }
    }

    fn environment_with(id: &str, permissions: &[&str]) -> Environment {
        Environment {
            id: id.to_owned(),
            label: "Voice".to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: true,
            permission: PermissionState::Known(SessionGrants::from_permissions(
                permissions
                    .iter()
                    .map(|scope| (*scope).to_owned())
                    .collect(),
            )),
        }
    }

    fn model(id: &str, state: &str, active: bool) -> Value {
        json!({
            "id": id,
            "name": id,
            "description": "Synthetic model",
            "size": 80_000_000,
            "languages": ["en"],
            "accuracy": 1,
            "speed": 1,
            "recommended": false,
            "supportsStreaming": true,
            "supportsLanguageDetection": true,
            "supportsTranslation": false,
            "active": active,
            "state": state
        })
    }

    fn with_downloaded(id: &str, state: &str, active: bool, downloaded: f64) -> Value {
        let mut value = model(id, state, active);
        value["downloaded"] = json!(downloaded);
        value
    }

    fn status(streaming: bool, acceleration: &str, timeout: &str, load: &str) -> Value {
        json!({
            "supported": true,
            "state": "ready",
            "modelId": "tiny",
            "model": "tiny",
            "size": 80_000_000,
            "supportsStreaming": streaming,
            "supportsTranslation": false,
            "acceleration": acceleration,
            "benchmarkTier": "accelerated",
            "modelUnloadTimeout": timeout,
            "modelLoadState": load,
            "gpuDevices": [{"id": "0", "name": "Test GPU"}]
        })
    }

    fn effects(calls: &Receiver<Action>) -> Vec<(u64, Value)> {
        let mut out = Vec::new();
        while let Ok(action) = calls.try_recv() {
            match action {
                Action::Call {
                    token,
                    call: Call::VoiceEffect,
                    payload,
                } => out.push((token, payload)),
                Action::OpenRouterSignIn { token, request } => {
                    out.push((token, request.payload()));
                }
                _ => {}
            }
        }
        out
    }

    fn kind<'a>(effects: &'a [(u64, Value)], name: &str) -> &'a (u64, Value) {
        effects
            .iter()
            .find(|(_, payload)| payload["kind"] == name)
            .unwrap_or_else(|| panic!("missing {name}"))
    }

    fn reply(
        panel: &Entity<ScopedPanel>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        value: Value,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(value), cx)
            })
        });
    }

    fn answer_status(
        panel: &Entity<ScopedPanel>,
        cx: &mut gpui::VisualTestContext,
        calls: &Receiver<Action>,
        value: Value,
    ) {
        let pending = effects(calls);
        let (token, payload) = kind(&pending, "status");
        assert_eq!(payload["kind"], "status");
        reply(panel, cx, *token, value);
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked_with_frame();
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked_with_frame();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked_with_frame();
    }

    fn painted(cx: &mut gpui::VisualTestContext, selector: &'static str) -> bool {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked_with_frame();
        cx.debug_bounds(selector).is_some()
    }

    fn open_voice(
        cx: &mut gpui::TestAppContext,
        environment_id: &str,
        actions: crate::connection::ActionSender,
    ) -> (Entity<ScopedPanel>, gpui::VisualTestContext) {
        open_voice_with(
            cx,
            environment_id,
            actions,
            &["orchestration:operate", "settings:write"],
        )
    }

    struct VoiceOverlayHarness {
        panel: Entity<ScopedPanel>,
    }

    impl Render for VoiceOverlayHarness {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let overlay = self
                .panel
                .update(cx, |panel, cx| panel.voice_overlay(window, cx));
            div()
                .size_full()
                .child(self.panel.clone())
                .children(overlay)
        }
    }

    fn open_voice_overlay(
        cx: &mut gpui::TestAppContext,
        environment_id: &str,
        actions: crate::connection::ActionSender,
    ) -> (Entity<ScopedPanel>, gpui::VisualTestContext) {
        open_voice_overlay_with(
            cx,
            environment_id,
            actions,
            &["orchestration:operate", "settings:write"],
        )
    }

    fn open_voice_overlay_with(
        cx: &mut gpui::TestAppContext,
        environment_id: &str,
        actions: crate::connection::ActionSender,
        permissions: &[&str],
    ) -> (Entity<ScopedPanel>, gpui::VisualTestContext) {
        let granted = environment_with(environment_id, permissions);
        cx.update(gpui_component::init);
        let (harness, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![granted.clone()],
                        projects: Vec::new(),
                    },
                    cx,
                );
                bar
            });
            let panel = cx.new(|cx| {
                ScopedPanel::new(
                    Page::Voice,
                    voice::TOKEN_BASE,
                    actions.clone(),
                    scope,
                    window,
                    cx,
                )
            });
            VoiceOverlayHarness { panel }
        });
        let panel = cx.read(|cx| harness.read(cx).panel.clone());
        cx.update(|window, _| {
            window.resize(gpui::size(gpui::px(1400.), gpui::px(3600.)));
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.config = SourceControlConfig::from_config(&json!({
                    "environment": {"capabilities": {"cloudVoiceTranscription": true}},
                }));
                panel.set_voice_cloud_capability(environment_id, true, cx);
                panel.grants.destination = Some(Destination::Environment {
                    id: environment_id.to_owned(),
                });
                panel.set_voice_active(true);
                cx.notify();
            });
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        (panel, cx)
    }

    fn open_voice_with(
        cx: &mut gpui::TestAppContext,
        environment_id: &str,
        actions: crate::connection::ActionSender,
        permissions: &[&str],
    ) -> (Entity<ScopedPanel>, gpui::VisualTestContext) {
        let granted = environment_with(environment_id, permissions);
        cx.update(gpui_component::init);
        let (panel, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![granted.clone()],
                        projects: Vec::new(),
                    },
                    cx,
                );
                bar
            });
            ScopedPanel::new(
                Page::Voice,
                voice::TOKEN_BASE,
                actions.clone(),
                scope,
                window,
                cx,
            )
        });
        cx.update(|window, _| {
            window.resize(gpui::size(gpui::px(1400.), gpui::px(3600.)));
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.config = SourceControlConfig::from_config(&json!({
                    "environment": {"capabilities": {"cloudVoiceTranscription": true}},
                }));
                panel.set_voice_cloud_capability(environment_id, true, cx);
                panel.grants.destination = Some(Destination::Environment {
                    id: environment_id.to_owned(),
                });
                panel.set_voice_active(true);
                cx.notify();
            });
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        (panel, cx)
    }

    fn open_voice_audio(
        cx: &mut gpui::TestAppContext,
        environment_id: &str,
        actions: crate::connection::ActionSender,
        permissions: &[&str],
        audio: Box<dyn VoiceAudio>,
    ) -> (Entity<ScopedPanel>, gpui::VisualTestContext) {
        let granted = environment_with(environment_id, permissions);
        cx.update(gpui_component::init);
        let (panel, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![granted.clone()],
                        projects: Vec::new(),
                    },
                    cx,
                );
                bar
            });
            ScopedPanel::new_with_voice_audio(
                Page::Voice,
                voice::TOKEN_BASE,
                actions.clone(),
                scope,
                window,
                cx,
                audio,
            )
        });
        cx.update(|window, _| {
            window.resize(gpui::size(gpui::px(1400.), gpui::px(3600.)));
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.grants.destination = Some(Destination::Environment {
                    id: environment_id.to_owned(),
                });
                panel.set_voice_active(true);
                cx.notify();
            });
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        (panel, cx)
    }

    #[gpui::test]
    fn voice_model_rows_send_effects_and_streaming_persists(cx: &mut gpui::TestAppContext) {
        let _linked = LinkedSender(ENV_ID);
        let (actions, calls) = async_channel::unbounded();
        let (primary, primary_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(ENV_ID, Some(actions));
        let (panel, ref mut cx) = open_voice(cx, ENV_ID, primary);
        let loaded = effects(&calls);
        assert_eq!(
            loaded.len(),
            2,
            "opening Voice requests status and the catalog"
        );
        reply(
            &panel,
            cx,
            kind(&loaded, "status").0,
            status(true, "auto", "min_5", "loaded"),
        );
        reply(
            &panel,
            cx,
            kind(&loaded, "models").0,
            json!({"models": [model("tiny", "downloadable", false), model("small", "downloading", false)]}),
        );
        let progress = effects(&calls);
        assert_eq!(progress.len(), 1);
        assert_eq!(progress[0].1["kind"], "models-progress");
        reply(
            &panel,
            cx,
            progress[0].0,
            json!({"models": [
                model("tiny", "downloadable", false),
                with_downloaded("small", "downloading", false, 40_000_000.0)
            ]}),
        );

        assert!(painted(cx, "settings-speech-model-download-1"));
        assert!(painted(cx, "settings-speech-model-cancel-0"));
        assert!(painted(cx, "settings-speech-model-progress-0"));
        click(cx, "settings-speech-model-cancel-0");
        let cancel = effects(&calls);
        assert_eq!(cancel.len(), 1);
        assert_eq!(cancel[0].1["kind"], "cancel");
        assert_eq!(cancel[0].1["modelId"], "small");
        reply(
            &panel,
            cx,
            cancel[0].0,
            json!({"models": [model("tiny", "downloadable", false), model("small", "downloadable", false)]}),
        );
        answer_status(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));

        click(cx, "settings-speech-model-download-0");
        let download = effects(&calls);
        let started = kind(&download, "download");
        assert_eq!(started.1["modelId"], "tiny");
        let _ = kind(&download, "models-progress");
        reply(
            &panel,
            cx,
            started.0,
            json!({"models": [model("tiny", "installed", false), model("small", "downloadable", false)]}),
        );
        answer_status(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        assert!(painted(cx, "settings-speech-model-use-0"));
        assert!(!painted(cx, "settings-speech-model-download-0"));

        click(cx, "settings-speech-model-use-0");
        let select = effects(&calls);
        assert_eq!(select[0].1["kind"], "select");
        assert_eq!(select[0].1["modelId"], "tiny");
        reply(
            &panel,
            cx,
            select[0].0,
            json!({"models": [model("tiny", "installed", true), model("small", "downloadable", false)]}),
        );
        answer_status(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        assert!(painted(cx, "settings-speech-model-selected-0"));

        click(cx, "settings-speech-model-remove-0");
        let remove = effects(&calls);
        assert_eq!(remove[0].1["kind"], "remove");
        assert_eq!(remove[0].1["modelId"], "tiny");
        reply(
            &panel,
            cx,
            remove[0].0,
            json!({"models": [model("tiny", "downloadable", false)]}),
        );
        answer_status(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));

        click(cx, "settings-voice-advanced");
        click(cx, "settings-speech-streaming");
        assert!(!cx.read(|cx| panel.read(cx).voice.speech_streaming));
        let text = cx.read(|cx| panel.read(cx).voice.to_json(None));
        let document: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(document["speechStreaming"], false);

        click(cx, "settings-speech-hardware");
        click(cx, "settings-speech-hardware-1");
        let hardware = effects(&calls);
        assert_eq!(hardware[0].1["kind"], "acceleration");
        assert_eq!(hardware[0].1["acceleration"], "cpu");
        reply(
            &panel,
            cx,
            hardware[0].0,
            status(false, "cpu", "min_5", "loaded"),
        );
        click(cx, "settings-speech-streaming");
        assert!(
            !cx.read(|cx| panel.read(cx).voice.speech_streaming),
            "a model without native streaming does not change the saved switch"
        );

        click(cx, "settings-speech-unload-timeout");
        click(cx, "settings-speech-unload-timeout-1");
        let timeout = effects(&calls);
        assert_eq!(timeout[0].1["kind"], "unload-timeout");
        assert_eq!(timeout[0].1["timeout"], "immediately");
        reply(
            &panel,
            cx,
            timeout[0].0,
            status(false, "cpu", "immediately", "loaded"),
        );

        click(cx, "settings-speech-model-unload");
        let unload = effects(&calls);
        assert_eq!(unload.len(), 1);
        assert_eq!(unload[0].1["kind"], "unload");
        reply(&panel, cx, unload[0].0, Value::Null);
        answer_status(
            &panel,
            cx,
            &calls,
            status(false, "cpu", "immediately", "unloaded"),
        );
        click(cx, "settings-speech-model-unload");
        assert!(
            effects(&calls).is_empty(),
            "Unload now waits until a model is loaded"
        );
        assert!(effects(&primary_calls).is_empty());
    }

    #[gpui::test]
    fn voice_model_settings_use_the_attached_sender(cx: &mut gpui::TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, "primary", actions);
        let loaded = effects(&calls);
        assert_eq!(loaded.len(), 2);
        reply(
            &panel,
            cx,
            kind(&loaded, "status").0,
            status(true, "auto", "min_5", "loaded"),
        );
        reply(&panel, cx, kind(&loaded, "models").0, json!({"models": []}));
        click(cx, "settings-voice-advanced");
        click(cx, "settings-speech-hardware");
        click(cx, "settings-speech-hardware-1");
        let sent = effects(&calls);
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].1,
            json!({"kind": "acceleration", "acceleration": "cpu"})
        );
    }

    #[gpui::test]
    fn voice_memory_refresh_runs_only_while_advanced_is_open(cx: &mut gpui::TestAppContext) {
        fn advance_poll_clock(cx: &gpui::VisualTestContext) {
            cx.run_until_parked();
            cx.advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        }

        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, "primary", actions);
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.set_voice_active(true)));
        let initial = effects(&calls);
        reply(
            &panel,
            cx,
            kind(&initial, "status").0,
            status(true, "auto", "min_5", "loaded"),
        );
        reply(
            &panel,
            cx,
            kind(&initial, "models").0,
            json!({"models": []}),
        );
        advance_poll_clock(cx);
        assert!(effects(&calls).is_empty());

        click(cx, "settings-voice-advanced");
        advance_poll_clock(cx);
        let first = effects(&calls);
        let token = kind(&first, "status").0;
        advance_poll_clock(cx);
        assert!(effects(&calls).is_empty());
        reply(&panel, cx, token, status(true, "auto", "min_5", "unloaded"));
        assert_eq!(
            cx.read(|cx| panel
                .read(cx)
                .voice_catalog
                .status
                .as_ref()
                .unwrap()
                .load_state
                .clone()),
            Some("unloaded".to_owned())
        );

        click(cx, "settings-voice-advanced");
        advance_poll_clock(cx);
        assert!(effects(&calls).is_empty());
        click(cx, "settings-voice-advanced");
        advance_poll_clock(cx);
        let next = effects(&calls);
        let token = kind(&next, "status").0;
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.set_voice_active(false)));
        reply(&panel, cx, token, status(true, "auto", "min_5", "loaded"));
        advance_poll_clock(cx);
        assert!(effects(&calls).is_empty());
        assert_eq!(
            cx.read(|cx| panel
                .read(cx)
                .voice_catalog
                .status
                .as_ref()
                .unwrap()
                .load_state
                .clone()),
            Some("unloaded".to_owned())
        );
    }

    fn set_text(
        cx: &mut gpui::VisualTestContext,
        input: &Entity<gpui_component::input::InputState>,
        text: &str,
    ) {
        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.select_all(window, cx);
                state.replace_text_in_range(None, text, window, cx);
            });
        });
        cx.run_until_parked();
    }

    fn replace_permissions(
        panel: &Entity<ScopedPanel>,
        cx: &mut gpui::VisualTestContext,
        id: &str,
        permissions: &[&str],
    ) {
        let granted = environment_with(id, permissions);
        cx.update(|_, cx| {
            let scope = panel.read(cx).scope.clone();
            scope.update(cx, |bar, cx| {
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![granted],
                        projects: Vec::new(),
                    },
                    cx,
                );
            });
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn voice_model_browser_filters_progress_and_links_only_the_selected_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let _linked = LinkedSender(LINK_ENV);
        let (actions, calls) = async_channel::unbounded();
        let (primary, primary_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(LINK_ENV, Some(actions));
        let (panel, ref mut cx) = open_voice_with(
            cx,
            LINK_ENV,
            primary,
            &["orchestration:operate", "settings:write", "filesystem:read"],
        );
        let loaded = effects(&calls);
        let mut listed = status(true, "auto", "min_5", "unloaded");
        listed["supportsModelLinking"] = json!(true);
        reply(&panel, cx, kind(&loaded, "status").0, listed);
        reply(
            &panel,
            cx,
            kind(&loaded, "models").0,
            json!({"models": [
                model("alpha", "installed", false),
                {
                    "id": "beta",
                    "name": "beta",
                    "description": "French notes",
                    "size": 80_000_000,
                    "languages": ["fr"],
                    "accuracy": 1,
                    "speed": 1,
                    "recommended": false,
                    "supportsStreaming": true,
                    "supportsLanguageDetection": true,
                    "supportsTranslation": false,
                    "active": false,
                    "state": "downloadable"
                }
            ]}),
        );
        let search = cx.read(|cx| panel.read(cx).voice_search.clone());
        set_text(cx, &search, "beta");
        assert!(painted(cx, "settings-speech-model-download-0"));
        assert!(!painted(cx, "settings-speech-model-use-0"));
        set_text(cx, &search, "");
        click(cx, "settings-speech-model-languages");
        click(cx, "settings-speech-model-language-en");
        assert!(painted(cx, "settings-speech-model-use-0"));
        assert!(!painted(cx, "settings-speech-model-download-0"));
        click(cx, "settings-speech-model-language-all");
        click(cx, "settings-speech-model-downloaded");
        assert!(painted(cx, "settings-speech-model-use-0"));
        assert!(!painted(cx, "settings-speech-model-download-0"));
        click(cx, "settings-speech-model-downloaded");
        click(cx, "settings-speech-model-sort");
        click(cx, "settings-speech-model-sort-1");
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice_sort),
            voice::ModelSort::Size
        );
        set_text(cx, &search, "beta");

        click(cx, "settings-speech-model-download-0");
        let started = effects(&calls);
        let download = kind(&started, "download");
        let progress = kind(&started, "models-progress");
        reply(
            &panel,
            cx,
            progress.0,
            json!({"models": [
                model("alpha", "installed", false),
                with_downloaded("beta", "downloading", false, 40_000_000.0)
            ]}),
        );
        let settled = cx.read(|cx| {
            panel
                .read(cx)
                .voice_catalog
                .models
                .iter()
                .find(|model| model.id == "beta")
                .map(|model| (model.downloaded, model.state.clone()))
                .unwrap()
        });
        assert_eq!(settled.0, Some(40_000_000.0));
        assert_eq!(settled.1, "downloading");
        assert_eq!(
            voice::download_percent(settled.0.unwrap(), 80_000_000.0),
            50
        );
        assert!(painted(cx, "settings-speech-model-progress-0"));
        cx.run_until_parked();
        cx.advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let late_progress = kind(&effects(&calls), "models-progress").0;
        reply(
            &panel,
            cx,
            download.0,
            json!({"models": [
                model("alpha", "installed", false),
                model("beta", "installed", false)
            ]}),
        );
        reply(
            &panel,
            cx,
            late_progress,
            json!({"models": [with_downloaded("beta", "downloading", false, 50_000_000.0)]}),
        );
        assert!(!painted(cx, "settings-speech-model-progress-0"));
        let mut linked_status = status(true, "auto", "min_5", "unloaded");
        linked_status["supportsModelLinking"] = json!(true);
        answer_status(&panel, cx, &calls, linked_status);

        let path = "~/models/whisper.bin";
        let link_input = cx.read(|cx| panel.read(cx).voice_link_path.clone());
        set_text(cx, &link_input, path);
        click(cx, "settings-speech-model-link");
        let linked = effects(&calls);
        assert_eq!(linked.len(), 1);
        assert_eq!(linked[0].1["kind"], "link");
        assert_eq!(linked[0].1["path"], path);
        assert!(linked[0].1.get("localPath").is_none());
        assert!(effects(&primary_calls).is_empty());

        replace_permissions(
            &panel,
            cx,
            LINK_ENV,
            &["orchestration:operate", "filesystem:read"],
        );
        set_text(cx, &link_input, path);
        assert!(painted(cx, "settings-speech-model-link"));
        click(cx, "settings-speech-model-link");
        assert!(
            effects(&calls).is_empty(),
            "linking also needs permission to change speech models"
        );

        replace_permissions(
            &panel,
            cx,
            LINK_ENV,
            &["orchestration:operate", "settings:write"],
        );
        assert!(
            !painted(cx, "settings-speech-model-link"),
            "a linked path is hidden without filesystem:read"
        );
        assert!(effects(&calls).is_empty());
        assert!(effects(&primary_calls).is_empty());
    }

    fn input_device(id: &str, label: &str) -> InputDevice {
        InputDevice {
            id: id.to_owned(),
            label: label.to_owned(),
            is_default: false,
        }
    }

    #[gpui::test]
    fn voice_microphones_follow_device_changes_and_mark_in_use(cx: &mut gpui::TestAppContext) {
        let state = Rc::new(RefCell::new(FakeAudioState {
            devices: vec![
                input_device("usb", "USB mic"),
                input_device("desk", "Desk mic"),
            ],
            ..FakeAudioState::default()
        }));
        let (actions, _calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice_audio(
            cx,
            "primary",
            actions,
            &["orchestration:operate"],
            Box::new(FakeAudio {
                state: state.clone(),
            }),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.voice.microphones = vec![voice::Mic::Default];
                panel.refresh_voice_devices(cx);
            });
        });
        assert!(painted(cx, "settings-microphone-in-use-0"));
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice.order()),
            vec![
                voice::Mic::Default,
                voice::Mic::Device {
                    id: "usb".to_owned(),
                    label: "USB mic".to_owned()
                },
                voice::Mic::Device {
                    id: "desk".to_owned(),
                    label: "Desk mic".to_owned()
                },
            ]
        );

        state.borrow_mut().devices = vec![input_device("desk", "Desk mic")];
        advance(cx, Duration::from_secs(1));
        assert!(
            painted(cx, "settings-microphone-disconnected-1"),
            "a device that leaves is marked without pressing Refresh"
        );

        click(cx, "settings-move-microphone-up-2");
        click(cx, "settings-move-microphone-up-1");
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice.order().first().cloned().unwrap()),
            voice::Mic::Device {
                id: "desk".to_owned(),
                label: "Desk mic".to_owned()
            }
        );
        assert!(
            painted(cx, "settings-microphone-in-use-0"),
            "the first connected microphone in the saved order is in use"
        );
    }

    #[gpui::test]
    fn voice_microphone_test_records_and_plays_synthetic_audio(cx: &mut gpui::TestAppContext) {
        let state = Rc::new(RefCell::new(FakeAudioState {
            devices: vec![input_device("usb", "USB mic")],
            ..FakeAudioState::default()
        }));
        let (actions, _calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice_audio(
            cx,
            "primary",
            actions,
            &["orchestration:operate"],
            Box::new(FakeAudio {
                state: state.clone(),
            }),
        );
        click(cx, "settings-test-microphone");
        assert_eq!(state.borrow().capture_starts, 1);
        assert_eq!(state.borrow().capture_devices, vec![None]);
        let capture = state.borrow().capture_sender.clone().unwrap();
        capture
            .try_send(CaptureEvent::Samples(vec![0.25; 1_600]))
            .unwrap();
        capture.try_send(CaptureEvent::Level(0.5)).unwrap();
        advance(cx, Duration::from_secs(1));
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice_mic_test),
            MicTest::Recording
        );
        assert_eq!(cx.read(|cx| panel.read(cx).voice_mic_level), 0.5);
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice_mic_elapsed),
            Duration::from_secs(1)
        );

        click(cx, "settings-test-microphone");
        assert_eq!(state.borrow().capture_stops, 1);
        assert_eq!(cx.read(|cx| panel.read(cx).voice_mic_test), MicTest::Ready);
        assert_eq!(
            cx.read(|cx| panel
                .read(cx)
                .voice_recording
                .as_ref()
                .unwrap()
                .samples
                .len()),
            1_600
        );
        assert!(painted(cx, "settings-test-microphone-play"));

        click(cx, "settings-test-microphone-play");
        assert_eq!(state.borrow().plays, 1);
        assert!(cx.read(|cx| panel.read(cx).voice_playback_playing));
        let playback = state.borrow().play_sender.clone().unwrap();
        playback.try_send(PlaybackEvent::Ended).unwrap();
        cx.run_until_parked();
        assert!(!cx.read(|cx| panel.read(cx).voice_playback_playing));

        click(cx, "settings-test-microphone-discard");
        assert_eq!(cx.read(|cx| panel.read(cx).voice_mic_test), MicTest::Idle);
        assert!(cx.read(|cx| panel.read(cx).voice_recording.is_none()));
        assert_eq!(state.borrow().play_stops, 1);
    }

    #[gpui::test]
    fn voice_microphone_test_reports_permission_and_stops_with_the_tab(
        cx: &mut gpui::TestAppContext,
    ) {
        let state = Rc::new(RefCell::new(FakeAudioState {
            devices: vec![input_device("usb", "USB mic")],
            fail_capture: Some("Microphone permission denied".to_owned()),
            ..FakeAudioState::default()
        }));
        let (actions, _calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice_audio(
            cx,
            "primary",
            actions,
            &["orchestration:operate"],
            Box::new(FakeAudio {
                state: state.clone(),
            }),
        );
        click(cx, "settings-test-microphone");
        let error = cx.read(|cx| panel.read(cx).voice_mic_error.clone().unwrap());
        assert!(error.contains("Microphone access is off"), "{error}");
        assert_eq!(cx.read(|cx| panel.read(cx).voice_mic_test), MicTest::Idle);
        click(cx, "settings-test-microphone-cancel");
        assert!(cx.read(|cx| panel.read(cx).voice_mic_error.is_none()));

        state.borrow_mut().fail_capture = None;
        click(cx, "settings-test-microphone");
        assert_eq!(state.borrow().capture_starts, 2);
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.set_voice_active(false)));
        assert_eq!(state.borrow().capture_stops, 1);
        assert_eq!(cx.read(|cx| panel.read(cx).voice_mic_test), MicTest::Idle);
        assert!(cx.read(|cx| panel.read(cx).voice_recording.is_none()));
    }

    #[gpui::test]
    fn voice_model_browser_defaults_to_the_first_preferred_system_language(
        cx: &mut gpui::TestAppContext,
    ) {
        const LANG_ENV: &str = "voice-language-env";
        let _linked = LinkedSender(LANG_ENV);
        let state = Rc::new(RefCell::new(FakeAudioState {
            languages: vec!["fr-CA".to_owned(), "en-US".to_owned()],
            ..FakeAudioState::default()
        }));
        let (actions, calls) = async_channel::unbounded();
        let (primary, _primary_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(LANG_ENV, Some(actions));
        let (panel, ref mut cx) = open_voice_audio(
            cx,
            LANG_ENV,
            primary,
            &["orchestration:operate", "settings:write"],
            Box::new(FakeAudio {
                state: state.clone(),
            }),
        );
        let loaded = effects(&calls);
        reply(
            &panel,
            cx,
            kind(&loaded, "status").0,
            status(true, "auto", "min_5", "loaded"),
        );
        reply(
            &panel,
            cx,
            kind(&loaded, "models").0,
            json!({"models": [
                model("alpha", "installed", false),
                {
                    "id": "beta",
                    "name": "beta",
                    "description": "French notes",
                    "size": 80_000_000,
                    "languages": ["fr"],
                    "accuracy": 1,
                    "speed": 1,
                    "recommended": false,
                    "supportsStreaming": true,
                    "supportsLanguageDetection": true,
                    "supportsTranslation": false,
                    "active": false,
                    "state": "installed"
                }
            ]}),
        );
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice_languages.clone()),
            vec!["fr".to_owned()]
        );
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice_language_codes())[0],
            "fr".to_owned()
        );

        click(cx, "settings-speech-model-languages");
        click(cx, "settings-speech-model-language-all");
        assert!(cx.read(|cx| panel.read(cx).voice_languages.is_empty()));
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| panel.maybe_default_voice_language());
        });
        assert!(
            cx.read(|cx| panel.read(cx).voice_languages.is_empty()),
            "an explicit All languages choice is not replaced by the system default"
        );
    }

    #[gpui::test]
    fn native_transcription_consumes_the_streaming_switch_and_routes_replies(
        cx: &mut gpui::TestAppContext,
    ) {
        let state = Rc::new(RefCell::new(FakeAudioState::default()));
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice_audio(
            cx,
            "primary",
            actions,
            &["orchestration:operate"],
            Box::new(FakeAudio {
                state: state.clone(),
            }),
        );
        let loaded = effects(&calls);
        reply(
            &panel,
            cx,
            kind(&loaded, "status").0,
            status(true, "auto", "min_5", "loaded"),
        );
        reply(&panel, cx, kind(&loaded, "models").0, json!({"models": []}));

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.start_native_transcription(cx)))
            .unwrap();
        assert!(cx.read(|cx| {
            panel
                .read(cx)
                .voice_session
                .as_ref()
                .unwrap()
                .used_streaming()
        }));
        let mut started = false;
        while let Ok(action) = calls.try_recv() {
            if let Action::VoiceStream {
                command: crate::connection::VoiceStreamCommand::Start { .. },
                ..
            } = action
            {
                started = true;
            }
        }
        assert!(started, "the live path opens a speech stream");

        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.push_native_transcription_audio(&[0.1, 0.2]).unwrap();
                panel.finish_native_transcription().unwrap();
            })
        });
        let mut audio = false;
        let mut finished = false;
        while let Ok(action) = calls.try_recv() {
            match action {
                Action::VoiceStream {
                    command: crate::connection::VoiceStreamCommand::Audio(pcm),
                    ..
                } => {
                    assert_eq!(pcm.len(), 8);
                    audio = true;
                }
                Action::VoiceStream {
                    command: crate::connection::VoiceStreamCommand::Finish,
                    ..
                } => finished = true,
                _ => {}
            }
        }
        assert!(audio && finished);

        let token = cx.read(|cx| panel.read(cx).voice_session_token.unwrap());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(json!({"text": "hello"})), cx);
            })
        });
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice_session.as_ref().unwrap().phase()),
            crate::voice_input::SessionPhase::Done
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.voice.speech_streaming = false;
                panel.start_native_transcription(cx).unwrap();
            })
        });
        assert!(!cx.read(|cx| {
            panel
                .read(cx)
                .voice_session
                .as_ref()
                .unwrap()
                .used_streaming()
        }));
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.push_native_transcription_audio(&[0.5]).unwrap();
                panel.finish_native_transcription().unwrap();
            })
        });
        let mut batch = None;
        while let Ok(action) = calls.try_recv() {
            if let Action::VoiceTranscribe { pcm, options, .. } = action {
                batch = Some((pcm, options));
            }
        }
        let (pcm, options) = batch.expect("the batch path posts one transcription");
        assert_eq!(pcm.len(), 4);
        assert_eq!(options["speechLanguage"], "auto");
        let token = cx.read(|cx| panel.read(cx).voice_session_token.unwrap());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(json!({"text": "batch"})), cx);
            })
        });
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice_session.as_ref().unwrap().phase()),
            crate::voice_input::SessionPhase::Done
        );
    }

    fn answer_initial_voice(
        panel: &Entity<ScopedPanel>,
        cx: &mut gpui::VisualTestContext,
        calls: &Receiver<Action>,
        status_value: Value,
    ) {
        let loaded = effects(calls);
        if let Some((token, _)) = loaded
            .iter()
            .find(|(_, payload)| payload["kind"] == "status")
        {
            reply(panel, cx, *token, status_value);
        }
        if let Some((token, _)) = loaded
            .iter()
            .find(|(_, payload)| payload["kind"] == "models")
        {
            reply(panel, cx, *token, json!({"models": []}));
        }
    }

    fn cloud_keys(openrouter: bool) -> Value {
        json!({
            "openai": false,
            "xai": false,
            "openrouter": openrouter,
            "elevenlabs": false,
        })
    }

    fn set_dialog_key(panel: &Entity<ScopedPanel>, cx: &mut gpui::VisualTestContext, key: &str) {
        cx.update(|window, cx| {
            let secret = panel
                .read(cx)
                .voice_key_dialog
                .as_ref()
                .expect("key dialog")
                .secret
                .clone();
            secret.update(cx, |field, cx| field.set_typed(key, window, cx));
        });
    }

    #[derive(Clone, Default)]
    struct OAuthOpenRecorder {
        urls: Rc<RefCell<Vec<String>>>,
    }

    impl VoiceOAuthEffects for OAuthOpenRecorder {
        fn open(&mut self, url: &str, _: &mut gpui::App) {
            self.urls.borrow_mut().push(url.to_owned());
        }
    }

    fn record_oauth_opens(
        panel: &Entity<ScopedPanel>,
        cx: &mut gpui::VisualTestContext,
    ) -> Rc<RefCell<Vec<String>>> {
        let recorder = OAuthOpenRecorder::default();
        let urls = recorder.urls.clone();
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.voice_oauth_effects = Box::new(recorder)
            });
        });
        urls
    }

    fn open_openrouter_dialog(
        panel: &Entity<ScopedPanel>,
        cx: &mut gpui::VisualTestContext,
        calls: &Receiver<Action>,
        purpose: KeyPurpose,
    ) {
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_voice_key_dialog(purpose, window, cx)
            });
        });
        let pending = effects(calls);
        if let Some((token, _)) = pending
            .iter()
            .find(|(_, payload)| payload["kind"] == "cloud-models")
        {
            reply(panel, cx, *token, json!({"models": []}));
        }
        reply(panel, cx, kind(&pending, "cloud-keys").0, cloud_keys(false));
        cx.run_until_parked();
        assert!(cx.read(|cx| {
            panel
                .read(cx)
                .voice_key_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.saved == Some(false))
        }));
    }

    fn start_openrouter(
        panel: &Entity<ScopedPanel>,
        cx: &mut gpui::VisualTestContext,
        calls: &Receiver<Action>,
        paste_code: bool,
    ) {
        click(cx, "settings-openrouter-sign-in");
        let sent = effects(calls);
        let start = kind(&sent, "openrouter-sign-in-start");
        reply(
            panel,
            cx,
            start.0,
            json!({
                "authorizationUrl": "https://openrouter.ai/auth?state=synthetic-state",
                "state": "synthetic-state",
                "pasteCode": paste_code,
            }),
        );
        cx.run_until_parked();
    }

    fn save_key_dialog(panel: &Entity<ScopedPanel>, cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.save_voice_key(window, cx));
        });
    }

    #[gpui::test]
    fn voice_language_and_translate_rows_persist(cx: &mut gpui::TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, "primary", actions);
        let mut status = status(true, "auto", "min_5", "loaded");
        status["supportsTranslation"] = json!(true);
        status["supportsLanguageDetection"] = json!(true);
        status["languages"] = json!(["en", "fr"]);
        answer_initial_voice(&panel, cx, &calls, status);

        assert!(painted(cx, "settings-speech-language"));
        click(cx, "settings-speech-language");
        click(cx, "settings-speech-language-2");
        assert_eq!(cx.read(|cx| panel.read(cx).voice.language.clone()), "fr");

        assert!(painted(cx, "settings-speech-translate"));
        click(cx, "settings-speech-translate");
        assert!(cx.read(|cx| panel.read(cx).voice.translate_to_english));
        let document: Value =
            serde_json::from_str(&cx.read(|cx| panel.read(cx).voice.to_json(None))).unwrap();
        assert_eq!(document["speechLanguage"], "fr");
        assert_eq!(document["speechTranslateToEnglish"], true);
    }

    #[gpui::test]
    fn cloud_transcription_is_offered_only_by_capable_environments(cx: &mut gpui::TestAppContext) {
        let (actions, _calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, "primary", actions);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_data(
                        ScopeData {
                            ready: true,
                            environments: vec![
                                environment_with("primary", &[]),
                                environment_with("remote", &[]),
                            ],
                            projects: Vec::new(),
                        },
                        cx,
                    );
                });
                panel.config = SourceControlConfig::default();
                panel.set_voice_cloud_capability("remote", true, cx);
            });
        });
        let owners = cx.read(|cx| {
            panel
                .read(cx)
                .destinations(cx)
                .into_iter()
                .filter_map(|(choice, _)| match choice {
                    Some(Destination::Cloud { environment, .. }) => Some(environment),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        assert_eq!(owners, vec!["remote"; CloudSpeechProvider::ALL.len()]);
    }

    #[gpui::test]
    fn apple_speech_destination_uses_discovered_locales(cx: &mut gpui::TestAppContext) {
        let (actions, _calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, "primary", actions);
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.voice_apple_probe = None;
                panel.voice_apple_probed = true;
                panel.voice_apple_locales = vec!["en-US".to_owned(), "fr-FR".to_owned()];
            })
        });
        let destinations = cx.read(|cx| panel.read(cx).destinations(cx));
        assert!(matches!(destinations[1].0, Some(Destination::Device)));

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.pick_voice(Pick::Destination, 1, window, cx)
            })
        });
        assert_eq!(
            cx.read(|cx| panel.read(cx).grants.destination.clone()),
            Some(Destination::Device)
        );
        let choices = cx.read(|cx| panel.read(cx).language_choices());
        assert!(choices.iter().any(|(code, _)| code == "fr-FR"));
    }

    #[gpui::test]
    fn cloud_dictation_key_saves_activates_and_removes(cx: &mut gpui::TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, "primary", actions);
        answer_initial_voice(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        let destination = Destination::Cloud {
            environment: "primary".to_owned(),
            provider: CloudSpeechProvider::OpenRouter,
            model: Some(voice::DEFAULT_OPENROUTER_MODEL.to_owned()),
        };
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_voice_key_dialog(
                    KeyPurpose::Transcription {
                        destination: destination.clone(),
                    },
                    window,
                    cx,
                )
            })
        });
        let pending = effects(&calls);
        if let Some((token, _)) = pending
            .iter()
            .find(|(_, payload)| payload["kind"] == "cloud-models")
        {
            reply(&panel, cx, *token, json!({"models": []}));
        }
        let keys_token = kind(&pending, "cloud-keys").0;
        reply(&panel, cx, keys_token, cloud_keys(false));
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice_key_dialog.as_ref().unwrap().saved),
            Some(false)
        );

        set_dialog_key(&panel, cx, "fixture-transcription-key");
        save_key_dialog(&panel, cx);
        let sent = effects(&calls);
        let set = kind(&sent, "set-cloud-key");
        assert_eq!(set.1["provider"], "openrouter");
        assert_eq!(set.1["key"], "fixture-transcription-key");
        reply(&panel, cx, set.0, cloud_keys(true));
        assert!(matches!(
            cx.read(|cx| panel.read(cx).grants.destination.clone()),
            Some(Destination::Cloud {
                provider: CloudSpeechProvider::OpenRouter,
                ..
            })
        ));

        let pending = effects(&calls);
        if let Some((token, _)) = pending
            .iter()
            .find(|(_, payload)| payload["kind"] == "cloud-keys")
        {
            reply(&panel, cx, *token, cloud_keys(true));
        }
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_voice_key_dialog(KeyPurpose::Transcription { destination }, window, cx)
            })
        });
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice_key_dialog.as_ref().unwrap().saved),
            Some(true)
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.voice_key_dialog.as_mut().unwrap().remove = true;
            })
        });
        save_key_dialog(&panel, cx);
        let sent = effects(&calls);
        let remove = kind(&sent, "set-cloud-key");
        assert_eq!(remove.1["key"], Value::Null);
        reply(&panel, cx, remove.0, cloud_keys(false));
        assert!(cx.read(|cx| panel.read(cx).voice_key_dialog.is_none()));
    }

    #[gpui::test]
    fn openrouter_oauth_callback_polls_and_activates_dictation(cx: &mut gpui::TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice_overlay(cx, "primary", actions);
        answer_initial_voice(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        let opened = record_oauth_opens(&panel, cx);
        open_openrouter_dialog(
            &panel,
            cx,
            &calls,
            KeyPurpose::Transcription {
                destination: Destination::Cloud {
                    environment: "primary".to_owned(),
                    provider: CloudSpeechProvider::OpenRouter,
                    model: Some(voice::DEFAULT_OPENROUTER_MODEL.to_owned()),
                },
            },
        );
        assert!(painted(cx, "settings-openrouter-sign-in"));
        start_openrouter(&panel, cx, &calls, false);
        assert_eq!(opened.borrow().len(), 1);
        assert_eq!(
            cx.read(|cx| panel
                .read(cx)
                .voice_key_dialog
                .as_ref()
                .unwrap()
                .oauth
                .phase()),
            voice::OpenRouterPhase::Waiting
        );

        click(cx, "settings-openrouter-check");
        let sent = effects(&calls);
        let pending = kind(&sent, "openrouter-sign-in-status");
        assert!(pending.1.get("state").and_then(Value::as_str).is_some());
        reply(&panel, cx, pending.0, json!({"status": "pending"}));
        assert_eq!(
            cx.read(|cx| panel
                .read(cx)
                .voice_key_dialog
                .as_ref()
                .unwrap()
                .oauth
                .phase()),
            voice::OpenRouterPhase::Waiting
        );

        click(cx, "settings-openrouter-check");
        let sent = effects(&calls);
        let signed_in = kind(&sent, "openrouter-sign-in-status");
        reply(&panel, cx, signed_in.0, json!({"status": "signed-in"}));
        assert!(cx.read(|cx| panel.read(cx).voice_key_dialog.is_none()));
        assert!(matches!(
            cx.read(|cx| panel.read(cx).grants.destination.clone()),
            Some(Destination::Cloud {
                provider: CloudSpeechProvider::OpenRouter,
                ..
            })
        ));
    }

    #[gpui::test]
    fn openrouter_oauth_pasted_code_uses_the_shared_read_aloud_key(cx: &mut gpui::TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice_overlay(cx, "primary", actions);
        answer_initial_voice(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        let _opened = record_oauth_opens(&panel, cx);
        open_openrouter_dialog(
            &panel,
            cx,
            &calls,
            KeyPurpose::ReadAloud {
                environment: "primary".to_owned(),
                provider: SpeechSynthesisProvider::OpenRouter,
            },
        );
        start_openrouter(&panel, cx, &calls, true);
        assert_eq!(
            cx.read(|cx| panel
                .read(cx)
                .voice_key_dialog
                .as_ref()
                .unwrap()
                .oauth
                .phase()),
            voice::OpenRouterPhase::Code
        );
        let code = cx.read(|cx| {
            panel
                .read(cx)
                .voice_key_dialog
                .as_ref()
                .unwrap()
                .oauth_code
                .clone()
        });
        set_text(cx, &code, "synthetic-code");
        click(cx, "settings-openrouter-finish");
        let sent = effects(&calls);
        let finish = kind(&sent, "openrouter-sign-in-finish");
        assert!(finish.1.get("state").and_then(Value::as_str).is_some());
        assert!(finish.1.get("code").and_then(Value::as_str).is_some());
        reply(&panel, cx, finish.0, Value::Null);
        assert!(cx.read(|cx| panel.read(cx).voice_key_dialog.is_none()));
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice.read_aloud.provider.clone()),
            "openrouter"
        );
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice.read_aloud.environment.clone()),
            Some("primary".to_owned())
        );
        let sent = effects(&calls);
        assert!(
            sent.iter()
                .any(|(_, payload)| payload["kind"] == "cloud-keys")
        );
        assert!(
            sent.iter()
                .any(|(_, payload)| payload["kind"] == "synthesis-catalog")
        );
    }

    #[gpui::test]
    fn openrouter_oauth_cancel_discards_late_status_replies(cx: &mut gpui::TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice_overlay(cx, "primary", actions);
        answer_initial_voice(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        let _opened = record_oauth_opens(&panel, cx);
        open_openrouter_dialog(
            &panel,
            cx,
            &calls,
            KeyPurpose::Transcription {
                destination: Destination::Cloud {
                    environment: "primary".to_owned(),
                    provider: CloudSpeechProvider::OpenRouter,
                    model: Some(voice::DEFAULT_OPENROUTER_MODEL.to_owned()),
                },
            },
        );
        start_openrouter(&panel, cx, &calls, false);
        click(cx, "settings-openrouter-check");
        let sent = effects(&calls);
        let pending = kind(&sent, "openrouter-sign-in-status");
        click(cx, "settings-openrouter-cancel");
        assert_eq!(
            cx.read(|cx| panel
                .read(cx)
                .voice_key_dialog
                .as_ref()
                .unwrap()
                .oauth
                .phase()),
            voice::OpenRouterPhase::Idle
        );
        reply(&panel, cx, pending.0, json!({"status": "signed-in"}));
        assert!(cx.read(|cx| panel.read(cx).voice_key_dialog.is_some()));
        assert!(matches!(
            cx.read(|cx| panel.read(cx).grants.destination.clone()),
            Some(Destination::Environment { .. })
        ));
        assert!(effects(&calls).is_empty());
    }

    #[gpui::test]
    fn openrouter_oauth_requires_write_access_and_rechecks_it_before_opening(
        cx: &mut gpui::TestAppContext,
    ) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) =
            open_voice_overlay_with(cx, "primary", actions, &["orchestration:operate"]);
        answer_initial_voice(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        let opened = record_oauth_opens(&panel, cx);
        open_openrouter_dialog(
            &panel,
            cx,
            &calls,
            KeyPurpose::Transcription {
                destination: Destination::Cloud {
                    environment: "primary".to_owned(),
                    provider: CloudSpeechProvider::OpenRouter,
                    model: Some(voice::DEFAULT_OPENROUTER_MODEL.to_owned()),
                },
            },
        );
        assert!(!painted(cx, "settings-openrouter-sign-in"));
        assert!(opened.borrow().is_empty());

        replace_permissions(
            &panel,
            cx,
            "primary",
            &["orchestration:operate", "settings:write"],
        );
        assert!(painted(cx, "settings-openrouter-sign-in"));
        click(cx, "settings-openrouter-sign-in");
        let sent = effects(&calls);
        let start = kind(&sent, "openrouter-sign-in-start");
        replace_permissions(&panel, cx, "primary", &["orchestration:operate"]);
        reply(
            &panel,
            cx,
            start.0,
            json!({
                "authorizationUrl": "https://openrouter.ai/auth?state=synthetic-state",
                "state": "synthetic-state",
                "pasteCode": false,
            }),
        );
        assert!(opened.borrow().is_empty());
        assert_eq!(
            cx.read(|cx| panel
                .read(cx)
                .voice_key_dialog
                .as_ref()
                .unwrap()
                .oauth
                .phase()),
            voice::OpenRouterPhase::Idle
        );
        assert!(cx.read(|cx| {
            panel
                .read(cx)
                .voice_key_dialog
                .as_ref()
                .unwrap()
                .oauth
                .error()
                .is_some()
        }));
    }

    #[gpui::test]
    fn read_aloud_provider_uses_the_shared_cloud_key(cx: &mut gpui::TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, "primary", actions);
        answer_initial_voice(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.voice_cloud_keys = Some((
                    "primary".to_owned(),
                    voice::CloudKeys {
                        openrouter: true,
                        ..voice::CloudKeys::default()
                    },
                ));
            })
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_voice_key_dialog(
                    KeyPurpose::ReadAloud {
                        environment: "primary".to_owned(),
                        provider: SpeechSynthesisProvider::OpenRouter,
                    },
                    window,
                    cx,
                )
            })
        });
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice_key_dialog.as_ref().unwrap().saved),
            Some(true)
        );
        save_key_dialog(&panel, cx);
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice.read_aloud.provider.clone()),
            "openrouter"
        );
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice.read_aloud.environment.clone()),
            Some("primary".to_owned())
        );
        let sent = effects(&calls);
        assert!(
            sent.iter()
                .any(|(_, payload)| payload["kind"] == "synthesis-catalog")
        );
    }

    #[gpui::test]
    fn read_aloud_model_voice_speed_environment_and_preview_persist(cx: &mut gpui::TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, "primary", actions);
        answer_initial_voice(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));

        click(cx, "settings-read-aloud-provider");
        click(cx, "settings-read-aloud-provider-2");
        let pending = effects(&calls);
        let catalog = kind(&pending, "synthesis-catalog");
        reply(
            &panel,
            cx,
            catalog.0,
            json!({
                "defaultModel": "model-a",
                "supportsModelSelection": true,
                "supportsVoiceSelection": true,
                "models": [
                    {"id": "model-a", "name": "Model A", "voices": ["voice-a"]},
                    {"id": "model-b", "name": "Model B", "voices": ["voice-a", "voice-b"]}
                ]
            }),
        );
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice.read_aloud.provider.clone()),
            "local"
        );
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice.read_aloud.environment.clone()),
            Some("primary".to_owned())
        );

        click(cx, "settings-read-aloud-model");
        click(cx, "settings-read-aloud-model-1");
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice.read_aloud.model.clone()),
            "model-b"
        );

        click(cx, "settings-read-aloud-voice");
        click(cx, "settings-read-aloud-voice-2");
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice.read_aloud.voice.clone()),
            "voice-b"
        );

        click(cx, "settings-read-aloud-speed");
        click(cx, "settings-read-aloud-speed-3");
        assert_eq!(cx.read(|cx| panel.read(cx).voice.read_aloud.speed), 1.5);
        let document: Value =
            serde_json::from_str(&cx.read(|cx| panel.read(cx).voice.to_json(None))).unwrap();
        assert_eq!(document["readAloud"]["environmentId"], "primary");
        assert_eq!(document["readAloud"]["model"], "model-b");
        assert_eq!(document["readAloud"]["voice"], "voice-b");
        assert_eq!(document["readAloud"]["speed"], 1.5);

        click(cx, "settings-read-aloud-preview");
        let pending = effects(&calls);
        let start = kind(&pending, "synthesis-start");
        assert_eq!(start.1["provider"], "local");
        assert_eq!(start.1["request"]["voice"], "voice-b");
        assert_eq!(start.1["request"]["speed"], 1.5);
        assert!(cx.read(|cx| panel.read(cx).voice_synthesis_loading));
        reply(&panel, cx, start.0, json!({}));
        assert!(!cx.read(|cx| panel.read(cx).voice_synthesis_loading));
        assert!(cx.read(|cx| panel.read(cx).voice_preview_error.is_some()));
    }

    #[gpui::test]
    fn openrouter_model_picker_filters_and_saves(cx: &mut gpui::TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, "primary", actions);
        answer_initial_voice(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.grants.destination = Some(Destination::Cloud {
                    environment: "primary".to_owned(),
                    provider: CloudSpeechProvider::OpenRouter,
                    model: Some("fixture/first".to_owned()),
                });
                panel.voice_cloud_models = vec![
                    voice::CloudModel {
                        id: "fixture/first".to_owned(),
                        name: "First model".to_owned(),
                    },
                    voice::CloudModel {
                        id: "fixture/second".to_owned(),
                        name: "Second model".to_owned(),
                    },
                ];
            })
        });
        assert!(painted(cx, "settings-openrouter-model"));
        click(cx, "settings-openrouter-model");
        let search = cx.read(|cx| panel.read(cx).voice_search.clone());
        set_text(cx, &search, "second");
        assert!(painted(cx, "settings-openrouter-model-0"));
        click(cx, "settings-openrouter-model-0");
        assert!(matches!(
            cx.read(|cx| panel.read(cx).grants.destination.clone()),
            Some(Destination::Cloud {
                model: Some(model),
                ..
            }) if model == "fixture/second"
        ));
    }

    #[gpui::test]
    fn cleanup_model_picker_writes_the_speech_selection(cx: &mut gpui::TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, "primary", actions);
        answer_initial_voice(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        let config = SourceControlConfig::from_config(&json!({"settings": {
            "textGenerationModelSelection": {"instanceId": "fixture-gen", "model": "model-a"},
            "speechPostProcessingModelSelection": {"instanceId": "fixture-gen", "model": "model-a"}
        }}));
        let instance = PickerInstance {
            instance_id: "fixture-gen".to_owned(),
            mark: Mark {
                driver: "openai".to_owned(),
                display_name: "Fixture Generator".to_owned(),
                badge: None,
            },
            name: "Fixture Generator".to_owned(),
            unavailable: None,
            models: ["model-a", "model-b"]
                .into_iter()
                .map(|slug| PickerModel {
                    slug: slug.to_owned(),
                    label: slug.to_owned(),
                    title: slug.to_owned(),
                    name: slug.to_owned(),
                    short_name: None,
                    sub_provider: None,
                    disabled_reason: None,
                    favorite: false,
                    legacy: false,
                    new: false,
                })
                .collect(),
            driver: "openai".to_owned(),
            text_only: true,
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.grants.cleanup = true;
                panel.set_data(config, crate::settings_devices::ProjectIds::new(), cx);
                panel.set_text_targets(vec![instance], cx);
            })
        });
        assert!(painted(cx, "settings-use-a-separate-cleanup-model"));
        assert!(painted(cx, "settings-model-pill-5"));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.chip_pick(Slot::Cleanup, "fixture-gen", "model-b", cx)
            })
        });
        let mut update = None;
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                call: Call::UpdateSettings,
                payload,
                ..
            } = action
            {
                update = Some(payload);
            }
        }
        let payload = update.expect("cleanup model write");
        assert_eq!(
            payload["patch"]["speechPostProcessingModelSelection"],
            json!({"instanceId": "fixture-gen", "model": "model-b"})
        );
        let selection = cx.read(|cx| {
            let panel = panel.read(cx);
            let ctx = panel.ctx(cx);
            panel.value(
                crate::settings_source_control::Field::SpeechCleanupModel,
                &ctx,
            )
        });
        assert_eq!(
            selection,
            json!({"instanceId": "fixture-gen", "model": "model-b"})
        );
    }

    #[gpui::test]
    fn leaving_voice_closes_key_dialog_and_preview_state(cx: &mut gpui::TestAppContext) {
        let (actions, _calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, "primary", actions);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.voice_synthesis_loading = true;
                panel.open_voice_key_dialog(
                    KeyPurpose::ReadAloud {
                        environment: "primary".to_owned(),
                        provider: SpeechSynthesisProvider::OpenRouter,
                    },
                    window,
                    cx,
                );
            })
        });
        assert!(cx.read(|cx| panel.read(cx).voice_key_dialog.is_some()));
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.set_voice_active(false)));
        assert!(cx.read(|cx| panel.read(cx).voice_key_dialog.is_none()));
        assert!(!cx.read(|cx| panel.read(cx).voice_synthesis_loading));
    }

    #[gpui::test]
    fn voice_settings_follow_a_runtime_language_switch(cx: &mut gpui::TestAppContext) {
        let _english = crate::localization::test_locale("en");
        let (actions, _calls) = async_channel::unbounded();
        let (panel, ref mut cx) = open_voice(cx, ENV_ID, actions);
        assert!(painted(cx, "voice-row-Microphone"));

        let _german = crate::localization::test_locale("de");
        cx.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
        assert!(painted(cx, "voice-row-Mikrofon"));
        assert!(painted(cx, "voice-section-Vorlesen"));
    }
}

/// An icon in the colour a button gives it (`--control-icon-color`): muted for outline and ghost.
fn glyph(icon: Icons, size: f32, color: Hsla) -> gpui::Div {
    div()
        .flex_shrink_0()
        .text_color(color)
        .child(Icon::new(icon).size(px(size)))
}
