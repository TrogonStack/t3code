//! The SnapShots tab: `SnapShotSettings` (SnapShotSettings.tsx) and its "Set up snapshots" dialog
//! (SnapShotSetupDialog.tsx, wizard.tsx, PermissionChecklist.tsx), macOS direct mode only.

use super::components::{
    HoverHandler, KeyHandler, SelectTrigger, Toggle, close_button, ghost_button, group, kbd,
    outline_button, popup_shell, primary_button, row_with_status, secondary_button, section,
    switch, tab_stop,
};
use super::keybindings_panel::capture;
use super::tokens::Tokens;
use super::*;
use crate::assets::{MAC_ACCESSIBILITY, MAC_SCREEN_RECORDING};
use crate::keybinding_rules::{command_label, is_mac, parse_shortcut};
use crate::keybindings::{Keybindings, Rule};
use crate::localization::settings_text as tr;
use crate::mac_permissions::{self, MacPermissions};
use crate::settings_snapshot::{
    self as snap, Requested, Shortcut, SnapShotSettings, Sound, SoundSelection, State, Step,
};
use gpui::{
    ClickEvent, FocusHandle, KeyDownEvent, Keystroke, Subscription, linear_color_stop,
    linear_gradient, rgb, svg,
};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::time::Duration;

/// `usePermissionStatus`' poll interval.
const POLL: Duration = Duration::from_millis(1500);
const SOUND_MENU: &str = "snap-shot-sound-menu";

type EffectFuture<T> = Pin<Box<dyn Future<Output = T> + 'static>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SetupOperation {
    Open,
    Permission,
    Enable,
    SaveShortcut,
    Finish,
    Close,
    RetryShortcut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PendingOperation {
    id: u64,
    operation: SetupOperation,
}

/// The native work setup waits on. Tests replace it with gated futures; production keeps the
/// permission and persistence work on the same paths the rest of the panel uses.
trait SnapShotEffects {
    fn load_settings(&mut self) -> SnapShotSettings;
    fn persist_settings(&mut self, settings: &SnapShotSettings);
    fn current_permissions(&mut self) -> Option<MacPermissions>;
    fn refresh_permissions(&mut self, cx: &mut App) -> EffectFuture<Option<MacPermissions>>;
    fn request_screen_recording(
        &mut self,
        cx: &mut App,
        open_settings_on_denial: bool,
    ) -> EffectFuture<Result<Option<MacPermissions>, String>>;
    fn open_accessibility(
        &mut self,
        cx: &mut App,
    ) -> EffectFuture<Result<Option<MacPermissions>, String>>;
    fn save_settings(&mut self, settings: SnapShotSettings) -> EffectFuture<Result<(), String>>;
}

struct SystemSnapShotEffects;

impl SnapShotEffects for SystemSnapShotEffects {
    fn load_settings(&mut self) -> SnapShotSettings {
        SnapShotSettings::load()
    }

    fn persist_settings(&mut self, settings: &SnapShotSettings) {
        settings.save();
    }

    fn current_permissions(&mut self) -> Option<MacPermissions> {
        mac_permissions::current()
    }

    fn refresh_permissions(&mut self, _: &mut App) -> EffectFuture<Option<MacPermissions>> {
        Box::pin(async move { mac_permissions::current() })
    }

    fn request_screen_recording(
        &mut self,
        cx: &mut App,
        open_settings_on_denial: bool,
    ) -> EffectFuture<Result<Option<MacPermissions>, String>> {
        if !mac_permissions::request_screen_recording() && open_settings_on_denial {
            cx.open_url(mac_permissions::SCREEN_RECORDING_URL);
        }
        let permissions = self.current_permissions();
        Box::pin(async move { Ok(permissions) })
    }

    fn open_accessibility(
        &mut self,
        cx: &mut App,
    ) -> EffectFuture<Result<Option<MacPermissions>, String>> {
        cx.open_url(mac_permissions::ACCESSIBILITY_URL);
        let permissions = self.current_permissions();
        Box::pin(async move { Ok(permissions) })
    }

    fn save_settings(&mut self, settings: SnapShotSettings) -> EffectFuture<Result<(), String>> {
        Box::pin(async move {
            settings.save();
            Ok(())
        })
    }
}

struct Wizard {
    step: Step,
    was_enabled: bool,
    error: Option<String>,
    advanced: bool,
}

pub struct SnapShotPanel {
    settings: SnapShotSettings,
    permissions: Option<MacPermissions>,
    effects: Box<dyn SnapShotEffects>,
    rules: Vec<Rule>,
    wide: bool,
    /// The recorded shortcut that is not saved yet (`candidate`).
    candidate: Option<Shortcut>,
    recording: bool,
    _keys: Option<Subscription>,
    menu: Option<usize>,
    sound_trigger: FocusHandle,
    wizard: Option<Wizard>,
    pending: Option<PendingOperation>,
    operation_seq: u64,
    setup_error: Option<String>,
    epoch: u64,
}

