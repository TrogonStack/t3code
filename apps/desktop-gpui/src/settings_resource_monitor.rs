//! The Resource monitor section of the web's Diagnostics page.
//!
//! The server owns collection and access control. This module decodes the real
//! `subscribeResourceTelemetry`, history, retry and process-signal contracts; the panel only
//! keeps per-environment view state.

use serde::Deserialize;
use serde::de::{self, Deserializer};
use serde_json::Value;

/// Resource monitor calls live below trace diagnostics (`1 << 38`) and above the card range.
pub const TOKEN_BASE: u64 = 1 << 36;
pub const TOKEN_LIMIT: u64 = 1 << 37;

pub fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_LIMIT).contains(&token)
}

pub fn next_token() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    debug_assert!(owns(token), "resource monitor token range exhausted");
    token
}

fn effect_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(mut option)) => match option.get("_tag").and_then(Value::as_str) {
            Some("Some") => serde_json::from_value(option.remove("value").unwrap_or(Value::Null))
                .map(Some)
                .map_err(de::Error::custom),
            Some("None") => Ok(None),
            _ => Err(de::Error::custom("invalid Effect Option")),
        },
        Some(value) => serde_json::from_value(value)
            .map(Some)
            .map_err(de::Error::custom),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryWindow {
    pub window_ms: u64,
    pub bucket_ms: u64,
}

pub const HISTORY_WINDOWS: [HistoryWindow; 4] = [
    HistoryWindow {
        window_ms: 5 * 60_000,
        bucket_ms: 15_000,
    },
    HistoryWindow {
        window_ms: 15 * 60_000,
        bucket_ms: 30_000,
    },
    HistoryWindow {
        window_ms: 30 * 60_000,
        bucket_ms: 60_000,
    },
    HistoryWindow {
        window_ms: 60 * 60_000,
        bucket_ms: 2 * 60_000,
    },
];

pub fn history_window(index: usize) -> HistoryWindow {
    HISTORY_WINDOWS[index.min(HISTORY_WINDOWS.len() - 1)]
}

pub fn format_history_window(window_ms: u64) -> String {
    let minutes = (window_ms as f64 / 60_000.).round() as u64;
    if minutes < 60 {
        return format!("{minutes}m");
    }
    format!("{}h", (minutes as f64 / 60.).round() as u64)
}

pub fn format_sampling_status(interval_ms: u64) -> String {
    if interval_ms == 0 {
        return "Sampling on demand".to_owned();
    }
    if interval_ms < 1_000 {
        return format!("Sampling every {interval_ms} ms");
    }
    let seconds = interval_ms as f64 / 1_000.;
    if (seconds - 1.).abs() < f64::EPSILON {
        "Sampling every 1 second".to_owned()
    } else {
        format!("Sampling every {:.1} seconds", seconds)
    }
}

pub fn format_cpu_percent(value: f64) -> String {
    format!("{:.1}", value)
}

pub fn format_cpu_time(seconds: f64) -> String {
    let digits = if seconds >= 10. { 1i32 } else { 2 };
    let short_seconds = round_to(seconds, digits);
    if short_seconds < 60. {
        return format!("{}s", trimmed_fixed(short_seconds, digits as usize));
    }
    let minutes = seconds / 60.;
    let minute_digits = if minutes >= 10. { 1i32 } else { 2 };
    let short_minutes = round_to(minutes, minute_digits);
    if short_minutes < 60. {
        return format!("{}m", trimmed_fixed(short_minutes, minute_digits as usize));
    }
    format!("{}h", trimmed_fixed(round_to(seconds / 3_600., 2), 2))
}

pub fn format_duration_micros(value: u64) -> String {
    if value < 1_000 {
        return format!("{} µs", value);
    }
    if value < 1_000_000 {
        return format!("{} ms", format_duration_seconds(value as f64 / 1_000.));
    }
    format!("{} s", format_duration_seconds(value as f64 / 1_000_000.))
}

pub fn format_duration_seconds(value: f64) -> String {
    let rounded = round_to(value, 2);
    trimmed_fixed(rounded, if rounded.fract() == 0. { 0 } else { 2 })
}

fn round_to(value: f64, digits: i32) -> f64 {
    let factor = 10_f64.powi(digits);
    (value * factor).round() / factor
}

