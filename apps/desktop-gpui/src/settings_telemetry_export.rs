//! Settings > Maintenance > Diagnostics > OpenTelemetry export.
//!
//! The web owns the form semantics in `TelemetryExportSettings.tsx`. This module mirrors its
//! saved and running endpoint values, endpoint checks, and the sparse settings patch so the
//! native panel can stay a rendering and RPC layer.

use serde_json::{Map, Value, json};

pub const TOKEN_BASE: u64 = 1 << 35;
pub const TOKEN_LIMIT: u64 = crate::settings_resource_monitor::TOKEN_BASE;

pub fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_LIMIT).contains(&token)
}

pub fn next_token() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    debug_assert!(owns(token), "telemetry export token range exhausted");
    token
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OtlpSignal {
    Traces,
    Metrics,
    Logs,
}

impl OtlpSignal {
    pub const ALL: [Self; 3] = [Self::Traces, Self::Metrics, Self::Logs];

    pub const fn index(self) -> usize {
        match self {
            Self::Traces => 0,
            Self::Metrics => 1,
            Self::Logs => 2,
        }
    }

    pub const fn wire(self) -> &'static str {
        match self {
            Self::Traces => "traces",
            Self::Metrics => "metrics",
            Self::Logs => "logs",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Traces => "otlpTracesUrl",
            Self::Metrics => "otlpMetricsUrl",
            Self::Logs => "otlpLogsUrl",
        }
    }

    pub const fn source_key(self) -> &'static str {
        match self {
            Self::Traces => "otlpTracesSource",
            Self::Metrics => "otlpMetricsSource",
            Self::Logs => "otlpLogsSource",
        }
    }

    pub const fn variable_key(self) -> &'static str {
        match self {
            Self::Traces => "otlpTracesVariable",
            Self::Metrics => "otlpMetricsVariable",
            Self::Logs => "otlpLogsVariable",
        }
    }

    pub const fn enabled_key(self) -> &'static str {
        match self {
            Self::Traces => "otlpTracesEnabled",
            Self::Metrics => "otlpMetricsEnabled",
            Self::Logs => "otlpLogsEnabled",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Traces => "Traces endpoint",
            Self::Metrics => "Metrics endpoint",
            Self::Logs => "Logs endpoint",
        }
    }

    pub const fn placeholder(self) -> &'static str {
        match self {
            Self::Traces => "http://localhost:4318/v1/traces",
            Self::Metrics => "http://localhost:4318/v1/metrics",
            Self::Logs => "http://localhost:4318/v1/logs",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EndpointValues {
    pub traces: String,
    pub metrics: String,
    pub logs: String,
}

impl EndpointValues {
    pub fn get(&self, signal: OtlpSignal) -> &str {
        match signal {
            OtlpSignal::Traces => &self.traces,
            OtlpSignal::Metrics => &self.metrics,
            OtlpSignal::Logs => &self.logs,
        }
    }

    pub fn from_settings(settings: &Value) -> Self {
        let observability = settings.get("observability");
        let read = |key: &str| {
            observability
                .and_then(|value| value.get(key))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        Self {
            traces: read(OtlpSignal::Traces.key()),
            metrics: read(OtlpSignal::Metrics.key()),
            logs: read(OtlpSignal::Logs.key()),
        }
    }

    pub fn from_config(config: &Value) -> Self {
        Self::from_settings(config.get("settings").unwrap_or(&Value::Null))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointSource {
    Environment,
    Bootstrap,
    Settings,
}

impl EndpointSource {
    fn parse(value: Option<&str>) -> Option<Self> {
        match value? {
            "environment" => Some(Self::Environment),
            "bootstrap" => Some(Self::Bootstrap),
            "settings" => Some(Self::Settings),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Environment => "Set by environment",
            Self::Bootstrap => "Set by desktop",
            Self::Settings => "Set in settings",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunningEndpoint {
    pub url: Option<String>,
    pub source: Option<EndpointSource>,
    pub variable: Option<String>,
    pub enabled: bool,
}

impl RunningEndpoint {
    fn from_observability(observability: Option<&Value>, signal: OtlpSignal) -> Self {
        let read = |key: &str| {
            observability
                .and_then(|value| value.get(key))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        Self {
            url: read(signal.key()),
            source: EndpointSource::parse(
                observability
                    .and_then(|value| value.get(signal.source_key()))
                    .and_then(Value::as_str),
            ),
            variable: read(signal.variable_key()),
            enabled: observability
                .and_then(|value| value.get(signal.enabled_key()))
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointOverride {
    pub url: String,
    pub label: &'static str,
    pub variable: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunningTelemetry {
    pub traces: RunningEndpoint,
    pub metrics: RunningEndpoint,
    pub logs: RunningEndpoint,
    pub endpoint_check: bool,
}

impl RunningTelemetry {
    pub fn from_config(config: &Value) -> Self {
        let observability = config.get("observability");
        Self {
            traces: RunningEndpoint::from_observability(observability, OtlpSignal::Traces),
            metrics: RunningEndpoint::from_observability(observability, OtlpSignal::Metrics),
            logs: RunningEndpoint::from_observability(observability, OtlpSignal::Logs),
            endpoint_check: config
                .pointer("/environment/capabilities/otlpEndpointCheck")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }

    pub fn endpoint(&self, signal: OtlpSignal) -> &RunningEndpoint {
        match signal {
            OtlpSignal::Traces => &self.traces,
            OtlpSignal::Metrics => &self.metrics,
            OtlpSignal::Logs => &self.logs,
        }
    }

    /// `runningOverride` in TelemetryExportSettings.tsx. A saved value is not an override.
    pub fn override_for(&self, signal: OtlpSignal) -> Option<EndpointOverride> {
        let endpoint = self.endpoint(signal);
        let url = endpoint.url.clone()?;
        let source = endpoint.source?;
        if source == EndpointSource::Settings {
            return None;
        }
        Some(EndpointOverride {
            url,
            label: source.label(),
            variable: endpoint.variable.clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CheckResult {
    Accepted { latency_ms: f64 },
    Rejected { status: f64 },
    Unreachable { timed_out: bool },
}

impl CheckResult {
    pub fn decode(value: &Value) -> Option<Self> {
        match value.get("_tag").and_then(Value::as_str)? {
            "Accepted" => Some(Self::Accepted {
                latency_ms: value.get("latencyMs")?.as_f64()?,
            }),
            "Rejected" => Some(Self::Rejected {
                status: value.get("status")?.as_f64()?,
            }),
            "Unreachable" => Some(Self::Unreachable {
                timed_out: value.get("timedOut")?.as_bool()?,
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EndpointCheck {
    pub url: String,
    pub result: Option<CheckResult>,
}

impl EndpointCheck {
    pub fn checking(url: String) -> Self {
        Self { url, result: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusTone {
    Muted,
    Warning,
    Success,
    Destructive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointStatus {
    pub label: String,
    pub tone: StatusTone,
}

fn rounded(value: f64) -> String {
    let rounded = value.round();
    if rounded.is_finite() {
        format!("{rounded:.0}")
    } else {
        value.to_string()
    }
}

/// `endpointStatus` in TelemetryExportSettings.tsx.
pub fn endpoint_status(url: &str, check: Option<&EndpointCheck>) -> EndpointStatus {
    if url.is_empty() {
        return EndpointStatus {
            label: "Off".to_owned(),
            tone: StatusTone::Muted,
        };
    }
    let Some(check) = check.filter(|check| check.url == url) else {
        return EndpointStatus {
            label: "Not checked".to_owned(),
            tone: StatusTone::Muted,
        };
    };
    let Some(result) = &check.result else {
        return EndpointStatus {
            label: "Checking…".to_owned(),
            tone: StatusTone::Warning,
        };
    };
    match result {
        CheckResult::Accepted { latency_ms } => EndpointStatus {
            label: format!("Connected · {} ms", rounded(*latency_ms)),
            tone: StatusTone::Success,
        },
        CheckResult::Rejected { status } => EndpointStatus {
            label: format!("Rejected · HTTP {}", rounded(*status)),
            tone: StatusTone::Destructive,
        },
        CheckResult::Unreachable { timed_out } => EndpointStatus {
            label: if *timed_out {
                "Timed out"
            } else {
                "Unreachable"
            }
            .to_owned(),
            tone: StatusTone::Destructive,
        },
    }
}

pub fn is_http_url(url: &str) -> bool {
    url::Url::parse(url)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportDraft {
    values: [Option<String>; 3],
}

impl ExportDraft {
    pub fn get(&self, signal: OtlpSignal) -> Option<&str> {
        self.values[signal.index()].as_deref()
    }

    pub fn set(&mut self, signal: OtlpSignal, value: String, saved: &EndpointValues) {
        self.values[signal.index()] = (value.trim() != saved.get(signal)).then_some(value);
    }

    pub fn clear(&mut self) {
        self.values = Default::default();
    }

    pub fn values(&self, saved: &EndpointValues) -> EndpointValues {
        let value = |signal| {
            self.get(signal)
                .unwrap_or_else(|| saved.get(signal))
                .to_owned()
        };
        EndpointValues {
            traces: value(OtlpSignal::Traces),
            metrics: value(OtlpSignal::Metrics),
            logs: value(OtlpSignal::Logs),
        }
    }

    pub fn changed_signals(&self, saved: &EndpointValues) -> Vec<OtlpSignal> {
        let values = self.values(saved);
        OtlpSignal::ALL
            .into_iter()
            .filter(|signal| values.get(*signal).trim() != saved.get(*signal))
            .collect()
    }

    /// The web sends only changed endpoint keys inside `patch.observability`, leaving sibling
    /// endpoint fields for the server to merge.
    pub fn patch(&self, saved: &EndpointValues) -> Value {
        let values = self.values(saved);
        let mut observability = Map::new();
        for signal in self.changed_signals(saved) {
            observability.insert(signal.key().to_owned(), json!(values.get(signal)));
        }
        json!({"patch": {"observability": Value::Object(observability)}})
    }
}

#[derive(Clone, Debug, Default)]
pub struct TelemetryExportForm {
    saved: EndpointValues,
    draft: ExportDraft,
    checks: [Option<EndpointCheck>; 3],
    pub message: Option<String>,
    pub error: Option<String>,
    pub saving: bool,
}

impl TelemetryExportForm {
    pub fn new(saved: EndpointValues) -> Self {
        Self {
            saved,
            ..Self::default()
        }
    }

    pub fn saved(&self) -> &EndpointValues {
        &self.saved
    }

    pub fn values(&self) -> EndpointValues {
        self.draft.values(&self.saved)
    }

    pub fn value(&self, signal: OtlpSignal) -> String {
        self.values().get(signal).to_owned()
    }

    pub fn changed_signals(&self) -> Vec<OtlpSignal> {
        self.draft.changed_signals(&self.saved)
    }

    pub fn changed(&self) -> bool {
        !self.changed_signals().is_empty()
    }

    pub fn patch(&self) -> Value {
        self.draft.patch(&self.saved)
    }

    pub fn set_value(&mut self, signal: OtlpSignal, value: String) {
        let next = (value.trim() != self.saved.get(signal)).then_some(value.clone());
        if self.draft.get(signal) == next.as_deref() {
            return;
        }
        self.draft.set(signal, value, &self.saved);
        self.checks[signal.index()] = None;
        self.message = None;
        self.error = None;
    }

    pub fn discard(&mut self) {
        self.draft.clear();
        self.checks = Default::default();
        self.message = None;
        self.error = None;
    }

    pub fn check(&self, signal: OtlpSignal) -> Option<&EndpointCheck> {
        self.checks[signal.index()].as_ref()
    }

    pub fn start_check(&mut self, signal: OtlpSignal, url: String) -> EndpointCheck {
        let attempt = EndpointCheck::checking(url);
        self.checks[signal.index()] = Some(attempt.clone());
        attempt
    }

    pub fn finish_check(
        &mut self,
        signal: OtlpSignal,
        attempt: &EndpointCheck,
        result: CheckResult,
    ) -> bool {
        if self.checks[signal.index()].as_ref() != Some(attempt) {
            return false;
        }
        self.checks[signal.index()] = Some(EndpointCheck {
            url: attempt.url.clone(),
            result: Some(result),
        });
        true
    }

    pub fn fail_check(&mut self, signal: OtlpSignal, attempt: &EndpointCheck) -> bool {
        if self.checks[signal.index()].as_ref() != Some(attempt) {
            return false;
        }
        self.checks[signal.index()] = None;
        true
    }

    pub fn clear_checks(&mut self) {
        self.checks = Default::default();
    }

    pub fn test_url(&self, running: &RunningTelemetry, signal: OtlpSignal) -> String {
        running
            .override_for(signal)
            .map(|override_| override_.url)
            .unwrap_or_else(|| self.value(signal).trim().to_owned())
    }

    pub fn status(
        &self,
        running: &RunningTelemetry,
        signal: OtlpSignal,
        can_check: bool,
    ) -> Option<EndpointStatus> {
        let override_ = running.override_for(signal);
        let url = override_
            .as_ref()
            .map(|override_| override_.url.clone())
            .unwrap_or_else(|| self.value(signal).trim().to_owned());
        let check = can_check.then(|| endpoint_status(&url, self.check(signal)));
        match override_ {
            Some(override_) => Some(EndpointStatus {
                label: match &check {
                    Some(check) => format!("{} · {}", override_.label, check.label),
                    None => override_.label.to_owned(),
                },
                tone: check.map_or(StatusTone::Muted, |check| check.tone),
            }),
            None => check,
        }
    }

    pub fn apply_save(&mut self, settings: &Value) -> bool {
        if settings
            .get("observability")
            .and_then(Value::as_object)
            .is_none()
        {
            return false;
        }
        self.saved = EndpointValues::from_settings(settings);
        self.draft.clear();
        self.saving = false;
        self.error = None;
        self.message = Some("Saved. Restart the server to apply.".to_owned());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Value {
        json!({
            "settings": {"observability": {
                "otlpTracesUrl": "http://saved/v1/traces",
                "otlpMetricsUrl": "http://saved/v1/metrics",
                "otlpLogsUrl": "http://saved/v1/logs"
            }},
            "observability": {
                "otlpTracesUrl": "http://running/v1/traces",
                "otlpTracesSource": "environment",
                "otlpTracesVariable": "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
                "otlpTracesEnabled": true,
                "otlpMetricsUrl": "http://saved/v1/metrics",
                "otlpMetricsSource": "settings",
                "otlpMetricsEnabled": true,
                "otlpLogsEnabled": false
            },
            "environment": {"capabilities": {"otlpEndpointCheck": true}}
        })
    }

    #[test]
    fn decodes_saved_running_and_capability_values_from_the_real_config_shape() {
        let config = config();
        let saved = EndpointValues::from_config(&config);
        let running = RunningTelemetry::from_config(&config);
        assert_eq!(saved.traces, "http://saved/v1/traces");
        assert_eq!(saved.metrics, "http://saved/v1/metrics");
        assert_eq!(saved.logs, "http://saved/v1/logs");
        assert!(running.endpoint_check);
        assert_eq!(
            running.override_for(OtlpSignal::Traces),
            Some(EndpointOverride {
                url: "http://running/v1/traces".to_owned(),
                label: "Set by environment",
                variable: Some("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT".to_owned()),
            })
        );
        assert_eq!(running.override_for(OtlpSignal::Metrics), None);
        assert_eq!(running.override_for(OtlpSignal::Logs), None);
    }

    #[test]
    fn only_changed_endpoint_keys_are_sent_and_siblings_stay_untouched() {
        let saved = EndpointValues {
            traces: "http://saved/v1/traces".to_owned(),
            metrics: "http://saved/v1/metrics".to_owned(),
            logs: "http://saved/v1/logs".to_owned(),
        };
        let mut draft = ExportDraft::default();
        draft.set(
            OtlpSignal::Metrics,
            "  http://new/v1/metrics  ".to_owned(),
            &saved,
        );
        assert_eq!(
            draft.patch(&saved),
            json!({"patch": {"observability": {"otlpMetricsUrl": "  http://new/v1/metrics  "}}})
        );
        assert_eq!(draft.changed_signals(&saved), vec![OtlpSignal::Metrics]);
        assert_eq!(
            draft.values(&saved).traces,
            "http://saved/v1/traces".to_owned()
        );
    }

    #[test]
    fn statuses_match_the_web_labels_and_tones() {
        assert_eq!(
            endpoint_status("", None),
            EndpointStatus {
                label: "Off".to_owned(),
                tone: StatusTone::Muted
            }
        );
        assert_eq!(
            endpoint_status("http://collector/v1/traces", None).label,
            "Not checked"
        );
        let checking = EndpointCheck::checking("http://collector/v1/traces".to_owned());
        assert_eq!(
            endpoint_status("http://collector/v1/traces", Some(&checking)),
            EndpointStatus {
                label: "Checking…".to_owned(),
                tone: StatusTone::Warning
            }
        );
        let accepted = EndpointCheck {
            url: checking.url,
            result: Some(CheckResult::Accepted { latency_ms: 12.6 }),
        };
        assert_eq!(
            endpoint_status("http://collector/v1/traces", Some(&accepted)),
            EndpointStatus {
                label: "Connected · 13 ms".to_owned(),
                tone: StatusTone::Success
            }
        );
    }

    #[test]
    fn only_the_latest_check_attempt_can_finish() {
        let mut form = TelemetryExportForm::new(EndpointValues::default());
        let first = form.start_check(OtlpSignal::Traces, "http://one".to_owned());
        let second = form.start_check(OtlpSignal::Traces, "http://two".to_owned());
        assert!(!form.finish_check(
            OtlpSignal::Traces,
            &first,
            CheckResult::Rejected { status: 500.0 }
        ));
        assert!(form.finish_check(
            OtlpSignal::Traces,
            &second,
            CheckResult::Accepted { latency_ms: 3.0 }
        ));
        assert_eq!(
            form.check(OtlpSignal::Traces)
                .and_then(|check| check.result.as_ref()),
            Some(&CheckResult::Accepted { latency_ms: 3.0 })
        );
    }

    #[test]
    fn save_replaces_saved_values_clears_the_draft_and_reports_restart() {
        let saved = EndpointValues::from_config(&config());
        let mut form = TelemetryExportForm::new(saved);
        form.set_value(OtlpSignal::Logs, "http://new/v1/logs".to_owned());
        let response = json!({"observability": {
            "otlpTracesUrl": "http://saved/v1/traces",
            "otlpMetricsUrl": "http://saved/v1/metrics",
            "otlpLogsUrl": "http://new/v1/logs"
        }});
        assert!(form.apply_save(&response));
        assert_eq!(form.saved().logs, "http://new/v1/logs");
        assert!(!form.changed());
        assert_eq!(
            form.message.as_deref(),
            Some("Saved. Restart the server to apply.")
        );
    }

    #[test]
    fn a_malformed_save_reply_does_not_replace_saved_endpoints() {
        let saved = EndpointValues::from_config(&config());
        let mut form = TelemetryExportForm::new(saved.clone());
        form.set_value(OtlpSignal::Traces, "http://draft/v1/traces".to_owned());
        assert!(!form.apply_save(&json!({"unrelated": true})));
        assert_eq!(form.saved(), &saved);
        assert!(form.changed());
        assert!(form.message.is_none());
    }
}