impl SnapShotPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::with_effects(Box::new(SystemSnapShotEffects), cx)
    }

    fn with_effects(mut effects: Box<dyn SnapShotEffects>, cx: &mut Context<Self>) -> Self {
        let settings = effects.load_settings();
        let permissions = effects.current_permissions();
        Self {
            settings,
            permissions,
            effects,
            rules: Vec::new(),
            wide: true,
            candidate: None,
            recording: false,
            _keys: None,
            menu: None,
            sound_trigger: cx.focus_handle().tab_stop(true),
            wizard: None,
            pending: None,
            operation_seq: 0,
            setup_error: None,
            epoch: 0,
        }
    }

    /// Re-reads the file and closes everything open, as the dialog does when it opens.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        self.operation_seq = self.operation_seq.wrapping_add(1);
        self.settings = self.effects.load_settings();
        self.permissions = self.effects.current_permissions();
        self.candidate = None;
        self.recording = false;
        self._keys = None;
        self.menu = None;
        self.wizard = None;
        self.setup_error = None;
        cx.notify();
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    pub fn set_keybindings(&mut self, keybindings: &Keybindings, cx: &mut Context<Self>) {
        if self.rules != keybindings.rules {
            self.rules = keybindings.rules.clone();
            cx.notify();
        }
    }

    /// Escape closes the innermost thing first; returns whether there was one.
    pub fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.recording {
            self.stop_recording(cx);
            return true;
        }
        if self.menu.take().is_some() {
            window.focus(&self.sound_trigger, cx);
            cx.notify();
            return true;
        }
        if self.wizard.is_some() {
            if self.pending.is_some() {
                return true;
            }
            self.close_setup(false, cx);
            return true;
        }
        false
    }

    fn state(&self) -> State {
        if self.wizard.is_some() && !self.settings.enabled {
            let mut settings = self.settings.clone();
            settings.enabled = true;
            return State::compute(&settings, self.permissions);
        }
        State::compute(&self.settings, self.permissions)
    }

    fn save(&mut self, change: impl FnOnce(&mut SnapShotSettings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        self.effects.persist_settings(&self.settings);
        self.setup_error = None;
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let permissions = self.effects.current_permissions();
        if permissions != self.permissions {
            self.permissions = permissions;
            cx.notify();
        }
    }

    fn is_pending(&self, id: u64) -> bool {
        self.pending.is_some_and(|pending| pending.id == id)
    }

    fn begin_operation(
        &mut self,
        operation: SetupOperation,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if self.pending.is_some() {
            return None;
        }
        self.operation_seq = self.operation_seq.wrapping_add(1);
        let id = self.operation_seq;
        self.pending = Some(PendingOperation { id, operation });
        self.setup_error = None;
        cx.notify();
        Some(id)
    }

    fn settle_operation(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.is_pending(id) {
            self.pending = None;
            cx.notify();
        }
    }

    fn fail_operation(&mut self, id: u64, error: String, cx: &mut Context<Self>) {
        if !self.is_pending(id) {
            return;
        }
        if let Some(wizard) = &mut self.wizard {
            wizard.error = Some(error);
        } else {
            self.setup_error = Some(error);
        }
        self.settle_operation(id, cx);
    }

    fn status_line(&self, state: &State) -> String {
        if self.pending.is_some() && self.wizard.is_none() {
            tr("Updating capture settings…")
        } else if let Some(error) = &self.setup_error {
            error.clone()
        } else {
            snap::status(Some(state), self.settings.enabled)
        }
    }

    fn wizard_busy_label(&self) -> &'static str {
        match self.pending.map(|pending| pending.operation) {
            Some(SetupOperation::SaveShortcut | SetupOperation::Finish) => "Saving…",
            _ => "Checking…",
        }
    }

    /// `SnapShotSetupDialog`'s macOS details: the setup failure, then the bridge's message.
    fn advanced_details(&self, step: Step) -> Vec<String> {
        let mut details = Vec::new();
        if let Some(error) = self.wizard.as_ref().and_then(|wizard| wizard.error.clone()) {
            details.push(error);
        }
        if step == Step::Access
            && let Some(message) = self.state().message
            && !details.contains(&message)
        {
            details.push(message);
        }
        details
    }

    fn await_permissions(
        &mut self,
        id: u64,
        cx: &mut Context<Self>,
        future: EffectFuture<Result<Option<MacPermissions>, String>>,
    ) {
        cx.spawn(async move |this, cx| {
            let result = future.await;
            let _ = this.update(cx, |this, cx| {
                if !this.is_pending(id) {
                    return;
                }
                match result {
                    Ok(permissions) => {
                        this.permissions = permissions;
                        this.settle_operation(id, cx);
                    }
                    Err(error) => this.fail_operation(id, error, cx),
                }
            });
        })
        .detach();
    }

    fn display_shortcut(&self) -> Shortcut {
        self.candidate
            .clone()
            .unwrap_or_else(|| self.settings.shortcut.clone())
    }

    fn shortcut_changed(&self) -> bool {
        self.candidate.as_ref().is_some_and(|candidate| {
            !snap::same_shortcut(candidate, &self.settings.shortcut, is_mac())
        })
    }

    fn conflict(&self) -> Option<String> {
        snap::keybinding_conflict(&self.display_shortcut(), &self.rules, is_mac())
            .map(command_label)
    }

    fn can_save_shortcut(&self) -> bool {
        self.shortcut_changed() && self.conflict().is_none()
    }

    /// `shortcutStatus`: recording, then a conflict, then the check result, then the bridge.
    fn shortcut_status(&self, state: &State) -> Option<String> {
        if self.recording {
            Some(tr("Press your shortcut. Esc cancels."))
        } else if let Some(command) = self.conflict() {
            Some(format!("T3 Code already uses this for \"{command}\"."))
        } else if self.shortcut_changed() {
            Some(tr("Ready to save."))
        } else {
            snap::shortcut_status(Some(state))
        }
    }

    fn start_recording(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if self.recording {
            self.stop_recording(cx);
            return;
        }
        let view = cx.weak_entity();
        self.recording = true;
        self._keys = Some(cx.intercept_keystrokes(move |event, _, cx| {
            let keystroke = event.keystroke.clone();
            let _ = view.update(cx, |this, cx| this.record(&keystroke, cx));
            cx.stop_propagation();
        }));
        cx.notify();
    }

    fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording {
            self.recording = false;
            self._keys = None;
            cx.notify();
        }
    }

    /// A global shortcut without a modifier would take that key from every app, so one is required.
    fn record(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if keystroke.key == "escape" {
            self.stop_recording(cx);
            return;
        }
        let m = keystroke.modifiers;
        if !(m.control || m.alt || m.shift || m.platform) {
            return;
        }
        let chord = capture(keystroke).and_then(|input| parse_shortcut(&input));
        if let Some(chord) = chord {
            self.candidate = Some(Shortcut::Chord(chord));
            self.stop_recording(cx);
        }
    }

    /// Both sides of one modifier: both Shift keys, or a pair of another modifier.
    fn record_pair(&mut self, cx: &mut Context<Self>) {
        if !self.recording || self.pending.is_some() {
            return;
        }
        if let Some(modifier) = crate::mac_keys::held_pair() {
            self.candidate = Some(match modifier {
                snap::Modifier::Shift => Shortcut::BothShift,
                modifier => Shortcut::Pair(modifier),
            });
            self.stop_recording(cx);
        }
    }

    fn cancel_shortcut(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.stop_recording(cx);
        self.candidate = None;
        cx.notify();
    }

    fn save_shortcut(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(candidate) = self.candidate.clone().filter(|_| self.can_save_shortcut()) else {
            return false;
        };
        let mut settings = self.settings.clone();
        settings.shortcut = candidate;
        let registered = State::compute(&settings, self.permissions).shortcut_registered;
        let Some(id) = self.begin_operation(SetupOperation::SaveShortcut, cx) else {
            return false;
        };
        let future = self.effects.save_settings(settings.clone());
        cx.spawn(async move |this, cx| {
            let result = future.await;
            let _ = this.update(cx, |this, cx| {
                if !this.is_pending(id) {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.settings = settings;
                        this.candidate = None;
                        this.settle_operation(id, cx);
                    }
                    Err(error) => this.fail_operation(id, error, cx),
                }
            });
        })
        .detach();
        registered
    }

    fn toggle_enabled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if self.settings.enabled {
            self.save(|settings| settings.enabled = false, cx);
        } else {
            self.open_setup(Requested::Step(Step::Access), window, cx);
        }
    }

    fn set_include_accessibility(&mut self, on: bool, cx: &mut Context<Self>) {
        if on && self.permissions.is_some_and(|p| !p.accessibility) {
            cx.open_url(mac_permissions::ACCESSIBILITY_URL);
        }
        self.save(|settings| settings.include_accessibility = on, cx);
    }

    fn pick_sound(
        &mut self,
        selection: SoundSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save(|settings| settings.select_sound(selection), cx);
        self.close_menu(window, cx);
    }

    fn open_setup(&mut self, requested: Requested, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.stop_recording(cx);
        let Some(id) = self.begin_operation(SetupOperation::Open, cx) else {
            return;
        };
        let future = self.effects.refresh_permissions(cx);
        cx.spawn_in(window, async move |this, cx| {
            let permissions = future.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.is_pending(id) {
                    return;
                }
                this.permissions = permissions;
                let step = snap::initial_step(&this.state(), requested);
                this.wizard = Some(Wizard {
                    step,
                    was_enabled: this.settings.enabled,
                    error: None,
                    advanced: false,
                });
                this.settle_operation(id, cx);
                this.poll(step, window, cx);
            });
        })
        .detach();
    }

    fn close_setup(&mut self, completed: bool, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let disable = self
            .wizard
            .as_ref()
            .is_some_and(|wizard| snap::should_disable_on_close(wizard.was_enabled, completed));
        if !disable {
            self.close_setup_now(completed, cx);
            return;
        }
        let Some(id) = self.begin_operation(SetupOperation::Close, cx) else {
            return;
        };
        let mut settings = self.settings.clone();
        settings.enabled = false;
        let future = self.effects.save_settings(settings.clone());
        cx.spawn(async move |this, cx| {
            let result = future.await;
            let _ = this.update(cx, |this, cx| {
                if !this.is_pending(id) {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.settings = settings;
                        this.settle_operation(id, cx);
                        this.close_setup_now(completed, cx);
                    }
                    Err(error) => this.fail_operation(id, error, cx),
                }
            });
        })
        .detach();
    }

    fn close_setup_now(&mut self, completed: bool, cx: &mut Context<Self>) {
        self.stop_recording(cx);
        self.epoch += 1;
        if let Some(wizard) = self.wizard.take()
            && snap::should_disable_on_close(wizard.was_enabled, completed)
        {
            self.settings.enabled = false;
        }
        cx.notify();
    }

    fn change_step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.stop_recording(cx);
        if let Some(wizard) = &mut self.wizard {
            wizard.step = step;
            wizard.error = None;
        }
        self.poll(step, window, cx);
        cx.notify();
    }

    /// Re-reads the permissions every 1.5s while the access step is showing.
    fn poll(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.epoch += 1;
        if step != Step::Access || self.permissions.is_none() {
            return;
        }
        let (epoch, view) = (self.epoch, cx.weak_entity());
        window
            .spawn(cx, async move |cx| {
                loop {
                    cx.background_executor().timer(POLL).await;
                    let live = cx
                        .update(|_, cx| {
                            view.update(cx, |this, cx| {
                                let live = this.epoch == epoch && this.wizard.is_some();
                                if live {
                                    this.refresh(cx);
                                }
                                live
                            })
                            .unwrap_or(false)
                        })
                        .unwrap_or(false);
                    if !live {
                        break;
                    }
                }
            })
            .detach();
    }

    fn allow_screen_recording(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.begin_operation(SetupOperation::Permission, cx) else {
            return;
        };
        let future = self.effects.request_screen_recording(cx, true);
        self.await_permissions(id, cx, future);
    }

    fn allow_accessibility(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.begin_operation(SetupOperation::Permission, cx) else {
            return;
        };
        let future = self.effects.open_accessibility(cx);
        self.await_permissions(id, cx, future);
    }

    fn retry_shortcut(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.begin_operation(SetupOperation::RetryShortcut, cx) else {
            return;
        };
        let future = self.effects.refresh_permissions(cx);
        cx.spawn(async move |this, cx| {
            let permissions = future.await;
            let _ = this.update(cx, |this, cx| {
                if !this.is_pending(id) {
                    return;
                }
                this.permissions = permissions;
                this.settle_operation(id, cx);
            });
        })
        .detach();
    }

    /// `enableForSetup`: re-read permissions and, when needed, make the native request.
    fn enable_for_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.begin_operation(SetupOperation::Enable, cx) else {
            return;
        };
        let refresh = self.effects.refresh_permissions(cx);
        cx.spawn_in(window, async move |this, cx| {
            let permissions = refresh.await;
            let request = this
                .update_in(cx, |this, window, cx| {
                    if !this.is_pending(id) {
                        return None;
                    }
                    this.permissions = permissions;
                    if this.permissions.is_some_and(|p| !p.screen_recording) {
                        Some(this.effects.request_screen_recording(cx, false))
                    } else {
                        this.settle_enable(id, window, cx);
                        None
                    }
                })
                .ok()
                .flatten();
            let Some(request) = request else {
                return;
            };
            let result = request.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.is_pending(id) {
                    return;
                }
                match result {
                    Ok(permissions) => {
                        this.permissions = permissions;
                        this.settle_enable(id, window, cx);
                    }
                    Err(error) => this.fail_operation(id, error, cx),
                }
            });
        })
        .detach();
    }

    fn settle_enable(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let ready = snap::access_ready(&self.state());
        if let Some(wizard) = &mut self.wizard {
            wizard.error = (!ready).then(|| "Capture access is not ready.".to_owned());
        }
        self.settle_operation(id, cx);
        if ready {
            self.change_step(Step::Shortcut, window, cx);
        } else {
            cx.notify();
        }
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.wizard.is_none() {
            return;
        }
        if self.shortcut_changed() && !self.can_save_shortcut() {
            if let Some(wizard) = &mut self.wizard {
                wizard.error = Some("Capture shortcut cannot be saved.".to_owned());
            }
            cx.notify();
            return;
        }
        let mut settings = self.settings.clone();
        settings.enabled = true;
        if let Some(candidate) = &self.candidate {
            settings.shortcut = candidate.clone();
        }
        let Some(id) = self.begin_operation(SetupOperation::Finish, cx) else {
            return;
        };
        let future = self.effects.save_settings(settings.clone());
        cx.spawn(async move |this, cx| {
            let result = future.await;
            let _ = this.update(cx, |this, cx| {
                if !this.is_pending(id) {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.settings = settings;
                        this.candidate = None;
                        this.settle_operation(id, cx);
                        this.close_setup_now(true, cx);
                    }
                    Err(error) => this.fail_operation(id, error, cx),
                }
            });
        })
        .detach();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(highlighted) = self.menu else {
            return;
        };
        let count = SoundSelection::ALL.len();
        match event.keystroke.key.as_str() {
            "down" => self.menu = Some((highlighted + 1) % count),
            "up" => self.menu = Some((highlighted + count - 1) % count),
            "home" => self.menu = Some(0),
            "end" => self.menu = Some(count - 1),
            "enter" | "space" => self.pick_sound(SoundSelection::ALL[highlighted], window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn open_sound_menu(&mut self, cx: &mut Context<Self>) {
        let selected = SoundSelection::ALL
            .iter()
            .position(|s| *s == self.settings.sound_selection())
            .unwrap_or(0);
        self.menu = Some(selected);
        cx.notify();
    }

    fn flag(
        &self,
        id: &'static str,
        checked: bool,
        enabled: bool,
        change: fn(&mut SnapShotSettings, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let toggle: Toggle = Rc::new(move |_, cx| {
            if enabled {
                view.update(cx, |this, cx| this.save(|s| change(s, !checked), cx))
            }
        });
        disabled_dim(enabled, switch(id, checked, toggle, window, cx))
    }

    /// `SnapShotShortcutKeys` in a `KbdGroup` (`gap-1`).
    fn keys(&self, shortcut: &Shortcut, cx: &App) -> AnyElement {
        h_flex()
            .gap_1()
            .children(
                snap::key_labels(shortcut, is_mac())
                    .into_iter()
                    .map(|label| kbd(label, cx)),
            )
            .into_any_element()
    }

    /// `useSnapShotShortcutRecorder`' button: `outline`, or `secondary` while recording.
    fn recorder(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = "snap-shot-recorder";
        let handle = tab_stop(&id.into(), window, cx);
        let enabled = self.pending.is_none();
        let content = if self.recording {
            div().child(tr("Press shortcut\u{2026}")).into_any_element()
        } else {
            self.keys(&self.display_shortcut(), cx)
        };
        let view = cx.entity();
        let button = if self.recording {
            secondary_button(id, cx)
        } else {
            outline_button(id, cx)
        };
        let button = button.track_focus(&handle).debug_selector(|| id.to_owned());
        let button = if enabled {
            button
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_recording(cx)))
                .on_modifiers_changed(cx.listener(|this, _, _, cx| this.record_pair(cx)))
                .on_key_down(move |event: &KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        view.update(cx, |this, cx| this.start_recording(cx));
                    }
                })
        } else {
            button
        };
        disabled_dim(enabled, button.child(content).into_any_element())
    }

    fn sound_label(&self, cx: &App) -> AnyElement {
        let muted = Tokens::of(cx).muted_foreground;
        match self.settings.sound_selection() {
            SoundSelection::Off => div().child(tr("Off")).into_any_element(),
            SoundSelection::Sound(Sound::SoftPop) => h_flex()
                .gap_1()
                .child("Whoosh")
                .child(
                    div()
                        .text_color(muted)
                        .child(format!("({})", tr("Default"))),
                )
                .into_any_element(),
            SoundSelection::Sound(Sound::CameraShutter) => {
                div().child(tr("Click")).into_any_element()
            }
        }
    }

    /// `Menu` with a `SelectButton` trigger and radio rows; the sound rows are
    /// `grid-cols-[1fr_auto]` with a play item.
    fn sound_select(&self, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let on_key: KeyHandler = {
            let view = view.clone();
            Rc::new(move |event, _, cx| {
                if matches!(
                    event.keystroke.key.as_str(),
                    "enter" | "space" | "down" | "up"
                ) {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| this.open_sound_menu(cx));
                }
            })
        };
        let trigger = SelectTrigger::new(
            "snap-shot-sound",
            "",
            0.,
            self.sound_trigger.clone(),
            on_key,
        )
        .auto_width()
        .content(self.sound_label(cx));
        let open = self.menu.is_some() && enabled;
        let highlighted = self.menu.unwrap_or(usize::MAX);
        let selected = self.settings.sound_selection();
        let on_hover: HoverHandler = {
            let view = view.clone();
            Rc::new(move |index, cx| {
                view.update(cx, |this, cx| {
                    if this.menu.is_some_and(|current| current != index) {
                        this.menu = Some(index);
                        cx.notify();
                    }
                })
            })
        };
        let popover = Popover::new(SOUND_MENU)
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change({
                let view = view.clone();
                move |opened, window, cx| {
                    view.update(cx, |this, cx| {
                        if *opened {
                            this.open_sound_menu(cx);
                        } else {
                            this.close_menu(window, cx);
                        }
                    })
                }
            })
            .trigger(trigger)
            .content(move |_, _, cx| {
                let theme = Tokens::of(cx);
                let (accent, accent_foreground, chosen, muted) = (
                    theme.accent,
                    theme.accent_foreground,
                    theme.foreground.opacity(0.08),
                    theme.muted_foreground,
                );
                let rows = SoundSelection::ALL
                    .iter()
                    .enumerate()
                    .map(|(index, option)| {
                        let (label, play): (AnyElement, Option<Sound>) = match option {
                            SoundSelection::Off => {
                                (div().child(tr("Off")).into_any_element(), None)
                            }
                            SoundSelection::Sound(Sound::SoftPop) => (
                                h_flex()
                                    .gap_1()
                                    .child("Whoosh")
                                    .child(
                                        div()
                                            .text_color(muted)
                                            .child(format!("({})", tr("Default"))),
                                    )
                                    .into_any_element(),
                                Some(Sound::SoftPop),
                            ),
                            SoundSelection::Sound(Sound::CameraShutter) => (
                                div().child(tr("Click")).into_any_element(),
                                Some(Sound::CameraShutter),
                            ),
                        };
                        let (pick, hover) = (view.clone(), on_hover.clone());
                        let option = *option;
                        let item = div()
                            .id((SOUND_MENU, index))
                            .flex_1()
                            .min_h(px(28.))
                            .flex()
                            .items_center()
                            .px_2()
                            .py_1()
                            .rounded(px(4.))
                            .text_sm()
                            .cursor_pointer()
                            .when(option == selected, |item| item.bg(chosen))
                            .when(index == highlighted, |item| {
                                item.bg(accent).text_color(accent_foreground)
                            })
                            .on_hover(move |entered, _, cx| {
                                if *entered {
                                    hover(index, cx);
                                }
                            })
                            .on_click(move |_, window, cx| {
                                pick.update(cx, |this, cx| this.pick_sound(option, window, cx))
                            })
                            .child(label);
                        h_flex()
                            .child(item)
                            .children(play.map(|sound| {
                                div()
                                    .id((SOUND_MENU, index + 10))
                                    .min_h(px(28.))
                                    .flex()
                                    .items_center()
                                    .px_2()
                                    .py_1()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .text_color(muted.opacity(0.8))
                                    .hover(move |style| style.bg(accent))
                                    .on_click(move |_, _, _| {
                                        crate::snapshot_sound::play(sound);
                                    })
                                    .child(Icon::new(Icons::Play).size(px(16.)))
                            }))
                            .into_any_element()
                    });
                popup_shell(160., cx).children(rows)
            });
        disabled_dim(enabled, popover.into_any_element())
    }

    /// The permission icons of Icons.tsx: a 32px tile on a vertical gradient with a 25% white
    /// border and `drop-shadow-sm`, holding a white glyph.
    fn mac_icon(top: u32, bottom: u32, glyph: &'static str) -> AnyElement {
        div()
            .size(px(32.))
            .flex_shrink_0()
            .rounded(px(7.))
            .border_1()
            .border_color(gpui::white().opacity(0.25))
            .bg(linear_gradient(
                180.,
                linear_color_stop(rgb(top), 0.),
                linear_color_stop(rgb(bottom), 1.),
            ))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::black().opacity(0.1),
                offset: gpui::point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(svg().path(glyph).size(px(30.)).text_color(gpui::white()))
            .into_any_element()
    }
}

