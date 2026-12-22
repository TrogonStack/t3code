use crate::{
    net::UsageReport,
    usage_data::{CONTRACT_VERSION, Window, enumerate_days},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

fn folder(base: &str) -> Option<PathBuf> {
    let name = hex::encode(Sha256::digest(base.as_bytes()));
    #[cfg(test)]
    if base.starts_with("usage-test:") {
        return Some(std::env::temp_dir().join(name));
    }
    if !cfg!(all(target_os = "ios", not(test))) {
        return None;
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    Some(home.join("Library/Application Support/Usage").join(name))
}

fn file(base: &str, since: &str, until: &str) -> Option<PathBuf> {
    let days = enumerate_days(since, until).len();
    Some(folder(base)?.join(format!("{days}.json")))
}

/// Keeps the last settled daily totals of one environment, one file per window length.
pub fn save(base: &str, summary: &Value) {
    let (Some(since), Some(until)) = (summary["sinceDay"].as_str(), summary["untilDay"].as_str())
    else {
        return;
    };
    let Some(path) = file(base, since, until) else {
        return;
    };
    if let Some(folder) = path.parent()
        && fs::create_dir_all(folder).is_ok()
        && let Ok(bytes) = serde_json::to_vec(summary)
    {
        let _ = crate::outbox::write(&path, &bytes);
    }
}

pub fn load(base: &str, window: &Window) -> Option<UsageReport> {
    if window.hourly {
        return None;
    }
    let bytes = fs::read(file(base, &window.since_day, &window.until_day)?).ok()?;
    let summary: Value = serde_json::from_slice(&bytes).ok()?;
    if summary["contractVersion"] != CONTRACT_VERSION
        || summary["sinceDay"] != *window.since_day
        || summary["untilDay"] != *window.until_day
        || summary["timeZone"] != *window.time_zone
    {
        return None;
    }
    UsageReport::decode(&summary).ok().map(|report| *report)
}

pub fn forget(base: &str) {
    if let Some(folder) = folder(base) {
        let _ = fs::remove_dir_all(folder);
    }
}