fn trimmed_fixed(value: f64, digits: usize) -> String {
    let mut formatted = format!("{value:.digits$}");
    if formatted.contains('.') {
        while formatted.ends_with('0') {
            formatted.pop();
        }
        if formatted.ends_with('.') {
            formatted.pop();
        }
    }
    formatted
}

pub fn format_rate(bytes_per_second: f64) -> String {
    format!(
        "{}/s",
        crate::clone_flow::format_bytes(bytes_per_second.max(0.).round() as u64)
    )
}

pub fn format_process_name(process: &ResourceTelemetryProcess) -> String {
    if !process.name.trim().is_empty() {
        return process.name.clone();
    }
    let first = process
        .command
        .split_whitespace()
        .next()
        .unwrap_or(process.command.as_str())
        .trim_matches(|character| character == '\'' || character == '"');
    first
        .rsplit(['/', '\\'])
        .find(|segment| !segment.is_empty())
        .unwrap_or(first)
        .to_owned()
}

pub fn category_label(category: &str) -> &'static str {
    match category {
        "server" => "Server",
        "server-child" => "Backend child",
        "provider-root" => "Provider",
        "terminal-root" => "Terminal",
        "electron-main" => "Electron main",
        "electron-renderer" => "Renderer",
        "electron-gpu" => "GPU",
        "electron-utility" => "Electron utility",
        "resource-monitor" => "Monitor",
        "unknown-t3" => "T3 process",
        _ => "Unknown",
    }
}

pub fn io_semantics_label(semantics: &str) -> &'static str {
    match semantics {
        "storage" => "Storage bytes",
        "logical" => "Logical bytes",
        "all-io" => "All I/O bytes",
        _ => "Unavailable",
    }
}

pub fn native_unavailable(snapshot: Option<&ResourceTelemetrySnapshot>) -> bool {
    snapshot.is_some_and(|snapshot| snapshot.health.native.status == "unavailable")
}

pub fn should_show_retry(snapshot: Option<&ResourceTelemetrySnapshot>, error: bool) -> bool {
    match snapshot.map(|snapshot| snapshot.health.native.status.as_str()) {
        None => error,
        Some("degraded" | "unavailable" | "stopped") => true,
        _ => false,
    }
}

pub fn can_signal_process(process: &ResourceTelemetryProcess) -> bool {
    matches!(
        process.category.as_str(),
        "server-child" | "provider-root" | "terminal-root"
    )
}

pub fn process_identity_key(process: &ResourceTelemetryProcess) -> String {
    format!(
        "{}:{}",
        process.identity.pid, process.identity.start_time_ms
    )
}