/// `disabled:opacity-64`.
fn disabled_dim(enabled: bool, element: AnyElement) -> AnyElement {
    if enabled {
        element
    } else {
        div().opacity(0.64).child(element).into_any_element()
    }
}

impl Render for SnapShotPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state();
        let available = state.mode != snap::Mode::Unavailable;
        let wide = self.wide;
        let enabled = self.settings.enabled;
        let busy = self.pending.is_some();
        let view = cx.entity();

        let setup =
            (enabled && !snap::setup_complete(Some(&state), self.settings.include_accessibility))
                .then(|| {
                    let button = outline_button("snap-shot-setup", cx)
                        .child(snap::setup_button_label(Some(&state)))
                        .debug_selector(|| "snap-shot-setup".to_owned());
                    let button = if busy {
                        button
                    } else {
                        button.on_click(cx.listener(|this, _, window, cx| {
                            this.open_setup(Requested::Resume, window, cx)
                        }))
                    };
                    disabled_dim(!busy, button.into_any_element())
                });
        let toggle: Toggle = {
            let view = view.clone();
            Rc::new(move |window, cx| {
                if available && !busy {
                    view.update(cx, |this, cx| this.toggle_enabled(window, cx))
                }
            })
        };
        let checked = enabled;
        let main_switch = disabled_dim(
            available && !busy,
            switch("snap-shot-enabled", checked, toggle, window, cx),
        );
        let main_switch = div()
            .debug_selector(|| "snap-shot-enabled-switch".to_owned())
            .child(main_switch)
            .into_any_element();
        let main_row = row_with_status(
            tr("SnapShots"),
            snap::DESCRIPTION,
            Some(self.status_line(&state).into()),
            h_flex()
                .items_center()
                .gap_2()
                .children(setup)
                .child(main_switch)
                .into_any_element(),
            wide,
            cx,
        );
        let main_row = if busy && self.wizard.is_none() {
            main_row
                .debug_selector(|| "snap-shot-busy-status".to_owned())
                .into_any_element()
        } else {
            main_row.into_any_element()
        };
        let mut rows = vec![main_row];
        if enabled && available {
            let accessibility = {
                let view = view.clone();
                let on = self.settings.include_accessibility;
                let toggle: Toggle = Rc::new(move |_, cx| {
                    view.update(cx, |this, cx| this.set_include_accessibility(!on, cx))
                });
                switch("snap-shot-accessibility", on, toggle, window, cx)
            };
            let changed = self.shortcut_changed();
            let can_save = self.can_save_shortcut() && !busy;
            let shortcut_control = h_flex()
                .items_center()
                .gap_2()
                .child(self.recorder(window, cx))
                .when(changed, |controls| {
                    controls
                        .child(
                            primary_button("snap-shot-save-shortcut", can_save, true, cx)
                                .child(if busy { tr("Saving…") } else { tr("Save") })
                                .debug_selector(|| "snap-shot-save-shortcut".to_owned())
                                .when(can_save, |button| {
                                    button.on_click(cx.listener(|this, _, _, cx| {
                                        this.save_shortcut(cx);
                                    }))
                                }),
                        )
                        .child(disabled_dim(
                            !busy,
                            ghost_button("snap-shot-cancel-shortcut", true, cx)
                                .h(px(24.))
                                .px(px(7.))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .child(tr("Cancel"))
                                .debug_selector(|| "snap-shot-cancel-shortcut".to_owned())
                                .when(!busy, |button| {
                                    button.on_click(
                                        cx.listener(|this, _, _, cx| this.cancel_shortcut(cx)),
                                    )
                                })
                                .into_any_element(),
                        ))
                })
                .into_any_element();
            let sound = self.sound_select(available, cx);
            let flash = self.flag(
                "snap-shot-flash-switch",
                self.settings.flash,
                available,
                |s, on| s.flash = on,
                window,
                cx,
            );
            let animations = self.flag(
                "snap-shot-animations-switch",
                self.settings.animations,
                available,
                |s, on| s.animations = on,
                window,
                cx,
            );
            rows.extend([
                row_with_status(
                    tr("Include app text"),
                    tr("Include text and controls when the app makes them available."),
                    None,
                    accessibility,
                    wide,
                    cx,
                )
                .into_any_element(),
                row_with_status(
                    tr("Capture shortcut"),
                    tr("Capture the window you're using without switching apps."),
                    self.shortcut_status(&state).map(Into::into),
                    shortcut_control,
                    wide,
                    cx,
                )
                .into_any_element(),
                row_with_status(
                    tr("Capture sound"),
                    tr("Choose the sound played when capture starts."),
                    None,
                    sound,
                    wide,
                    cx,
                )
                .into_any_element(),
                row_with_status(
                    tr("Capture flash"),
                    tr("Show a gentle cue on the captured window."),
                    None,
                    flash,
                    wide,
                    cx,
                )
                .into_any_element(),
                row_with_status(
                    tr("Capture animations"),
                    tr("Animate captured windows into your draft."),
                    None,
                    animations,
                    wide,
                    cx,
                )
                .into_any_element(),
            ]);
        }
        v_flex()
            .w_full()
            .gap_8()
            .on_key_down(cx.listener(|this, event, window, cx| this.key_down(event, window, cx)))
            .child(section(tr("SnapShots"), group(rows, cx)))
    }
}

