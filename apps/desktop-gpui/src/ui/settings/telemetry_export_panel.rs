//! Settings > Maintenance > Diagnostics > OpenTelemetry export.
//!
//! `TelemetryExportSettings.tsx` is the behavior reference. This panel reads the selected
//! environment's `server.getConfig`, tests endpoints through `server.checkOtlpEndpoint`, and
//! writes only changed endpoint keys through `server.updateSettings`.

use super::components::{group, note_row, section};
use super::devices_panel::widgets::{self, Variant};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::localization::settings_text as tr;
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::settings_labs::{Scope, resolve};
use crate::settings_telemetry_export as telemetry;
use crate::settings_telemetry_export::{
    CheckResult, EndpointCheck, EndpointValues, OtlpSignal, RunningTelemetry, StatusTone,
    TelemetryExportForm,
};
use crate::status::CallEvent;
use gpui::{Entity, Subscription};
use gpui_component::input::{InputEvent, InputState};
use serde_json::json;
use std::collections::HashMap;

#[derive(Clone, Debug)]
struct ConfigRequest {
    token: u64,
    environment: String,
    generation: u64,
}

#[derive(Clone, Debug)]
struct PendingCheck {
    environment: String,
    generation: u64,
    signal: OtlpSignal,
    attempt: EndpointCheck,
}

#[derive(Clone, Debug)]
struct PendingWrite {
    token: u64,
    environment: String,
    generation: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Access {
    known: bool,
    connected: bool,
    diagnostics_read: bool,
    settings_read: bool,
    settings_write: bool,
}

pub(super) struct TelemetryExportPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    active: bool,
    environment: Option<String>,
    generation: u64,
    access: Access,
    config: Option<RunningTelemetry>,
    config_request: Option<ConfigRequest>,
    config_attempted: bool,
    config_error: Option<String>,
    form: TelemetryExportForm,
    auto_checks_started: bool,
    pending_checks: HashMap<u64, PendingCheck>,
    pending_write: Option<PendingWrite>,
    inputs: [Entity<InputState>; 3],
    shown: [Option<String>; 3],
    _subscriptions: Vec<Subscription>,
}