pub fn visible_processes<'a>(
    processes: &'a [ResourceTelemetryProcess],
    collapsed: &std::collections::HashSet<String>,
) -> Vec<&'a ResourceTelemetryProcess> {
    let mut children_by_parent: std::collections::HashMap<u64, Vec<&ResourceTelemetryProcess>> =
        std::collections::HashMap::new();
    for process in processes {
        children_by_parent
            .entry(process.ppid)
            .or_default()
            .push(process);
    }
    let mut hidden = std::collections::HashSet::new();
    for process in processes {
        if !collapsed.contains(&process_identity_key(process)) {
            continue;
        }
        let mut stack = vec![process.identity.pid];
        while let Some(parent) = stack.pop() {
            for child in children_by_parent.get(&parent).into_iter().flatten() {
                if child.depth == 0 {
                    continue;
                }
                let key = process_identity_key(child);
                if hidden.insert(key) {
                    stack.push(child.identity.pid);
                }
            }
        }
    }
    processes
        .iter()
        .filter(|process| !hidden.contains(&process_identity_key(process)))
        .collect()
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryProcessIdentity {
    pub pid: u64,
    pub start_time_ms: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryProcess {
    pub identity: ResourceTelemetryProcessIdentity,
    pub ppid: u64,
    pub child_pids: Vec<u64>,
    pub depth: u64,
    pub name: String,
    pub command: String,
    pub status: String,
    pub category: String,
    #[serde(default)]
    pub electron_type: Option<String>,
    #[serde(default)]
    pub electron_service_name: Option<String>,
    pub cpu_percent: f64,
    pub cpu_time_ms: u64,
    pub resident_bytes: u64,
    pub peak_resident_bytes: u64,
    pub virtual_bytes: u64,
    pub io_read_bytes: u64,
    pub io_write_bytes: u64,
    pub io_read_bytes_per_second: f64,
    pub io_write_bytes_per_second: f64,
    pub io_semantics: String,
    #[serde(default)]
    pub idle_wakeups_per_second: Option<f64>,
    pub run_time_ms: u64,
    pub first_seen_at: String,
    pub last_seen_at: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryAggregate {
    pub process_count: u64,
    pub current_cpu_percent: f64,
    pub cpu_time_ms: u64,
    pub current_rss_bytes: u64,
    pub peak_rss_bytes: u64,
    pub io_read_bytes: u64,
    pub io_write_bytes: u64,
    pub io_read_bytes_per_second: f64,
    pub io_write_bytes_per_second: f64,
    pub process_starts: u64,
    pub process_exits: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryGroups {
    pub backend: ResourceTelemetryAggregate,
    pub electron: ResourceTelemetryAggregate,
    pub monitor: ResourceTelemetryAggregate,
    pub all_t3: ResourceTelemetryAggregate,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HostPowerSnapshot {
    pub source: String,
    pub idle: String,
    pub idle_seconds: Option<f64>,
    pub locked: String,
    pub suspended: bool,
    pub on_battery: String,
    pub low_power_mode: String,
    pub thermal_state: String,
    pub stale: bool,
    pub updated_at: String,
}

impl Default for HostPowerSnapshot {
    fn default() -> Self {
        Self {
            source: "unknown".to_owned(),
            idle: "unknown".to_owned(),
            idle_seconds: None,
            locked: "unknown".to_owned(),
            suspended: false,
            on_battery: "unknown".to_owned(),
            low_power_mode: "unknown".to_owned(),
            thermal_state: "unknown".to_owned(),
            stale: false,
            updated_at: String::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetrySourceHealth {
    pub status: String,
    #[serde(default, deserialize_with = "effect_option")]
    pub last_sample_at: Option<String>,
    #[serde(default, deserialize_with = "effect_option")]
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryHealth {
    pub native: ResourceTelemetrySourceHealth,
    pub desktop: ResourceTelemetrySourceHealth,
    #[serde(default, deserialize_with = "effect_option")]
    pub sidecar_version: Option<String>,
    #[serde(default, deserialize_with = "effect_option")]
    pub sidecar_pid: Option<u64>,
    pub restart_count: u64,
    pub collection_duration_micros: u64,
    pub scanned_process_count: u64,
    pub retained_process_count: u64,
    pub inaccessible_process_count: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceAttributionEntry {
    pub component: String,
    pub operation: String,
    pub logical_read_bytes: u64,
    pub logical_write_bytes: u64,
    pub count: u64,
    pub duration_ms: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceAttributionSnapshot {
    pub read_at: String,
    pub entries: Vec<ResourceAttributionEntry>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetrySnapshot {
    pub read_at: String,
    pub sample_interval_ms: u64,
    pub processes: Vec<ResourceTelemetryProcess>,
    pub groups: ResourceTelemetryGroups,
    pub power: HostPowerSnapshot,
    #[serde(default, deserialize_with = "effect_option")]
    pub speed_limit_percent: Option<f64>,
    pub attribution: ResourceAttributionSnapshot,
    pub health: ResourceTelemetryHealth,
}

impl ResourceTelemetrySnapshot {
    pub fn decode(value: &Value) -> Result<Self, ()> {
        serde_json::from_value(value.clone()).map_err(|_| ())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryHistoryBucket {
    pub started_at: String,
    pub ended_at: String,
    pub avg_cpu_percent: f64,
    pub max_cpu_percent: f64,
    pub max_rss_bytes: u64,
    pub io_read_bytes: u64,
    pub io_write_bytes: u64,
    pub max_process_count: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryProcessSummary {
    pub identity: ResourceTelemetryProcessIdentity,
    pub ppid: u64,
    pub depth: u64,
    pub name: String,
    pub command: String,
    pub category: String,
    pub first_seen_at: String,
    pub last_seen_at: String,
    pub current_cpu_percent: f64,
    pub avg_cpu_percent: f64,
    pub max_cpu_percent: f64,
    pub cpu_time_ms: u64,
    pub current_rss_bytes: u64,
    pub peak_rss_bytes: u64,
    pub io_read_bytes: u64,
    pub io_write_bytes: u64,
    pub io_semantics: String,
    pub sample_count: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryHistory {
    pub read_at: String,
    pub window_ms: u64,
    pub bucket_ms: u64,
    pub sample_interval_ms: u64,
    pub retained_sample_count: u64,
    pub buckets: Vec<ResourceTelemetryHistoryBucket>,
    pub top_processes: Vec<ResourceTelemetryProcessSummary>,
    pub health: ResourceTelemetryHealth,
    #[serde(default)]
    pub incremental: Option<bool>,
}

impl ResourceTelemetryHistory {
    pub fn decode(value: &Value) -> Result<Self, ()> {
        serde_json::from_value(value.clone()).map_err(|_| ())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryRetryResult {
    pub accepted: bool,
    pub snapshot: ResourceTelemetrySnapshot,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServerSignalProcessResult {
    pub pid: u64,
    pub signal: String,
    pub signaled: bool,
    #[serde(default, deserialize_with = "effect_option")]
    pub message: Option<String>,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_match_the_web_status_and_duration_rules() {
        assert_eq!(format_history_window(5 * 60_000), "5m");
        assert_eq!(format_history_window(60 * 60_000), "1h");
        assert_eq!(format_sampling_status(0), "Sampling on demand");
        assert_eq!(format_sampling_status(500), "Sampling every 500 ms");
        assert_eq!(format_sampling_status(1_000), "Sampling every 1 second");
        assert_eq!(format_duration_micros(999), "999 µs");
        assert_eq!(format_duration_micros(1_500), "1.5 ms");
        assert_eq!(format_duration_seconds(1.5), "1.5");
        assert_eq!(format_cpu_time(59.97), "1m");
        assert_eq!(format_cpu_time(61.), "1.02m");
    }

    #[test]
    fn decodes_the_real_snapshot_contract() {
        let snapshot = ResourceTelemetrySnapshot::decode(&snapshot_json()).expect("snapshot");
        assert_eq!(snapshot.groups.all_t3.process_count, 3);
        assert_eq!(snapshot.speed_limit_percent, Some(80.));
        assert_eq!(snapshot.health.sidecar_version.as_deref(), Some("1.2.3"));
        assert_eq!(snapshot.health.native.last_error, None);
        assert_eq!(snapshot.processes[0].identity.pid, 42);
    }

    #[test]
    fn unsupported_native_telemetry_is_explicit() {
        let mut value = snapshot_json();
        value["health"]["native"]["status"] = json!("unavailable");
        let snapshot = ResourceTelemetrySnapshot::decode(&value).expect("snapshot");
        assert!(native_unavailable(Some(&snapshot)));
        assert!(should_show_retry(Some(&snapshot), false));
        assert_eq!(io_semantics_label("unavailable"), "Unavailable");
    }

    #[test]
    fn collapsing_a_process_hides_only_its_descendants() {
        let value = snapshot_json();
        let snapshot = ResourceTelemetrySnapshot::decode(&value).expect("snapshot");
        let mut collapsed = std::collections::HashSet::new();
        collapsed.insert(process_identity_key(&snapshot.processes[0]));
        let visible = visible_processes(&snapshot.processes, &collapsed);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].identity.pid, 42);
    }

    pub(crate) fn snapshot_json() -> Value {
        json!({
            "readAt": "2026-05-05T10:00:00.000Z",
            "sampleIntervalMs": 1000,
            "processes": [
                {
                    "identity": {"pid": 42, "startTimeMs": 1000},
                    "ppid": 1,
                    "childPids": [43],
                    "depth": 0,
                    "name": "t3-server",
                    "command": "/usr/local/bin/t3-server --port 3000",
                    "status": "running",
                    "category": "server",
                    "cpuPercent": 12.5,
                    "cpuTimeMs": 4000,
                    "residentBytes": 1048576,
                    "peakResidentBytes": 2097152,
                    "virtualBytes": 4194304,
                    "ioReadBytes": 512,
                    "ioWriteBytes": 1024,
                    "ioReadBytesPerSecond": 128.0,
                    "ioWriteBytesPerSecond": 256.0,
                    "ioSemantics": "storage",
                    "runTimeMs": 9000,
                    "firstSeenAt": "2026-05-05T09:59:51.000Z",
                    "lastSeenAt": "2026-05-05T10:00:00.000Z"
                },
                {
                    "identity": {"pid": 43, "startTimeMs": 1100},
                    "ppid": 42,
                    "childPids": [],
                    "depth": 1,
                    "name": "provider",
                    "command": "provider --serve",
                    "status": "running",
                    "category": "provider-root",
                    "cpuPercent": 3.0,
                    "cpuTimeMs": 1000,
                    "residentBytes": 524288,
                    "peakResidentBytes": 524288,
                    "virtualBytes": 1048576,
                    "ioReadBytes": 128,
                    "ioWriteBytes": 256,
                    "ioReadBytesPerSecond": 32.0,
                    "ioWriteBytesPerSecond": 64.0,
                    "ioSemantics": "logical",
                    "runTimeMs": 8000,
                    "firstSeenAt": "2026-05-05T09:59:52.000Z",
                    "lastSeenAt": "2026-05-05T10:00:00.000Z"
                },
                {
                    "identity": {"pid": 99, "startTimeMs": 900},
                    "ppid": 42,
                    "childPids": [],
                    "depth": 1,
                    "name": "terminal",
                    "command": "zsh",
                    "status": "running",
                    "category": "terminal-root",
                    "cpuPercent": 0.5,
                    "cpuTimeMs": 500,
                    "residentBytes": 262144,
                    "peakResidentBytes": 262144,
                    "virtualBytes": 524288,
                    "ioReadBytes": 0,
                    "ioWriteBytes": 0,
                    "ioReadBytesPerSecond": 0.0,
                    "ioWriteBytesPerSecond": 0.0,
                    "ioSemantics": "unavailable",
                    "runTimeMs": 7000,
                    "firstSeenAt": "2026-05-05T09:59:53.000Z",
                    "lastSeenAt": "2026-05-05T10:00:00.000Z"
                }
            ],
            "groups": {
                "backend": aggregate_json(2),
                "electron": aggregate_json(0),
                "monitor": aggregate_json(1),
                "allT3": aggregate_json(3)
            },
            "power": {
                "source": "electron-main",
                "idle": "false",
                "idleSeconds": 12.0,
                "locked": "false",
                "suspended": false,
                "onBattery": "false",
                "lowPowerMode": "true",
                "thermalState": "fair",
                "stale": false,
                "updatedAt": "2026-05-05T10:00:00.000Z"
            },
            "speedLimitPercent": {"_tag": "Some", "value": 80.0},
            "attribution": {
                "readAt": "2026-05-05T10:00:00.000Z",
                "entries": [{
                    "component": "sqlite",
                    "operation": "append",
                    "logicalReadBytes": 2048,
                    "logicalWriteBytes": 4096,
                    "count": 7,
                    "durationMs": 12
                }]
            },
            "health": {
                "native": {
                    "status": "healthy",
                    "lastSampleAt": {"_tag": "Some", "value": "2026-05-05T10:00:00.000Z"},
                    "lastError": {"_tag": "None"}
                },
                "desktop": {
                    "status": "healthy",
                    "lastSampleAt": {"_tag": "Some", "value": "2026-05-05T10:00:00.000Z"},
                    "lastError": {"_tag": "None"}
                },
                "sidecarVersion": {"_tag": "Some", "value": "1.2.3"},
                "sidecarPid": {"_tag": "Some", "value": 777},
                "restartCount": 1,
                "collectionDurationMicros": 1500,
                "scannedProcessCount": 100,
                "retainedProcessCount": 3,
                "inaccessibleProcessCount": 2
            }
        })
    }

    fn aggregate_json(process_count: u64) -> Value {
        json!({
            "processCount": process_count,
            "currentCpuPercent": 16.5,
            "cpuTimeMs": 5000,
            "currentRssBytes": 1835008,
            "peakRssBytes": 2621440,
            "ioReadBytes": 640,
            "ioWriteBytes": 1280,
            "ioReadBytesPerSecond": 160.0,
            "ioWriteBytesPerSecond": 320.0,
            "processStarts": 4,
            "processExits": 1
        })
    }
}
