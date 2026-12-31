//! The Trace Diagnostics, Live Processes and Resource History slices of the
//! web's Diagnostics page.
//!
//! The server owns aggregation and access control. This module only decodes
//! `server.getTraceDiagnostics`, `server.getProcessDiagnostics`,
//! `server.getProcessResourceHistory` and `server.signalProcess`, then formats
//! their values for the native page.

use regex::Regex;
use serde::Deserialize;
use serde::de::{self, Deserializer};
use serde_json::Value;
use std::sync::LazyLock;

/// Diagnostics calls live below Maintenance's range (`1 << 39`).
pub const TOKEN_BASE: u64 = 1 << 38;
pub const TOKEN_LIMIT: u64 = 1 << 39;

/// `RESOURCE_HISTORY_WINDOWS` in DiagnosticsSettings.tsx.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceHistoryWindow {
    pub window_ms: u64,
    pub bucket_ms: u64,
}

pub const RESOURCE_HISTORY_WINDOWS: [ResourceHistoryWindow; 4] = [
    ResourceHistoryWindow {
        window_ms: 5 * 60_000,
        bucket_ms: 30_000,
    },
    ResourceHistoryWindow {
        window_ms: 15 * 60_000,
        bucket_ms: 60_000,
    },
    ResourceHistoryWindow {
        window_ms: 30 * 60_000,
        bucket_ms: 2 * 60_000,
    },
    ResourceHistoryWindow {
        window_ms: 60 * 60_000,
        bucket_ms: 5 * 60_000,
    },
];

/// The web's `useState(15 * 60_000)` initial period.
pub const DEFAULT_RESOURCE_HISTORY_WINDOW: ResourceHistoryWindow = RESOURCE_HISTORY_WINDOWS[1];

pub fn resource_history_window(window_ms: u64) -> ResourceHistoryWindow {
    RESOURCE_HISTORY_WINDOWS
        .iter()
        .copied()
        .find(|window| window.window_ms == window_ms)
        .unwrap_or(DEFAULT_RESOURCE_HISTORY_WINDOW)
}

pub fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_LIMIT).contains(&token)
}

pub fn next_token() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    debug_assert!(owns(token), "diagnostics token range exhausted");
    token
}