/// The setup dialog: `WizardPopup` (`max-w-xl`) with `WizardHeader`, `WizardPanel` and a bare
/// `WizardFooter`.
impl SnapShotPanel {
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let wizard = self.wizard.as_ref()?;
        let (step, was_enabled, failed, advanced) = (
            wizard.step,
            wizard.was_enabled,
            wizard.error.is_some(),
            wizard.advanced,
        );
        let busy = self.pending.is_some();
        let theme = Tokens::of(cx);
        let state = self.state();
        let include = self.settings.include_accessibility;
        let permissions_ready = snap::mac_permissions_ready(&state, include);
        let access_ready = snap::access_ready(&state);
        let changed = self.shortcut_changed();

        let (title, description) = match step {
            Step::Access if state.message.is_some() && self.permissions.is_none() => (
                "Let's try that again",
                "Couldn't check snapshots. Try again to continue.",
            ),
            Step::Access if permissions_ready => (
                "Allow snapshots",
                "Test a snapshot of the current window. If macOS asks to bypass its window picker, choose Allow. The test image is discarded.",
            ),
            Step::Access => ("Allow snapshots", "Allow each permission, then continue."),
            Step::Shortcut => (
                "Choose your shortcut",
                "Use both Shift keys, or record a different shortcut.",
            ),
        };

