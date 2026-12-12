//! The Trace Diagnostics slice of the web's Diagnostics page.
//!
//! The server owns aggregation and access control. This module only decodes
//! `server.getTraceDiagnostics` and formats its values for the native page.

use serde::Deserialize;
use serde::de::{self, Deserializer};
use serde_json::Value;

/// Trace diagnostics calls live below Maintenance's range (`1 << 39`).
pub const TOKEN_BASE: u64 = 1 << 38;
pub const TOKEN_LIMIT: u64 = 1 << 39;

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
}