impl TelemetryExportPanel {
    pub fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observed = cx.observe(&scope, |this, _, cx| {
            this.sync(cx);
            if this.active {
                cx.notify();
            }
        });
        let inputs = std::array::from_fn(|index| {
            let signal = OtlpSignal::ALL[index];
            cx.new(|cx| InputState::new(window, cx).placeholder(signal.placeholder()))
        });
        let mut subscriptions = vec![observed];
        subscriptions.extend(OtlpSignal::ALL.into_iter().map(|signal| {
            cx.subscribe_in(
                &inputs[signal.index()],
                window,
                move |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.input_changed(signal, window, cx);
                    }
                },
            )
        }));
        Self {
            actions,
            scope,
            active: false,
            environment: None,
            generation: 0,
            access: Access::default(),
            config: None,
            config_request: None,
            config_attempted: false,
            config_error: None,
            form: TelemetryExportForm::default(),
            auto_checks_started: false,
            pending_checks: HashMap::new(),
            pending_write: None,
            inputs,
            shown: std::array::from_fn(|_| None),
            _subscriptions: subscriptions,
        }
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.sync(cx);
        } else {
            self.config = None;
            self.config_request = None;
            self.config_attempted = false;
            self.config_error = None;
            self.pending_checks.clear();
            self.pending_write = None;
            self.auto_checks_started = false;
            self.form = TelemetryExportForm::default();
        }
        cx.notify();
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if self
            .config_request
            .as_ref()
            .is_some_and(|request| request.token == token)
        {
            let request = self.config_request.take().expect("request checked above");
            let access = self.access_for(Some(&request.environment), cx);
            if !self.request_is_current(&request.environment, request.generation, cx)
                || !access.connected
                || !access.diagnostics_read
                || !access.settings_read
            {
                return;
            }
            match event {
                CallEvent::Done(config) => {
                    self.config = Some(RunningTelemetry::from_config(&config));
                    self.form = TelemetryExportForm::new(EndpointValues::from_config(&config));
                    self.shown = std::array::from_fn(|_| None);
                    self.auto_checks_started = false;
                    self.config_error = None;
                }
                CallEvent::Failed(message) => {
                    self.config_error = Some(if message.is_empty() {
                        "The telemetry export settings could not be loaded.".to_owned()
                    } else {
                        message
                    });
                }
                CallEvent::Progress(_) => {}
            }
            if self.config.is_some() {
                self.sync(cx);
            }
            cx.notify();
            return;
        }
        if let Some(pending) = self.pending_checks.remove(&token) {
            let access = self.access_for(Some(&pending.environment), cx);
            if !self.request_is_current(&pending.environment, pending.generation, cx)
                || !access.connected
                || !access.settings_write
            {
                return;
            }
            match event {
                CallEvent::Done(value) => match CheckResult::decode(&value) {
                    Some(result) => {
                        self.form
                            .finish_check(pending.signal, &pending.attempt, result);
                    }
                    None => {
                        self.form.fail_check(pending.signal, &pending.attempt);
                    }
                },
                CallEvent::Failed(_) => {
                    self.form.fail_check(pending.signal, &pending.attempt);
                }
                CallEvent::Progress(_) => {}
            }
            cx.notify();
            return;
        }
        if self
            .pending_write
            .as_ref()
            .is_some_and(|pending| pending.token == token)
        {
            let pending = self.pending_write.take().expect("write checked above");
            let access = self.access_for(Some(&pending.environment), cx);
            if !self.request_is_current(&pending.environment, pending.generation, cx)
                || !access.connected
                || !access.settings_write
            {
                self.form.saving = false;
                return;
            }
            match event {
                CallEvent::Done(settings) => {
                    if !self.form.apply_save(&settings) {
                        self.form.saving = false;
                        self.form.message = None;
                        self.form.error = Some(
                            "The telemetry export settings response could not be read.".to_owned(),
                        );
                    }
                }
                CallEvent::Failed(message) => {
                    self.form.saving = false;
                    self.form.message = None;
                    self.form.error = Some(if message.is_empty() {
                        "The telemetry export settings could not be saved.".to_owned()
                    } else {
                        message
                    });
                }
                CallEvent::Progress(_) => {}
            }
            cx.notify();
        }
    }

    fn input_changed(&mut self, signal: OtlpSignal, _window: &mut Window, cx: &mut Context<Self>) {
        let value = self.inputs[signal.index()].read(cx).value().to_string();
        self.shown[signal.index()] = Some(value.clone());
        self.form.set_value(signal, value);
        cx.notify();
    }

    fn sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn target_environment(&self, cx: &App) -> Option<String> {
        let data = self.scope.read(cx).data();
        let ids = match resolve(self.scope.read(cx).search(), data) {
            Scope::Unavailable(_) => Vec::new(),
            Scope::Environment(id) => return Some(id),
            Scope::Project(ids) => ids,
            Scope::All => data
                .environments
                .iter()
                .map(|environment| environment.id.clone())
                .collect(),
        };
        let connected: Vec<String> = ids
            .into_iter()
            .filter(|id| {
                data.environments
                    .iter()
                    .any(|environment| &environment.id == id && environment.connected)
            })
            .collect();
        connected
            .iter()
            .find(|id| id.as_str() == "primary")
            .cloned()
            .or_else(|| connected.first().cloned())
    }

    fn access_for(&self, environment: Option<&str>, cx: &App) -> Access {
        let Some(environment) = environment else {
            return Access::default();
        };
        let Some(environment) = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
        else {
            return Access::default();
        };
        let known = matches!(environment.permission, PermissionState::Known(_));
        Access {
            known,
            connected: environment.connected,
            diagnostics_read: known
                && environment
                    .permission
                    .grants(ScopeRequirement::DiagnosticsRead),
            settings_read: known
                && environment
                    .permission
                    .grants(ScopeRequirement::OrchestrationRead),
            settings_write: known
                && environment
                    .permission
                    .grants(ScopeRequirement::SettingsWrite),
        }
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let target = self.target_environment(cx);
        let next_access = self.access_for(target.as_deref(), cx);
        if target != self.environment {
            self.environment = target;
            self.generation = self.generation.wrapping_add(1);
            self.config = None;
            self.config_request = None;
            self.config_attempted = false;
            self.config_error = None;
            self.form = TelemetryExportForm::default();
            self.pending_checks.clear();
            self.pending_write = None;
            self.auto_checks_started = false;
            self.shown = std::array::from_fn(|_| None);
        } else if next_access != self.access {
            let read_changed = next_access.connected != self.access.connected
                || next_access.diagnostics_read != self.access.diagnostics_read
                || next_access.settings_read != self.access.settings_read;
            if read_changed {
                self.generation = self.generation.wrapping_add(1);
                self.config_request = None;
                self.pending_checks.clear();
                self.pending_write = None;
                self.form.saving = false;
                self.form.clear_checks();
            }
            if next_access.settings_write != self.access.settings_write {
                self.pending_checks.clear();
                self.pending_write = None;
                self.form.saving = false;
                self.form.clear_checks();
            }
            if !next_access.connected || !next_access.diagnostics_read {
                self.config = None;
                self.config_error = None;
                self.config_attempted = false;
            } else if !next_access.settings_read {
                self.config = None;
                self.config_error = None;
                self.config_attempted = false;
                self.form = TelemetryExportForm::default();
            } else if !self.access.settings_read {
                self.config_attempted = false;
            }
        }
        self.access = next_access;
        if !self.active {
            return;
        }
        if self.access.connected
            && self.access.diagnostics_read
            && self.access.settings_read
            && self.config.is_none()
            && !self.config_attempted
        {
            self.start_config_request(cx);
        }
        if !self.can_check() {
            self.auto_checks_started = false;
        } else if self.config.is_some() && !self.auto_checks_started {
            self.auto_checks_started = true;
            self.start_pending_checks(cx);
        }
    }

    fn start_config_request(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.environment.clone() else {
            return;
        };
        let Some(sender) = self.sender(&environment) else {
            self.config_attempted = true;
            self.config_error = Some(tr("This environment is not connected."));
            return;
        };
        let token = telemetry::next_token();
        let action = Action::Call {
            token,
            call: Call::GetConfig,
            payload: json!({}),
        };
        self.config_attempted = true;
        if sender.try_send(action).is_ok() {
            self.config_request = Some(ConfigRequest {
                token,
                environment,
                generation: self.generation,
            });
            self.config_error = None;
        } else {
            self.config_error =
                Some("The telemetry export settings could not be requested.".to_owned());
        }
        cx.notify();
    }

    fn request_is_current(&self, environment: &str, generation: u64, cx: &App) -> bool {
        self.active
            && self.environment.as_deref() == Some(environment)
            && self.generation == generation
            && self.target_environment(cx).as_deref() == Some(environment)
    }

    fn refresh_draft_from_inputs(&mut self, cx: &App) {
        if !self.can_edit() {
            return;
        }
        for signal in OtlpSignal::ALL {
            if self.shown[signal.index()].is_none() {
                continue;
            }
            let value = self.inputs[signal.index()].read(cx).value().to_string();
            self.form.set_value(signal, value);
        }
    }

    fn can_edit(&self) -> bool {
        self.access.connected && self.access.settings_write && self.config.is_some()
    }

    fn can_check(&self) -> bool {
        self.can_edit()
            && self
                .config
                .as_ref()
                .is_some_and(|config| config.endpoint_check)
    }

    fn start_check(&mut self, signal: OtlpSignal, cx: &mut Context<Self>) {
        if !self.can_check() || self.form.saving {
            return;
        }
        let Some(running) = self.config.as_ref() else {
            return;
        };
        let url = self.form.test_url(running, signal);
        if !telemetry::is_http_url(&url) {
            return;
        }
        if self
            .form
            .check(signal)
            .is_some_and(|check| check.url == url && check.result.is_none())
        {
            return;
        }
        let Some(environment) = self.environment.clone() else {
            return;
        };
        let Some(sender) = self.sender(&environment) else {
            return;
        };
        let attempt = self.form.start_check(signal, url.clone());
        let token = telemetry::next_token();
        let action = Action::Call {
            token,
            call: Call::CheckOtlpEndpoint,
            payload: json!({"signal": signal.wire(), "url": url}),
        };
        if sender.try_send(action).is_ok() {
            self.pending_checks.insert(
                token,
                PendingCheck {
                    environment,
                    generation: self.generation,
                    signal,
                    attempt,
                },
            );
        } else {
            self.form.fail_check(signal, &attempt);
            self.form.error = Some("The endpoint check could not be started.".to_owned());
        }
        cx.notify();
    }

    fn start_pending_checks(&mut self, cx: &mut Context<Self>) {
        let Some(running) = self.config.clone() else {
            return;
        };
        for signal in OtlpSignal::ALL {
            if self.form.check(signal).is_some() {
                continue;
            }
            let url = running
                .override_for(signal)
                .map(|override_| override_.url)
                .unwrap_or_else(|| self.form.saved().get(signal).to_owned());
            if telemetry::is_http_url(&url) {
                self.start_check(signal, cx);
            }
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.refresh_draft_from_inputs(cx);
        if !self.can_edit() || self.form.saving || !self.form.changed() {
            return;
        }
        let Some(environment) = self.environment.clone() else {
            return;
        };
        let Some(sender) = self.sender(&environment) else {
            return;
        };
        let patch = self.form.patch();
        let token = telemetry::next_token();
        let action = Action::Call {
            token,
            call: Call::UpdateSettings,
            payload: patch,
        };
        self.form.saving = true;
        self.form.message = None;
        self.form.error = None;
        if sender.try_send(action).is_ok() {
            self.pending_write = Some(PendingWrite {
                token,
                environment,
                generation: self.generation,
            });
        } else {
            self.form.saving = false;
            self.form.error = Some("The telemetry export settings could not be saved.".to_owned());
        }
        cx.notify();
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        self.refresh_draft_from_inputs(cx);
        if !self.can_edit() || self.form.saving {
            return;
        }
        self.form.discard();
        let Some(running) = self.config.clone() else {
            cx.notify();
            return;
        };
        if self.can_check() {
            for signal in OtlpSignal::ALL {
                if running.override_for(signal).is_some() {
                    continue;
                }
                let url = self.form.test_url(&running, signal);
                if telemetry::is_http_url(&url) {
                    self.start_check(signal, cx);
                }
            }
        }
        cx.notify();
    }

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.config.is_none() {
            return;
        }
        let values = self.form.values();
        for signal in OtlpSignal::ALL {
            let want = values.get(signal);
            let input = &self.inputs[signal.index()];
            let focused = input.read(cx).focus_handle(cx).contains_focused(window, cx);
            if self.shown[signal.index()].as_deref() != Some(want) && !focused {
                input.update(cx, |input, cx| input.set_value(want.to_owned(), window, cx));
                self.shown[signal.index()] = Some(want.to_owned());
            }
        }
    }

    fn status_dot(tone: StatusTone, theme: &Tokens) -> gpui::Div {
        let color = match tone {
            StatusTone::Muted => theme.muted_foreground.opacity(0.4),
            StatusTone::Warning => widgets::warning(theme),
            StatusTone::Success => gpui::rgb(0x22c55e).into(),
            StatusTone::Destructive => theme.destructive,
        };
        div().size(px(6.)).rounded_full().bg(color)
    }

    fn endpoint_row(
        &mut self,
        signal: OtlpSignal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let can_edit = self.can_edit();
        let can_check = self.can_check();
        let running = self.config.clone().unwrap_or_default();
        let url = self.form.test_url(&running, signal);
        let status = self.form.status(&running, signal, can_check);
        let disabled = !can_edit || self.form.saving;
        let input_id = format!("telemetry-{}-input", signal.wire());
        let test_id = format!("telemetry-{}-test", signal.wire());
        let status_id = format!("telemetry-{}-status", signal.wire());
        let test_enabled = can_check
            && telemetry::is_http_url(&url)
            && !self
                .form
                .check(signal)
                .is_some_and(|check| check.url == url && check.result.is_none())
            && !self.form.saving;
        let view = cx.entity();
        let input = div()
            .id(input_id.clone())
            .debug_selector(move || input_id.clone())
            .flex_1()
            .min_w_0()
            .child(widgets::field(
                &self.inputs[signal.index()],
                disabled,
                window,
                cx,
            ));
        let mut input_row = h_flex().w_full().items_center().gap_2().child(input);
        if can_check {
            let test = widgets::button(test_id.clone(), Variant::Outline, test_enabled, cx)
                .child(tr("Test"))
                .debug_selector(move || test_id.clone());
            input_row = input_row.child(if test_enabled {
                test.on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.start_check(signal, cx));
                })
            } else {
                test
            });
        }
        let mut label =
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(signal.label()),
                        )
                        .children(status.as_ref().map(|status| {
                            Self::status_dot(status.tone, &theme).into_any_element()
                        })),
                );
        if let Some(status) = &status {
            label = label.child(
                div()
                    .id(status_id.clone())
                    .debug_selector(move || status_id.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(status.label.clone()),
            );
        }
        let mut row = v_flex()
            .w_full()
            .gap(px(6.))
            .px_4()
            .py_3()
            .child(label)
            .child(input_row);
        if let Some(note) = self.running_note(signal) {
            row = row.child(
                div()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(theme.muted_foreground)
                    .child(note),
            );
        }
        row.into_any_element()
    }

    fn running_note(&self, signal: OtlpSignal) -> Option<String> {
        let running = self.config.as_ref()?;
        let endpoint = running.endpoint(signal);
        let override_ = running.override_for(signal);
        let running_url = endpoint.url.clone().unwrap_or_default();
        if self.form.saved().get(signal) == running_url
            && override_
                .as_ref()
                .and_then(|override_| override_.variable.as_ref())
                .is_none()
        {
            return None;
        }
        if let Some(variable) = override_.and_then(|override_| override_.variable) {
            return Some(if running_url.is_empty() {
                format!("Running: Disabled from {variable}")
            } else {
                format!("Running: {running_url} from {variable}")
            });
        }
        Some(if running_url.is_empty() {
            tr("Running: Disabled")
        } else {
            format!("Running: {running_url}")
        })
    }

    fn footer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let can_edit = self.can_edit();
        let changed = self.form.changed();
        let saving = self.form.saving;
        let enabled = can_edit && changed && !saving;
        let message = self
            .form
            .error
            .as_ref()
            .map(|error| (error.as_str(), theme.destructive))
            .or_else(|| {
                self.form
                    .message
                    .as_ref()
                    .map(|message| (message.as_str(), theme.muted_foreground))
            });
        let mut footer = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py_3()
            .child(
                div()
                    .min_w_0()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(
                        message
                            .map(|(_, color)| color)
                            .unwrap_or(theme.muted_foreground),
                    )
                    .child(message.map(|(text, _)| text).unwrap_or("").to_owned()),
            );
        let view = cx.entity();
        let discard = widgets::xs_button("telemetry-discard", Variant::Outline, enabled, cx)
            .child(tr("Discard"))
            .debug_selector(|| "telemetry-discard".to_owned());
        let save_enabled = enabled;
        let save = widgets::xs_button("telemetry-save", Variant::Primary, save_enabled, cx)
            .child(if saving { tr("Saving…") } else { tr("Save") })
            .debug_selector(|| "telemetry-save".to_owned());
        let controls = h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .child(if enabled {
                discard.on_click({
                    let view = view.clone();
                    move |_, _, cx| view.update(cx, |this, cx| this.discard(cx))
                })
            } else {
                discard
            })
            .child(if save_enabled {
                save.on_click(move |_, _, cx| view.update(cx, |this, cx| this.save(cx)))
            } else {
                save
            });
        footer = footer.child(controls);
        footer.into_any_element()
    }
}