        let border = if theme.dark {
            gpui::white().opacity(0.08)
        } else {
            theme.foreground.opacity(0.1)
        };
        let ring = if theme.dark {
            gpui::white().opacity(0.05)
        } else {
            gpui::black().opacity(0.05)
        };
        let header = v_flex()
            .gap_2()
            .px_6()
            .pt_6()
            .pb_3()
            .child(
                div()
                    .text_xl()
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("Set up snapshots")),
            )
            .child(self.steps(step, cx));

        let mut body = v_flex().gap_4().text_sm().child(
            v_flex()
                .gap_2()
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(div().text_color(theme.muted_foreground).child(description)),
        );
        match step {
            Step::Access => {
                if let Some(permissions) = self.permissions {
                    body = body.child(self.checklist(permissions, include, cx));
                }
            }
            Step::Shortcut => {
                let retry = !changed
                    && !state.shortcut_registered
                    && !matches!(
                        self.settings.shortcut,
                        Shortcut::BothShift | Shortcut::Pair(_)
                    );
                body = body.child(
                    v_flex()
                        .gap_3()
                        .child(h_flex().child(self.recorder(window, cx)))
                        .children(self.shortcut_status(&state).map(|status| {
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(status)
                        }))
                        .children(retry.then(|| {
                            disabled_dim(
                                !busy,
                                ghost_button("snap-shot-retry", true, cx)
                                    .h(px(28.))
                                    .px(px(9.))
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(tr("Try again"))
                                    .debug_selector(|| "snap-shot-retry".to_owned())
                                    .when(!busy, |button| {
                                        button.on_click(
                                            cx.listener(|this, _, _, cx| this.retry_shortcut(cx)),
                                        )
                                    })
                                    .into_any_element(),
                            )
                        })),
                );
            }
        }
        if step == Step::Shortcut && !access_ready {
            body = body.child(
                div()
                    .text_color(theme.destructive)
                    .child(tr("Capture needs attention. Go back to check access.")),
            );
        }
        if failed {
            body = body.child(div().text_color(theme.destructive).child(tr(
                "Couldn't finish this step. Try again or check Advanced for help.",
            )));
        }
        let details = self.advanced_details(step);
        if !details.is_empty() {
            body = body.child(self.advanced(&details, advanced, cx));
        }
        let panel = div()
            .min_w_0()
            .px_6()
            .py_5()
            .border_1()
            .border_color(ring)
            .bg(if theme.dark {
                gpui::white().opacity(0.02)
            } else {
                theme.background.opacity(0.8)
            })
            .child(body);

        let footer = h_flex()
            .justify_end()
            .gap_2()
            .px_6()
            .py_4()
            .children((step == Step::Shortcut).then(|| {
                disabled_dim(
                    !busy,
                    wizard_ghost("snap-shot-back", cx)
                        .child(tr("Back"))
                        .debug_selector(|| "snap-shot-back".to_owned())
                        .when(!busy, |button| {
                            button.on_click(cx.listener(|this, _, window, cx| {
                                this.change_step(Step::Access, window, cx)
                            }))
                        })
                        .into_any_element(),
                )
            }))
            .child(disabled_dim(
                !busy,
                wizard_ghost("snap-shot-close-setup", cx)
                    .child(if was_enabled {
                        tr("Close")
                    } else {
                        crate::localization::key_or_text("4411516c61edff34", "Finish later")
                    })
                    .debug_selector(|| "snap-shot-close-setup".to_owned())
                    .when(!busy, |button| {
                        button.on_click(cx.listener(|this, _, _, cx| this.close_setup(false, cx)))
                    })
                    .into_any_element(),
            ))
            .child(match step {
                Step::Access => {
                    let enabled = permissions_ready && !busy;
                    primary_button("snap-shot-continue", enabled, false, cx)
                        .child(if busy {
                            self.wizard_busy_label()
                        } else {
                            "Test capture and continue"
                        })
                        .debug_selector(|| "snap-shot-continue".to_owned())
                        .when(enabled, |button| {
                            button.on_click(cx.listener(|this, _, window, cx| {
                                this.enable_for_setup(window, cx);
                            }))
                        })
                }
                Step::Shortcut => {
                    let ready = access_ready
                        && if changed {
                            self.can_save_shortcut()
                        } else {
                            snap::shortcut_ready(&state, changed)
                        };
                    let enabled = ready && !busy;
                    primary_button("snap-shot-done", enabled, false, cx)
                        .child(if busy {
                            self.wizard_busy_label()
                        } else if changed {
                            "Save and finish"
                        } else {
                            "Done"
                        })
                        .debug_selector(|| "snap-shot-done".to_owned())
                        .when(enabled, |button| {
                            button.on_click(cx.listener(|this, _, _, cx| this.finish(cx)))
                        })
                }
            });

        let dismiss = cx.entity();
        let close =
            close_button("snap-shot-close-x", cx).debug_selector(|| "snap-shot-close-x".to_owned());
        let close = if busy {
            disabled_dim(false, close.into_any_element())
        } else {
            close
                .on_click(cx.listener(|this, _, _, cx| this.close_setup(false, cx)))
                .into_any_element()
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("snap-shot-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(theme.backdrop())
                        .on_click(move |_, _, cx| {
                            dismiss.update(cx, |this, cx| this.close_setup(false, cx))
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_4()
                        .child(
                            v_flex()
                                .relative()
                                .occlude()
                                .w(px(576.))
                                .max_w_full()
                                .max_h_full()
                                .overflow_hidden()
                                .rounded(px(16.))
                                .border_1()
                                .border_color(border)
                                .bg(theme.background)
                                .text_color(theme.foreground)
                                .shadow(vec![gpui::BoxShadow {
                                    color: gpui::black().opacity(if theme.dark {
                                        0.9
                                    } else {
                                        0.65
                                    }),
                                    offset: gpui::point(px(0.), px(24.)),
                                    blur_radius: px(if theme.dark { 72. } else { 64. }),
                                    spread_radius: px(if theme.dark { -20. } else { -24. }),
                                    inset: false,
                                }])
                                .child(header)
                                .child(panel)
                                .child(footer)
                                .child(div().absolute().top(px(8.)).right(px(8.)).child(close)),
                        ),
                )
                .into_any_element(),
        )
    }

    /// `WizardSteps`: `rounded-xl p-1` on `background` (`white/4` dark) with a ring, one cell per
    /// step. Steps up to the current one are buttons.
    fn steps(&self, current: Step, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let busy = self.pending.is_some();
        let index_of = |step: Step| usize::from(step == Step::Shortcut);
        let current_index = index_of(current);
        let ring = if theme.dark {
            gpui::white().opacity(0.05)
        } else {
            gpui::black().opacity(0.05)
        };
        let faint = if theme.dark {
            gpui::white().opacity(0.1)
        } else {
            gpui::black().opacity(0.1)
        };
        let cells =
            [("Access", Step::Access), ("Shortcut", Step::Shortcut)].map(|(label, step)| {
                let index = index_of(step);
                let is_current = index == current_index;
                let done = index < current_index;
                let clickable = !busy && index <= current_index && !is_current;
                let card = theme.card;
                let (circle_bg, circle_text, circle_ring) = if done {
                    (theme.primary, gpui::white(), theme.primary)
                } else if is_current {
                    (
                        theme.primary.opacity(0.1),
                        theme.primary,
                        theme.primary.opacity(0.3),
                    )
                } else {
                    (
                        if theme.dark {
                            gpui::white().opacity(0.05)
                        } else {
                            card
                        },
                        theme.muted_foreground,
                        faint,
                    )
                };
                let circle = div()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .rounded_full()
                    .border_1()
                    .border_color(circle_ring)
                    .bg(circle_bg)
                    .text_color(circle_text)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(if done {
                        Icon::new(IconName::Check).size(px(16.)).into_any_element()
                    } else {
                        div().child((index + 1).to_string()).into_any_element()
                    });
                div()
                    .id(("snap-shot-step", index))
                    .debug_selector(move || format!("snap-shot-step-{index}"))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(10.))
                    .py_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if is_current {
                        ring
                    } else {
                        gpui::transparent_black()
                    })
                    .when(is_current, |cell| {
                        cell.bg(card).when(!theme.dark, |cell| {
                            cell.shadow(vec![gpui::BoxShadow {
                                color: gpui::black().opacity(0.05),
                                offset: gpui::point(px(0.), px(1.)),
                                blur_radius: px(2.),
                                spread_radius: px(0.),
                                inset: false,
                            }])
                        })
                    })
                    .when(clickable, |cell| {
                        cell.cursor_pointer()
                            .hover(move |style| style.bg(card))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.change_step(step, window, cx)
                            }))
                    })
                    .child(circle)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if is_current {
                                theme.foreground
                            } else {
                                theme.muted_foreground
                            })
                            .child(label),
                    )
            });
        h_flex()
            .gap_1()
            .p_1()
            .rounded(px(12.))
            .border_1()
            .border_color(ring)
            .bg(if theme.dark {
                gpui::white().opacity(0.04)
            } else {
                theme.background
            })
            .children(cells)
            .into_any_element()
    }

    /// `PermissionChecklist`: a `rounded-lg border px-3 py-2` row per permission.
    fn checklist(
        &self,
        permissions: MacPermissions,
        include: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let screen = self.permission(
            "snap-shot-allow-screen",
            Self::mac_icon(0xff6972, 0xff2938, MAC_SCREEN_RECORDING),
            "Screen Recording",
            "Capture the window you're using.",
            permissions.screen_recording,
            |this, cx| this.allow_screen_recording(cx),
            cx,
        );
        let accessibility = self.permission(
            "snap-shot-allow-accessibility",
            Self::mac_icon(0x48b6ff, 0x0085ff, MAC_ACCESSIBILITY),
            "Accessibility",
            if include {
                "Include text and controls from the captured app."
            } else {
                "Optional. Include text and controls from the captured app."
            },
            permissions.accessibility,
            |this, cx| this.allow_accessibility(cx),
            cx,
        );
        let _ = theme;
        v_flex()
            .gap_2()
            .child(screen)
            .child(accessibility)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn permission(
        &self,
        id: &'static str,
        icon: AnyElement,
        title: &'static str,
        description: &'static str,
        granted: bool,
        allow: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let status = if granted {
            h_flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(rgb(0x10b981))
                .child(Icon::new(Icons::CircleCheck).size(px(16.)))
                .child(tr("Allowed"))
                .into_any_element()
        } else {
            let enabled = self.pending.is_none();
            let button = outline_button(id, cx)
                .child(tr("Allow"))
                .debug_selector(|| id.to_owned());
            let button = if enabled {
                button.on_click(cx.listener(move |this, _, _, cx| allow(this, cx)))
            } else {
                button
            };
            disabled_dim(enabled, button.into_any_element())
        };
        h_flex()
            .items_center()
            .gap_3()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .px_3()
            .py_2()
            .child(icon)
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(div().font_weight(FontWeight::MEDIUM).child(title))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(description),
                    ),
            )
            .child(status)
            .into_any_element()
    }

    /// The `<details>` "Advanced" block.
    fn advanced(&self, details: &[String], open: bool, cx: &mut Context<Self>) -> AnyElement {
        let muted = Tokens::of(cx).muted_foreground;
        let summary = h_flex()
            .id("snap-shot-advanced")
            .debug_selector(|| "snap-shot-advanced".to_owned())
            .gap_1()
            .items_center()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(wizard) = &mut this.wizard {
                    wizard.advanced = !wizard.advanced;
                }
                cx.notify();
            }))
            .child(
                Icon::new(IconName::ChevronRight)
                    .size(px(12.))
                    .when(open, |icon| {
                        icon.rotate(gpui::radians(std::f32::consts::FRAC_PI_2))
                    }),
            )
            .child(tr("Advanced"));
        v_flex()
            .text_xs()
            .text_color(muted)
            .child(summary)
            .when(open, |block| {
                block.child(
                    v_flex()
                        .mt_3()
                        .gap_3()
                        .children(details.iter().enumerate().map(|(index, detail)| {
                            div()
                                .debug_selector(move || {
                                    format!("snap-shot-advanced-detail-{index}")
                                })
                                .child(detail.clone())
                        })),
                )
            })
            .into_any_element()
    }
}