/// Effect's `Schema.Option` JSON (`{"_tag":"Some","value":...}` or `{"_tag":"None"}`).
fn effect_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let Some(Value::Object(mut option)) = Option::<Value>::deserialize(deserializer)? else {
        return Ok(None);
    };
    match option.get("_tag").and_then(Value::as_str) {
        Some("Some") => serde_json::from_value(option.remove("value").unwrap_or(Value::Null))
            .map(Some)
            .map_err(de::Error::custom),
        _ => Ok(None),
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TraceDiagnostics {
    pub read_at: String,
    pub record_count: u64,
    pub parse_error_count: u64,
    pub failure_count: u64,
    pub slow_span_threshold_ms: u64,
    pub slow_span_count: u64,
    pub top_spans_by_count: Vec<SpanSummary>,
    pub slowest_spans: Vec<SpanOccurrence>,
    pub common_failures: Vec<FailureSummary>,
    pub latest_failures: Vec<RecentFailure>,
    pub latest_warning_and_error_logs: Vec<LogEvent>,
    #[serde(default, deserialize_with = "effect_option")]
    pub partial_failure: Option<bool>,
    #[serde(default, deserialize_with = "effect_option")]
    pub error: Option<TraceError>,
}

impl TraceDiagnostics {
    pub fn decode(value: &Value) -> Result<Self, ()> {
        serde_json::from_value(value.clone()).map_err(|_| ())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpanSummary {
    pub name: String,
    pub count: u64,
    pub failure_count: u64,
    pub average_duration_ms: f64,
    pub max_duration_ms: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FailureSummary {
    pub name: String,
    pub cause: String,
    pub count: u64,
    pub last_seen_at: String,
    pub trace_id: String,
    pub span_id: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecentFailure {
    pub name: String,
    pub cause: String,
    pub duration_ms: f64,
    pub ended_at: String,
    pub trace_id: String,
    pub span_id: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpanOccurrence {
    pub name: String,
    pub duration_ms: f64,
    pub ended_at: String,
    pub trace_id: String,
    pub span_id: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LogEvent {
    pub span_name: String,
    pub level: String,
    pub message: String,
    pub seen_at: String,
    pub trace_id: String,
    pub span_id: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TraceError {
    pub message: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcessEntry {
    pub pid: u64,
    pub start_time_ms: u64,
    pub ppid: u64,
    #[serde(default, deserialize_with = "effect_option")]
    pub pgid: Option<i64>,
    pub status: String,
    pub cpu_percent: f64,
    pub rss_bytes: u64,
    pub elapsed: String,
    pub command: String,
    pub depth: u64,
    pub child_pids: Vec<u64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcessError {
    pub message: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcessDiagnostics {
    pub server_pid: u64,
    pub read_at: String,
    pub process_count: u64,
    pub total_rss_bytes: u64,
    pub total_cpu_percent: f64,
    pub processes: Vec<ProcessEntry>,
    #[serde(default, deserialize_with = "effect_option")]
    pub error: Option<ProcessError>,
}

impl ProcessDiagnostics {
    pub fn decode(value: &Value) -> Result<Self, ()> {
        serde_json::from_value(value.clone()).map_err(|_| ())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceHistoryBucket {
    pub started_at: String,
    pub ended_at: String,
    pub avg_cpu_percent: f64,
    pub max_cpu_percent: f64,
    pub max_rss_bytes: u64,
    pub max_process_count: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceHistoryProcess {
    pub process_key: String,
    pub pid: u64,
    pub ppid: u64,
    pub command: String,
    pub depth: u64,
    pub is_server_root: bool,
    pub first_seen_at: String,
    pub last_seen_at: String,
    pub current_cpu_percent: f64,
    pub avg_cpu_percent: f64,
    pub max_cpu_percent: f64,
    pub cpu_seconds_approx: f64,
    pub current_rss_bytes: u64,
    pub max_rss_bytes: u64,
    pub sample_count: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceHistoryError {
    pub failure_tag: String,
    pub message: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcessResourceHistory {
    pub read_at: String,
    pub window_ms: u64,
    pub bucket_ms: u64,
    pub sample_interval_ms: u64,
    pub retained_sample_count: u64,
    pub total_cpu_seconds_approx: f64,
    pub buckets: Vec<ResourceHistoryBucket>,
    pub top_processes: Vec<ResourceHistoryProcess>,
    #[serde(default, deserialize_with = "effect_option")]
    pub error: Option<ResourceHistoryError>,
    #[serde(default)]
    pub incremental: Option<bool>,
}

impl ProcessResourceHistory {
    pub fn decode(value: &Value) -> Result<Self, ()> {
        serde_json::from_value(value.clone()).map_err(|_| ())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum ProcessSignal {
    #[serde(rename = "SIGINT")]
    Int,
    #[serde(rename = "SIGKILL")]
    Kill,
}

impl ProcessSignal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Int => "SIGINT",
            Self::Kill => "SIGKILL",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Int => "INT",
            Self::Kill => "KILL",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SignalProcessResult {
    pub pid: u64,
    pub signal: ProcessSignal,
    pub signaled: bool,
    #[serde(default, deserialize_with = "effect_option")]
    pub message: Option<String>,
}

impl SignalProcessResult {
    pub fn decode(value: &Value) -> Result<Self, ()> {
        serde_json::from_value(value.clone()).map_err(|_| ())
    }
}

static AGENT_PROCESS_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(codex|claude|opencode|cursor)\b").expect("agent process pattern")
});

/// `formatProcessType` in DiagnosticsSettings.tsx.
pub fn process_type(command: &str, depth: u64) -> &'static str {
    if depth > 0 {
        "Subprocess"
    } else if AGENT_PROCESS_PATTERN.is_match(command) {
        "Agent"
    } else {
        "Process"
    }
}

/// `shortenTraceId` in DiagnosticsSettings.tsx.
pub fn shorten_trace_id(trace_id: &str) -> String {
    if trace_id.len() <= 32 {
        return trace_id.to_owned();
    }
    let prefix: String = trace_id.chars().take(18).collect();
    let suffix: String = trace_id
        .chars()
        .rev()
        .take(10)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}...{suffix}")
}

/// `formatDiagnosticsDuration` in DiagnosticsSettings.logic.ts.
pub fn format_duration(value: f64) -> String {
    let milliseconds = value.round();
    if milliseconds < 1_000.0 {
        return format!("{} ms", milliseconds as i64);
    }
    let digits = if value >= 10_000.0 { 1usize } else { 2 };
    let factor = 10_f64.powi(digits as i32);
    let seconds = (value / 1_000.0 * factor).round() / factor;
    if seconds.fract() == 0.0 {
        format!("{seconds:.0} s")
    } else {
        let formatted = format!("{seconds:.digits$}");
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed} s")
    }
}

/// Exact `Number(value.toFixed(digits))` rounding: nearest, ties toward +infinity.
fn rounded_scaled(value: f64, scale: u128) -> i128 {
    if !value.is_finite() || value == 0.0 {
        return 0;
    }
    let negative = value.is_sign_negative();
    let bits = value.abs().to_bits();
    let exponent_bits = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    let (mantissa, exponent) = if exponent_bits == 0 {
        (fraction, -1074)
    } else {
        (fraction | (1u64 << 52), exponent_bits - 1023 - 52)
    };
    let mantissa = mantissa as u128;
    if exponent >= 0 {
        let shift = exponent as u32;
        if shift > 60 {
            return (value * scale as f64) as i128;
        }
        let magnitude = ((mantissa * scale) << shift) as i128;
        return if negative { -magnitude } else { magnitude };
    }
    let shift = (-exponent) as u32;
    if shift >= 128 {
        return 0;
    }
    let numerator = mantissa * scale;
    let quotient = (numerator >> shift) as i128;
    let remainder = numerator & ((1u128 << shift) - 1);
    let half = 1u128 << (shift - 1);
    if !negative {
        quotient + i128::from(remainder >= half)
    } else if remainder == half {
        -quotient
    } else {
        -(quotient + i128::from(remainder > half))
    }
}

fn format_scaled(value: f64, digits: u32) -> String {
    let scale = 10u128.pow(digits);
    let scaled = rounded_scaled(value, scale);
    let sign = if scaled < 0 { "-" } else { "" };
    let magnitude = scaled.unsigned_abs();
    let whole = magnitude / scale;
    if digits == 0 {
        return format!("{sign}{whole}");
    }
    let fraction = magnitude % scale;
    format!("{sign}{whole}.{fraction:0width$}", width = digits as usize)
}

fn format_scaled_trimmed(value: f64, digits: u32) -> String {
    let scale = 10u128.pow(digits);
    if rounded_scaled(value, scale) % scale as i128 == 0 {
        return format!("{}", rounded_scaled(value, scale) / scale as i128);
    }
    format_scaled(value, digits)
}

/// `formatCpuPercent` in ResourceTelemetryDiagnostics.logic.ts.
pub fn format_cpu_percent(value: f64) -> String {
    format_scaled(value, 1)
}

/// `formatCpuTime` in ResourceTelemetryDiagnostics.logic.ts.
pub fn format_cpu_time(seconds: f64) -> String {
    let second_digits = if seconds >= 10.0 { 1 } else { 2 };
    let short_seconds = rounded_scaled(seconds, 10u128.pow(second_digits)) as f64
        / 10u128.pow(second_digits) as f64;
    if short_seconds < 60.0 {
        return format!("{}s", format_scaled_trimmed(short_seconds, second_digits));
    }
    let minutes = seconds / 60.0;
    let minute_digits = if minutes >= 10.0 { 1 } else { 2 };
    let short_minutes = rounded_scaled(minutes, 10u128.pow(minute_digits)) as f64
        / 10u128.pow(minute_digits) as f64;
    if short_minutes < 60.0 {
        return format!("{}m", format_scaled_trimmed(short_minutes, minute_digits));
    }
    format!("{}h", format_scaled_trimmed(seconds / 3_600.0, 2))
}

/// `formatHistoryWindowLabel` in ResourceTelemetryDiagnostics.logic.ts.
pub fn format_history_window_label(window_ms: u64) -> String {
    let minutes = (window_ms as f64 / 60_000.0).round() as u64;
    if minutes < 60 {
        format!("{minutes}m")
    } else {
        let hours = (minutes as f64 / 60.0).round() as u64;
        format!("{hours}h")
    }
}

/// `formatProcessName` in DiagnosticsSettings.logic.ts.
pub fn format_process_name(command: &str) -> String {
    let Some(first_token) = command.split_whitespace().next() else {
        return command.to_owned();
    };
    let normalized = first_token.trim_matches(['\'', '"']);
    normalized
        .split(['/', '\\'])
        .filter(|segment| !segment.is_empty())
        .next_back()
        .unwrap_or(normalized)
        .to_owned()
}

/// `formatShortProcessName` in DiagnosticsSettings.logic.ts.
pub fn format_short_process_name(command: &str) -> String {
    let name = format_process_name(command);
    if name.chars().count() <= 42 {
        return name;
    }
    let prefix: String = name.chars().take(39).collect();
    format!("{prefix}...")
}

/// `formatBytes`, shared with the clone flow.
pub fn format_bytes(value: u64) -> String {
    crate::clone_flow::format_bytes(value)
}

/// `isStaleProcessSignalMessage` in DiagnosticsSettings.tsx.
pub fn is_stale_process_signal_message(message: Option<&str>) -> bool {
    message.is_some_and(|message| message.contains("not a live descendant"))
}

/// `DiagnosticsLastChecked`, using the same relative wording as native schedules.
pub fn checked_label(read_at: Option<&str>, now_ms: i64) -> String {
    let Some(read_at) = read_at else {
        return "Checking".to_owned();
    };
    if crate::usage::parse_timestamp(read_at).is_none() {
        return "Checked unavailable".to_owned();
    }
    format!(
        "Checked {}",
        crate::settings_scheduled_tasks::relative_label(Some(read_at), now_ms)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payload() -> Value {
        json!({
            "traceFilePath": "/tmp/server.trace.ndjson",
            "scannedFilePaths": ["/tmp/server.trace.ndjson"],
            "readAt": "2026-05-05T10:00:00.000Z",
            "recordCount": 42,
            "parseErrorCount": 1,
            "firstSpanAt": {"_tag": "Some", "value": "2026-05-05T09:00:00.000Z"},
            "lastSpanAt": {"_tag": "None"},
            "failureCount": 3,
            "interruptionCount": 1,
            "slowSpanThresholdMs": 1000,
            "slowSpanCount": 2,
            "logLevelCounts": {"Error": 1},
            "topSpansByCount": [{
                "name": "orchestration.dispatch",
                "count": 12,
                "failureCount": 2,
                "totalDurationMs": 3000.0,
                "averageDurationMs": 250.0,
                "maxDurationMs": 1500.0
            }],
            "slowestSpans": [{
                "name": "orchestration.dispatch",
                "durationMs": 1500.0,
                "endedAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789abcdef0123456789abcdef",
                "spanId": "span-a"
            }],
            "commonFailures": [{
                "name": "orchestration.dispatch",
                "cause": "Provider crashed",
                "count": 2,
                "lastSeenAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789abcdef0123456789abcdef",
                "spanId": "span-a"
            }],
            "latestFailures": [{
                "name": "orchestration.dispatch",
                "cause": "Provider crashed",
                "durationMs": 250.0,
                "endedAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789abcdef0123456789abcdef",
                "spanId": "span-b"
            }],
            "latestWarningAndErrorLogs": [{
                "spanName": "orchestration.dispatch",
                "level": "Error",
                "message": "provider failed",
                "seenAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789abcdef0123456789abcdef",
                "spanId": "span-a"
            }],
            "partialFailure": {"_tag": "Some", "value": true},
            "error": {"_tag": "Some", "value": {
                "kind": "trace-file-read-failed",
                "message": "Some trace files could not be read."
            }}
        })
    }

    #[test]
    fn decodes_the_real_trace_contract_including_effect_options() {
        let diagnostics = TraceDiagnostics::decode(&payload()).expect("trace diagnostics");
        assert_eq!(diagnostics.record_count, 42);
        assert_eq!(diagnostics.failure_count, 3);
        assert_eq!(diagnostics.partial_failure, Some(true));
        assert_eq!(
            diagnostics
                .error
                .as_ref()
                .map(|error| error.message.as_str()),
            Some("Some trace files could not be read.")
        );
        assert_eq!(diagnostics.top_spans_by_count[0].average_duration_ms, 250.0);
        assert_eq!(diagnostics.latest_warning_and_error_logs[0].level, "Error");
    }

    #[test]
    fn absent_options_stay_empty() {
        let mut value = payload();
        let object = value.as_object_mut().expect("object");
        object.remove("partialFailure");
        object.remove("error");
        let diagnostics = TraceDiagnostics::decode(&value).expect("trace diagnostics");
        assert_eq!(diagnostics.partial_failure, None);
        assert_eq!(diagnostics.error, None);
    }

    #[test]
    fn trace_ids_shorten_like_the_web() {
        assert_eq!(shorten_trace_id("short"), "short");
        assert_eq!(
            shorten_trace_id("0123456789012345678901234567890123456789"),
            "012345678901234567...0123456789"
        );
    }

    #[test]
    fn durations_keep_milliseconds_then_seconds() {
        assert_eq!(format_duration(999.4), "999 ms");
        assert_eq!(format_duration(1_500.0), "1.5 s");
        assert_eq!(format_duration(1_234.0), "1.23 s");
        assert_eq!(format_duration(10_000.0), "10 s");
        assert_eq!(format_duration(12_345.0), "12.3 s");
    }

    #[test]
    fn checked_labels_name_missing_invalid_and_relative_times() {
        assert_eq!(checked_label(None, 0), "Checking");
        assert_eq!(checked_label(Some("nope"), 0), "Checked unavailable");
        assert_eq!(
            checked_label(Some("2026-05-05T09:55:00.000Z"), 1_777_975_200_000),
            "Checked 5m ago"
        );
    }

    fn process_payload() -> Value {
        json!({
            "serverPid": 4242,
            "readAt": "2026-05-05T10:00:00.000Z",
            "processCount": 2,
            "totalRssBytes": 9_437_184u64,
            "totalCpuPercent": 12.5,
            "processes": [{
                "pid": 4243,
                "startTimeMs": 1_777_975_000_000u64,
                "ppid": 4242,
                "pgid": {"_tag": "Some", "value": 4242},
                "status": "Running",
                "cpuPercent": 10.25,
                "rssBytes": 4_194_304,
                "elapsed": "1:02",
                "command": "/usr/local/bin/codex --serve",
                "depth": 0,
                "childPids": [4244]
            }, {
                "pid": 4244,
                "startTimeMs": 1_777_975_010_000u64,
                "ppid": 4243,
                "pgid": {"_tag": "None"},
                "status": "Sleeping",
                "cpuPercent": 2.25,
                "rssBytes": 5_242_880,
                "elapsed": "0:58",
                "command": "rg --files",
                "depth": 1,
                "childPids": []
            }],
            "error": {"_tag": "Some", "value": {"message": "Native monitor is degraded."}}
        })
    }

    fn resource_payload() -> Value {
        json!({
            "readAt": "2026-05-05T10:00:00.000Z",
            "windowMs": 900_000,
            "bucketMs": 60_000,
            "sampleIntervalMs": 1_000,
            "retainedSampleCount": 120,
            "totalCpuSecondsApprox": 12.5,
            "buckets": [{
                "startedAt": "2026-05-05T09:59:00.000Z",
                "endedAt": "2026-05-05T10:00:00.000Z",
                "avgCpuPercent": 4.5,
                "maxCpuPercent": 9.25,
                "maxRssBytes": 5_242_880,
                "maxProcessCount": 2
            }],
            "topProcesses": [{
                "processKey": "4242:1777975000000",
                "pid": 4242,
                "ppid": 1,
                "command": "/usr/local/bin/t3-server",
                "depth": 0,
                "isServerRoot": true,
                "firstSeenAt": "2026-05-05T09:00:00.000Z",
                "lastSeenAt": "2026-05-05T10:00:00.000Z",
                "currentCpuPercent": 1.5,
                "avgCpuPercent": 2.5,
                "maxCpuPercent": 8.0,
                "cpuSecondsApprox": 10.0,
                "currentRssBytes": 1_048_576,
                "maxRssBytes": 2_097_152,
                "sampleCount": 120
            }],
            "error": {"_tag": "None"}
        })
    }

    #[test]
    fn decodes_the_real_process_contract_including_effect_options() {
        let diagnostics = ProcessDiagnostics::decode(&process_payload()).expect("processes");
        assert_eq!(diagnostics.server_pid, 4242);
        assert_eq!(diagnostics.process_count, 2);
        assert_eq!(diagnostics.processes[0].pid, 4243);
        assert_eq!(diagnostics.processes[0].pgid, Some(4242));
        assert_eq!(diagnostics.processes[1].pgid, None);
        assert_eq!(diagnostics.processes[1].child_pids, Vec::<u64>::new());
        assert_eq!(
            diagnostics
                .error
                .as_ref()
                .map(|error| error.message.as_str()),
            Some("Native monitor is degraded.")
        );
    }

    #[test]
    fn decodes_the_real_resource_history_contract() {
        let history = ProcessResourceHistory::decode(&resource_payload()).expect("history");
        assert_eq!(history.window_ms, 900_000);
        assert_eq!(history.sample_interval_ms, 1_000);
        assert_eq!(history.buckets[0].max_cpu_percent, 9.25);
        assert!(history.top_processes[0].is_server_root);
        assert_eq!(history.top_processes[0].process_key, "4242:1777975000000");
        assert!(history.error.is_none());
        assert!(history.incremental.is_none());
    }

    #[test]
    fn decodes_signal_results_and_stale_messages() {
        let signaled = SignalProcessResult::decode(&json!({
            "pid": 4243,
            "signal": "SIGKILL",
            "signaled": true,
            "message": {"_tag": "None"}
        }))
        .expect("signal");
        assert_eq!(signaled.signal, ProcessSignal::Kill);
        assert!(signaled.signaled);
        assert_eq!(signaled.message, None);

        let refused = SignalProcessResult::decode(&json!({
            "pid": 4243,
            "signal": "SIGINT",
            "signaled": false,
            "message": {"_tag": "Some", "value": "Process 4243 is not a live descendant."}
        }))
        .expect("signal");
        assert!(!refused.signaled);
        assert!(is_stale_process_signal_message(refused.message.as_deref()));
        assert!(!is_stale_process_signal_message(Some("Permission denied.")));
    }

    #[test]
    fn cpu_formatting_matches_to_fixed_and_units() {
        assert_eq!(format_cpu_percent(0.15), "0.1");
        assert_eq!(format_cpu_percent(0.25), "0.3");
        assert_eq!(format_cpu_percent(12.34), "12.3");
        assert_eq!(format_cpu_percent(1234.56), "1234.6");
        assert_eq!(format_cpu_time(1.5), "1.50s");
        assert_eq!(format_cpu_time(12.0), "12s");
        assert_eq!(format_cpu_time(59.97), "1m");
        assert_eq!(format_cpu_time(150.0), "2.50m");
        assert_eq!(format_cpu_time(5_400.0), "1.50h");
    }

    #[test]
    fn period_labels_and_process_names_match_the_web() {
        assert_eq!(format_history_window_label(5 * 60_000), "5m");
        assert_eq!(format_history_window_label(15 * 60_000), "15m");
        assert_eq!(format_history_window_label(30 * 60_000), "30m");
        assert_eq!(format_history_window_label(60 * 60_000), "1h");
        assert_eq!(
            format_process_name("\"/usr/local/bin/codex\" --serve"),
            "codex"
        );
        assert_eq!(format_process_name("rg --files"), "rg");
        assert_eq!(format_process_name("   "), "   ");
        let long = format!(
            "{}/abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJK",
            "x".repeat(20)
        );
        assert_eq!(format_short_process_name(&long).chars().count(), 42);
        assert!(format_short_process_name(&long).ends_with("..."));
        assert_eq!(process_type("/usr/local/bin/claude --serve", 0), "Agent");
        assert_eq!(process_type("rg --files", 0), "Process");
        assert_eq!(process_type("rg --files", 2), "Subprocess");
    }
}