impl Render for TelemetryExportPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_inputs(window, cx);
        self.refresh_draft_from_inputs(cx);
        let Some(environment) = self.environment.as_deref() else {
            return section(
                tr("OpenTelemetry export"),
                group(
                    vec![
                        note_row(
                            "Connect an environment to configure telemetry exports.",
                            true,
                            cx,
                        )
                        .into_any_element(),
                    ],
                    cx,
                ),
            )
            .into_any_element();
        };
        let label = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .map(|candidate| candidate.label.clone())
            .unwrap_or_else(|| environment.to_owned());
        let mut rows = Vec::new();
        if !self.access.known {
            rows.push(
                note_row("Checking telemetry export permissions…", true, cx).into_any_element(),
            );
        } else if !self.access.settings_read {
            rows.push(
                note_row(
                    format!("This connection lacks permission to view server settings on {label}."),
                    true,
                    cx,
                )
                .into_any_element(),
            );
        } else if let Some(error) = &self.config_error {
            rows.push(
                note_row(error.clone(), true, cx)
                    .text_color(Tokens::of(cx).destructive)
                    .into_any_element(),
            );
        } else if self.config.is_none() {
            rows.push(note_row("Loading telemetry export settings…", true, cx).into_any_element());
        } else {
            rows.push(
                note_row(
                    tr("Send traces, metrics, and logs to an OTLP HTTP receiver. Restart the server to apply. Environment variables override these settings."),
                    true,
                    cx,
                )
                .into_any_element(),
            );
            if !self.access.settings_write {
                rows.push(
                    note_row(
                        format!("This connection lacks permission to change settings on {label}."),
                        true,
                        cx,
                    )
                    .into_any_element(),
                );
            }
            rows.extend(
                OtlpSignal::ALL
                    .into_iter()
                    .map(|signal| self.endpoint_row(signal, window, cx)),
            );
            rows.push(self.footer(cx));
        }
        section(tr("OpenTelemetry export"), group(rows, cx)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::MachineKind;
    use crate::settings_labs::{Environment, ScopeData, ScopeSearch};
    use gpui::TestAppContext;
    use serde_json::{Value, json};

    fn environment(permission: PermissionState) -> Environment {
        Environment {
            id: "primary".to_owned(),
            label: "Primary".to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: true,
            permission,
        }
    }

    fn scope_data(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    fn permissions(scopes: &[ScopeRequirement]) -> PermissionState {
        PermissionState::Known(crate::permissions::SessionGrants::from_permissions(
            scopes
                .iter()
                .map(|scope| scope.as_str().to_owned())
                .collect(),
        ))
    }

    fn read_write() -> PermissionState {
        permissions(&[
            ScopeRequirement::DiagnosticsRead,
            ScopeRequirement::OrchestrationRead,
            ScopeRequirement::SettingsWrite,
        ])
    }

    fn config() -> Value {
        json!({
            "settings": {"observability": {
                "otlpTracesUrl": "http://saved/v1/traces",
                "otlpMetricsUrl": "http://saved/v1/metrics",
                "otlpLogsUrl": "http://saved/v1/logs"
            }},
            "observability": {
                "otlpTracesUrl": "http://saved/v1/traces",
                "otlpTracesSource": "settings",
                "otlpTracesEnabled": true,
                "otlpMetricsUrl": "http://saved/v1/metrics",
                "otlpMetricsSource": "settings",
                "otlpMetricsEnabled": true,
                "otlpLogsUrl": "http://saved/v1/logs",
                "otlpLogsSource": "settings",
                "otlpLogsEnabled": true
            },
            "environment": {"capabilities": {"otlpEndpointCheck": true}}
        })
    }

    fn panel(
        cx: &mut TestAppContext,
        permission: PermissionState,
    ) -> (
        Entity<TelemetryExportPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(scope_data(vec![environment(permission)]), cx);
                bar.set_search_for_test(
                    ScopeSearch {
                        project: None,
                        machine: Some("primary".to_owned()),
                    },
                    cx,
                );
                bar
            });
            TelemetryExportPanel::new(actions.clone(), scope, window, cx)
        });
        (panel, calls, cx)
    }

    fn next_call(calls: &async_channel::Receiver<Action>) -> (u64, Call, Value) {
        match calls.try_recv().expect("telemetry export RPC") {
            Action::Call {
                token,
                call,
                payload,
            } => (token, call, payload),
            other => panic!("unexpected action: {other:?}"),
        }
    }

    fn load(
        panel: &Entity<TelemetryExportPanel>,
        calls: &async_channel::Receiver<Action>,
        cx: &mut gpui::VisualTestContext,
    ) {
        load_with_config(panel, calls, cx, config());
    }

    fn load_with_config(
        panel: &Entity<TelemetryExportPanel>,
        calls: &async_channel::Receiver<Action>,
        cx: &mut gpui::VisualTestContext,
        config: Value,
    ) {
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (token, call, _) = next_call(calls);
        assert_eq!(call, Call::GetConfig);
        assert!(telemetry::owns(token));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(config), cx)
            })
        });
        while let Ok(action) = calls.try_recv() {
            match action {
                Action::Call {
                    token,
                    call: Call::CheckOtlpEndpoint,
                    ..
                } => cx.update(|_, cx| {
                    panel.update(cx, |panel, cx| {
                        panel.on_call(
                            token,
                            CallEvent::Done(json!({"_tag": "Accepted", "latencyMs": 1})),
                            cx,
                        )
                    })
                }),
                other => panic!("unexpected action after config: {other:?}"),
            }
        }
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked();
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn reads_config_and_renders_all_three_endpoint_rows(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, read_write());
        load(&panel, &calls, cx);
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked();

        for id in [
            "telemetry-traces-input",
            "telemetry-traces-test",
            "telemetry-metrics-input",
            "telemetry-metrics-test",
            "telemetry-logs-input",
            "telemetry-logs-test",
            "telemetry-save",
            "telemetry-discard",
        ] {
            assert!(cx.debug_bounds(id).is_some(), "missing {id}");
        }
    }

    #[gpui::test]
    fn test_uses_the_signal_payload_and_renders_the_mock_status(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, read_write());
        load(&panel, &calls, cx);
        click(cx, "telemetry-metrics-test");
        let (token, call, payload) = next_call(&calls);
        assert_eq!(call, Call::CheckOtlpEndpoint);
        assert_eq!(
            payload,
            json!({"signal": "metrics", "url": "http://saved/v1/metrics"})
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({"_tag": "Accepted", "latencyMs": 24.4})),
                    cx,
                )
            })
        });
        let status = cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel
                .form
                .status(panel.config.as_ref().unwrap(), OtlpSignal::Metrics, true)
        });
        assert_eq!(status.unwrap().label, "Connected · 24 ms");
    }

    #[gpui::test]
    fn stale_test_replies_cannot_overwrite_a_new_attempt(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, read_write());
        load(&panel, &calls, cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .form
                    .set_value(OtlpSignal::Logs, "http://one".to_owned());
                panel.start_check(OtlpSignal::Logs, cx);
            })
        });
        let (first, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .form
                    .set_value(OtlpSignal::Logs, "http://two".to_owned());
                panel.start_check(OtlpSignal::Logs, cx);
            })
        });
        let (second, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    first,
                    CallEvent::Done(json!({"_tag": "Rejected", "status": 500})),
                    cx,
                );
                panel.on_call(
                    second,
                    CallEvent::Done(json!({"_tag": "Accepted", "latencyMs": 4})),
                    cx,
                );
            })
        });
        let status = cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel
                .form
                .status(panel.config.as_ref().unwrap(), OtlpSignal::Logs, true)
                .unwrap()
                .label
        });
        assert_eq!(status, "Connected · 4 ms");
    }

    #[gpui::test]
    fn save_sends_only_the_changed_endpoint_and_applies_the_mock_reply(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, read_write());
        load(&panel, &calls, cx);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.inputs[OtlpSignal::Logs.index()].update(cx, |input, cx| {
                    input.set_value("http://new/v1/logs", window, cx)
                });
            });
        });
        click(cx, "telemetry-save");
        let (token, call, payload) = next_call(&calls);
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload,
            json!({"patch": {"observability": {"otlpLogsUrl": "http://new/v1/logs"}}})
        );
        assert!(
            !payload["patch"]["observability"]
                .as_object()
                .unwrap()
                .contains_key("otlpTracesUrl")
        );
        assert!(
            !payload["patch"]["observability"]
                .as_object()
                .unwrap()
                .contains_key("otlpMetricsUrl")
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Done(json!({"observability": {
                        "otlpTracesUrl": "http://saved/v1/traces",
                        "otlpMetricsUrl": "http://saved/v1/metrics",
                        "otlpLogsUrl": "http://new/v1/logs"
                    }})),
                    cx,
                )
            })
        });
        let (saved, message, saving) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.form.saved().clone(),
                panel.form.message.clone(),
                panel.form.saving,
            )
        });
        assert_eq!(saved.logs, "http://new/v1/logs");
        assert_eq!(saved.traces, "http://saved/v1/traces");
        assert_eq!(
            message.as_deref(),
            Some("Saved. Restart the server to apply.")
        );
        assert!(!saving);
    }

    #[gpui::test]
    fn discard_restores_saved_values_and_rechecks_them(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, read_write());
        load(&panel, &calls, cx);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.inputs[OtlpSignal::Traces.index()].update(cx, |input, cx| {
                    input.set_value("http://draft/v1/traces", window, cx)
                });
            });
        });
        click(cx, "telemetry-discard");
        let (token, call, payload) = next_call(&calls);
        assert_eq!(call, Call::CheckOtlpEndpoint);
        assert!(telemetry::owns(token));
        assert_eq!(
            payload,
            json!({"signal": "traces", "url": "http://saved/v1/traces"})
        );
        let (value, changed) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (panel.form.value(OtlpSignal::Traces), panel.form.changed())
        });
        assert_eq!(value, "http://saved/v1/traces");
        assert!(!changed);
    }

    #[gpui::test]
    fn settings_write_denial_disables_edits_and_tests_but_keeps_the_read_notice(
        cx: &mut TestAppContext,
    ) {
        let permission = permissions(&[
            ScopeRequirement::DiagnosticsRead,
            ScopeRequirement::OrchestrationRead,
        ]);
        let (panel, calls, ref mut cx) = panel(cx, permission);
        load(&panel, &calls, cx);
        let (can_edit, can_check, changed) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (panel.can_edit(), panel.can_check(), panel.form.changed())
        });
        assert!(!can_edit);
        assert!(!can_check);
        assert!(!changed);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .form
                    .set_value(OtlpSignal::Traces, "http://nope".to_owned());
                panel.save(cx);
            })
        });
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn config_read_requires_orchestration_read_not_diagnostics_read(cx: &mut TestAppContext) {
        let permission = permissions(&[
            ScopeRequirement::DiagnosticsRead,
            ScopeRequirement::SettingsWrite,
        ]);
        let (panel, calls, ref mut cx) = panel(cx, permission);
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        assert!(calls.try_recv().is_err());
        let access = cx.update(|_, cx| panel.read(cx).access);
        assert!(access.diagnostics_read);
        assert!(!access.settings_read);
        assert!(access.settings_write);
    }

    #[gpui::test]
    fn a_late_config_reply_after_permission_loss_is_ignored(cx: &mut TestAppContext) {
        let permission = read_write();
        let (panel, calls, ref mut cx) = panel(cx, permission);
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (token, call, _) = next_call(&calls);
        assert_eq!(call, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_environment_permission(
                        "primary",
                        permissions(&[ScopeRequirement::SettingsWrite]),
                        cx,
                    );
                });
                panel.sync(cx);
                panel.on_call(token, CallEvent::Done(config()), cx);
                assert!(panel.config.is_none());
            });
        });
    }

    #[gpui::test]
    fn a_late_write_reply_after_an_environment_switch_is_ignored(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, read_write());
        load(&panel, &calls, cx);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.inputs[OtlpSignal::Traces.index()].update(cx, |input, cx| {
                    input.set_value("http://new/v1/traces", window, cx)
                });
                panel.save(cx);
            });
        });
        let (token, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_data(
                        scope_data(vec![
                            environment(read_write()),
                            Environment {
                                id: "linked".to_owned(),
                                ..environment(read_write())
                            },
                        ]),
                        cx,
                    );
                    scope.set_scope(
                        ScopeSearch {
                            project: None,
                            machine: Some("linked".to_owned()),
                        },
                        cx,
                    );
                });
                panel.sync(cx);
                panel.on_call(
                    token,
                    CallEvent::Done(json!({"observability": {
                        "otlpTracesUrl": "http://new/v1/traces",
                        "otlpMetricsUrl": "http://saved/v1/metrics",
                        "otlpLogsUrl": "http://saved/v1/logs"
                    }})),
                    cx,
                );
                assert_eq!(panel.form.saved().traces, "");
                assert!(!panel.form.saving);
            });
        });
    }

    #[gpui::test]
    fn configured_endpoints_are_checked_once_after_the_config_reply(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, read_write());
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (token, call, _) = next_call(&calls);
        assert_eq!(call, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(config()), cx)
            })
        });

        let mut signals = Vec::new();
        for _ in 0..3 {
            let (_, call, payload) = next_call(&calls);
            assert_eq!(call, Call::CheckOtlpEndpoint);
            signals.push(payload["signal"].as_str().unwrap().to_owned());
        }
        assert_eq!(signals, ["traces", "metrics", "logs"]);
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn a_server_without_the_check_capability_hides_the_test_buttons(cx: &mut TestAppContext) {
        let mut config = config();
        config["environment"]["capabilities"]["otlpEndpointCheck"] = json!(false);
        let (panel, calls, ref mut cx) = panel(cx, read_write());
        load_with_config(&panel, &calls, cx, config);
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked();

        for id in [
            "telemetry-traces-input",
            "telemetry-metrics-input",
            "telemetry-logs-input",
            "telemetry-save",
        ] {
            assert!(cx.debug_bounds(id).is_some(), "missing {id}");
        }
        assert!(cx.debug_bounds("telemetry-traces-test").is_none());
        assert!(cx.debug_bounds("telemetry-metrics-test").is_none());
        assert!(cx.debug_bounds("telemetry-logs-test").is_none());
    }

    #[gpui::test]
    fn a_write_reply_after_settings_write_is_revoked_is_ignored(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, read_write());
        load(&panel, &calls, cx);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.inputs[OtlpSignal::Traces.index()].update(cx, |input, cx| {
                    input.set_value("http://new/v1/traces", window, cx)
                });
                panel.save(cx);
            });
        });
        let (token, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_environment_permission(
                        "primary",
                        permissions(&[
                            ScopeRequirement::DiagnosticsRead,
                            ScopeRequirement::OrchestrationRead,
                        ]),
                        cx,
                    );
                });
                panel.on_call(
                    token,
                    CallEvent::Done(json!({"observability": {
                        "otlpTracesUrl": "http://new/v1/traces",
                        "otlpMetricsUrl": "http://saved/v1/metrics",
                        "otlpLogsUrl": "http://saved/v1/logs"
                    }})),
                    cx,
                );
                assert_eq!(panel.form.saved().traces, "http://saved/v1/traces");
                assert!(!panel.form.saving);
            });
        });
    }

    #[gpui::test]
    fn a_failed_save_keeps_the_draft_and_reports_the_error(cx: &mut TestAppContext) {
        let (panel, calls, ref mut cx) = panel(cx, read_write());
        load(&panel, &calls, cx);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.inputs[OtlpSignal::Logs.index()].update(cx, |input, cx| {
                    input.set_value("http://new/v1/logs", window, cx)
                });
                panel.save(cx);
            });
        });
        let (token, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    CallEvent::Failed("Settings write rejected".to_owned()),
                    cx,
                );
            });
        });
        let (saved, changed, saving, error) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.form.saved().clone(),
                panel.form.changed(),
                panel.form.saving,
                panel.form.error.clone(),
            )
        });
        assert_eq!(saved.logs, "http://saved/v1/logs");
        assert!(changed);
        assert!(!saving);
        assert_eq!(error.as_deref(), Some("Settings write rejected"));
    }
}