/// `Button variant="ghost"` at the default size: `h-8 px-[11px] text-sm`.
fn wizard_ghost(id: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    ghost_button(id, true, cx)
        .h(px(32.))
        .px(px(11.))
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use std::cell::{Cell, RefCell};

    #[derive(Clone)]
    struct TestControls {
        settings: SnapShotSettings,
        permissions: Rc<Cell<Option<MacPermissions>>>,
        persisted: Rc<RefCell<Vec<SnapShotSettings>>>,
        refresh_calls: Rc<RefCell<Vec<async_channel::Sender<Option<MacPermissions>>>>>,
        permission_calls:
            Rc<RefCell<Vec<async_channel::Sender<Result<Option<MacPermissions>, String>>>>>,
        open_settings_on_denial: Rc<Cell<Option<bool>>>,
        save_calls: Rc<RefCell<Vec<async_channel::Sender<Result<(), String>>>>>,
    }

    impl TestControls {
        fn new(settings: SnapShotSettings, permissions: Option<MacPermissions>) -> Self {
            Self {
                settings,
                permissions: Rc::new(Cell::new(permissions)),
                persisted: Rc::new(RefCell::new(Vec::new())),
                refresh_calls: Rc::new(RefCell::new(Vec::new())),
                permission_calls: Rc::new(RefCell::new(Vec::new())),
                open_settings_on_denial: Rc::new(Cell::new(None)),
                save_calls: Rc::new(RefCell::new(Vec::new())),
            }
        }

        fn send_refresh(&self, permissions: Option<MacPermissions>) {
            self.refresh_calls
                .borrow_mut()
                .remove(0)
                .try_send(permissions)
                .unwrap();
        }

        fn send_permission(&self, result: Result<Option<MacPermissions>, String>) {
            self.permission_calls
                .borrow_mut()
                .remove(0)
                .try_send(result)
                .unwrap();
        }

        fn send_save(&self, result: Result<(), String>) {
            self.save_calls
                .borrow_mut()
                .remove(0)
                .try_send(result)
                .unwrap();
        }
    }

    struct TestEffects {
        controls: TestControls,
    }

    impl SnapShotEffects for TestEffects {
        fn load_settings(&mut self) -> SnapShotSettings {
            self.controls.settings.clone()
        }

        fn persist_settings(&mut self, settings: &SnapShotSettings) {
            self.controls.persisted.borrow_mut().push(settings.clone());
        }

        fn current_permissions(&mut self) -> Option<MacPermissions> {
            self.controls.permissions.get()
        }

        fn refresh_permissions(&mut self, _: &mut App) -> EffectFuture<Option<MacPermissions>> {
            let (sender, receiver) = async_channel::bounded(1);
            self.controls.refresh_calls.borrow_mut().push(sender);
            Box::pin(async move { receiver.recv().await.unwrap_or(None) })
        }

        fn request_screen_recording(
            &mut self,
            _: &mut App,
            open_settings_on_denial: bool,
        ) -> EffectFuture<Result<Option<MacPermissions>, String>> {
            self.controls
                .open_settings_on_denial
                .set(Some(open_settings_on_denial));
            let (sender, receiver) = async_channel::bounded(1);
            self.controls.permission_calls.borrow_mut().push(sender);
            Box::pin(async move {
                receiver
                    .recv()
                    .await
                    .unwrap_or_else(|_| Err("effect canceled".to_owned()))
            })
        }

        fn open_accessibility(
            &mut self,
            _: &mut App,
        ) -> EffectFuture<Result<Option<MacPermissions>, String>> {
            let (sender, receiver) = async_channel::bounded(1);
            self.controls.permission_calls.borrow_mut().push(sender);
            Box::pin(async move {
                receiver
                    .recv()
                    .await
                    .unwrap_or_else(|_| Err("effect canceled".to_owned()))
            })
        }

        fn save_settings(
            &mut self,
            settings: SnapShotSettings,
        ) -> EffectFuture<Result<(), String>> {
            let (sender, receiver) = async_channel::bounded(1);
            self.controls.save_calls.borrow_mut().push(sender);
            let persisted = self.controls.persisted.clone();
            Box::pin(async move {
                let result = receiver
                    .recv()
                    .await
                    .unwrap_or_else(|_| Err("effect canceled".to_owned()));
                if result.is_ok() {
                    persisted.borrow_mut().push(settings);
                }
                result
            })
        }
    }

    struct Host {
        panel: Entity<SnapShotPanel>,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div()
                .relative()
                .w(px(900.))
                .h(px(700.))
                .child(self.panel.clone())
                .children(overlay)
        }
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked_with_frame();
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, Modifiers::default());
        cx.run_until_parked_with_frame();
        draw(cx);
    }

    fn open(
        cx: &mut TestAppContext,
        settings: SnapShotSettings,
        permissions: Option<MacPermissions>,
    ) -> (Entity<SnapShotPanel>, TestControls, VisualTestContext) {
        cx.update(gpui_component::init);
        let controls = TestControls::new(settings, permissions);
        let effects = TestEffects {
            controls: controls.clone(),
        };
        let (host, mut cx) = cx.add_window_view(|_, cx| {
            let panel = cx.new(|cx| SnapShotPanel::with_effects(Box::new(effects), cx));
            Host { panel }
        });
        let panel = cx.update(|_, cx| host.read(cx).panel.clone());
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        draw(&mut cx);
        (panel, controls, cx)
    }

    fn pending(
        cx: &mut VisualTestContext,
        panel: &Entity<SnapShotPanel>,
    ) -> Option<PendingOperation> {
        cx.update(|_, cx| panel.read(cx).pending)
    }

    fn status(cx: &mut VisualTestContext, panel: &Entity<SnapShotPanel>) -> String {
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            let state = panel.state();
            panel.status_line(&state)
        })
    }

    fn details(
        cx: &mut VisualTestContext,
        panel: &Entity<SnapShotPanel>,
        step: Step,
    ) -> Vec<String> {
        cx.update(|_, cx| panel.read(cx).advanced_details(step))
    }

    #[gpui::test]
    fn advanced_shows_and_toggles_the_macos_permission_detail(cx: &mut TestAppContext) {
        let permissions = Some(MacPermissions::default());
        let (panel, controls, ref mut cx) = open(cx, SnapShotSettings::default(), permissions);

        click(cx, "snap-shot-enabled-switch");
        assert_eq!(
            pending(cx, &panel).map(|pending| pending.operation),
            Some(SetupOperation::Open)
        );
        controls.send_refresh(permissions);
        draw(cx);

        let expected = snap::mac_permission_message(MacPermissions::default(), true)
            .expect("missing permissions have macOS detail")
            .to_owned();
        assert_eq!(details(cx, &panel, Step::Access), [expected.clone()]);
        assert!(cx.debug_bounds("snap-shot-advanced").is_some());
        assert!(cx.debug_bounds("snap-shot-advanced-detail-0").is_none());

        click(cx, "snap-shot-advanced");
        assert!(cx.debug_bounds("snap-shot-advanced-detail-0").is_some());
        click(cx, "snap-shot-advanced");
        assert!(cx.debug_bounds("snap-shot-advanced-detail-0").is_none());

        click(cx, "snap-shot-advanced");
        click(cx, "snap-shot-allow-screen");
        assert_eq!(
            pending(cx, &panel).map(|pending| pending.operation),
            Some(SetupOperation::Permission)
        );
        controls.send_permission(Err("Screen Recording request failed.".to_owned()));
        draw(cx);
        assert_eq!(
            details(cx, &panel, Step::Access),
            ["Screen Recording request failed.".to_owned(), expected]
        );
        assert!(cx.debug_bounds("snap-shot-advanced-detail-1").is_some());
        click(cx, "snap-shot-advanced");
        assert!(cx.debug_bounds("snap-shot-advanced-detail-0").is_none());
    }

    #[gpui::test]
    fn opening_setup_is_busy_until_the_permission_read_settles(cx: &mut TestAppContext) {
        let permissions = Some(MacPermissions::default());
        let settings = SnapShotSettings {
            enabled: true,
            ..SnapShotSettings::default()
        };
        let (panel, controls, ref mut cx) = open(cx, settings, permissions);

        click(cx, "snap-shot-setup");
        assert_eq!(
            pending(cx, &panel).map(|pending| pending.operation),
            Some(SetupOperation::Open)
        );
        assert_eq!(status(cx, &panel), "Updating capture settings…");
        assert!(cx.debug_bounds("snap-shot-busy-status").is_some());
        assert_eq!(controls.refresh_calls.borrow().len(), 1);

        click(cx, "snap-shot-setup");
        click(cx, "snap-shot-enabled-switch");
        assert_eq!(controls.refresh_calls.borrow().len(), 1);
        assert_eq!(controls.persisted.borrow().len(), 0);
        assert!(cx.update(|_, cx| panel.read(cx).settings.enabled));

        controls.send_refresh(permissions);
        draw(cx);
        assert_eq!(pending(cx, &panel), None);
        assert!(cx.debug_bounds("snap-shot-busy-status").is_none());
        assert!(cx.update(|_, cx| panel.read(cx).wizard.is_some()));
    }

    #[gpui::test]
    fn setup_actions_stay_busy_until_each_effect_settles(cx: &mut TestAppContext) {
        let permissions = Some(MacPermissions {
            screen_recording: false,
            accessibility: true,
        });
        let (panel, controls, ref mut cx) = open(cx, SnapShotSettings::default(), permissions);
        click(cx, "snap-shot-enabled-switch");
        controls.send_refresh(permissions);
        draw(cx);

        click(cx, "snap-shot-allow-screen");
        assert_eq!(controls.open_settings_on_denial.get(), Some(true));
        assert_eq!(
            pending(cx, &panel).map(|pending| pending.operation),
            Some(SetupOperation::Permission)
        );
        assert_eq!(controls.permission_calls.borrow().len(), 1);
        click(cx, "snap-shot-allow-screen");
        assert_eq!(controls.permission_calls.borrow().len(), 1);

        let all = MacPermissions {
            screen_recording: true,
            accessibility: true,
        };
        controls.send_permission(Ok(Some(all)));
        draw(cx);
        assert_eq!(pending(cx, &panel), None);

        click(cx, "snap-shot-continue");
        assert_eq!(
            pending(cx, &panel).map(|pending| pending.operation),
            Some(SetupOperation::Enable)
        );
        assert_eq!(controls.refresh_calls.borrow().len(), 1);
        click(cx, "snap-shot-continue");
        assert_eq!(controls.refresh_calls.borrow().len(), 1);
        controls.send_refresh(permissions);
        draw(cx);
        assert_eq!(controls.open_settings_on_denial.get(), Some(false));
        controls.send_permission(Ok(permissions));
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).wizard.as_ref().map(|wizard| wizard.step)),
            Some(Step::Access)
        );

        click(cx, "snap-shot-allow-screen");
        controls.send_permission(Ok(Some(all)));
        draw(cx);
        click(cx, "snap-shot-continue");
        controls.send_refresh(Some(all));
        draw(cx);
        assert_eq!(pending(cx, &panel), None);
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).wizard.as_ref().map(|wizard| wizard.step)),
            Some(Step::Shortcut)
        );

        click(cx, "snap-shot-done");
        assert_eq!(
            pending(cx, &panel).map(|pending| pending.operation),
            Some(SetupOperation::Finish)
        );
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).wizard_busy_label()),
            "Saving…"
        );
        assert_eq!(controls.save_calls.borrow().len(), 1);
        click(cx, "snap-shot-done");
        assert_eq!(controls.save_calls.borrow().len(), 1);

        controls.send_save(Ok(()));
        draw(cx);
        assert_eq!(pending(cx, &panel), None);
        assert!(cx.update(|_, cx| panel.read(cx).wizard.is_none()));
        assert!(cx.update(|_, cx| panel.read(cx).settings.enabled));
        assert!(
            controls
                .persisted
                .borrow()
                .last()
                .is_some_and(|settings| settings.enabled)
        );
    }
}
