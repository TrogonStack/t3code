use crate::usage_data::{self, Bucket, Provider, Source, SourceStatus, Summary};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, hash_map::Entry};

pub struct UsageReport {
    pub merged: usage_data::Merged,
    pub notices: Vec<String>,
    pub refreshing: bool,
    scan: Option<Scan>,
}

impl UsageReport {
    pub fn decode(value: &Value) -> Result<Box<Self>, String> {
        let summary = usage_data::Summary::decode(value)
            .ok_or("The server returned an invalid usage summary.")?;
        let mut notices = usage_data::source_messages(&summary.sources);
        if summary.sources.iter().any(|source| source.has_action)
            || value["accessRequests"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        {
            notices
                .push("Some providers need permission. Review usage access on this server.".into());
        }
        if value["pricing"]["status"] == "unavailable" {
            notices.push("Pricing is unavailable. Costs may be incomplete.".into());
        }
        let scan = Scan::new(summary, value);
        // A single machine can also see one source through two mounts.
        let merged = if scan.summary.sources.len() > 1 && !scan.aliases.is_empty() {
            let mut claimed = claim_sources(&[("", &scan)], &mut notices);
            claimed.contract_version = scan.summary.contract_version;
            usage_data::merge(&claimed)
        } else {
            usage_data::merge(&scan.summary)
        };
        if let Some(mismatch) = merged.mismatch {
            return Err(usage_data::contract_mismatch_message("Server", mismatch));
        }
        Ok(Box::new(Self {
            merged,
            notices,
            refreshing: scan.summary.refreshing(),
            scan: Some(scan),
        }))
    }

    /// Pass individual server replies in environment ID order to break equal-time ties.
    pub fn combine(reports: &[(&str, &Self)]) -> Self {
        let mut notices = Vec::new();
        let mut scans = Vec::new();
        for &(label, report) in reports {
            notices.extend(report.notices.iter().map(|text| format!("{label}: {text}")));
            if let Some(scan) = &report.scan {
                scans.push((label, scan));
            }
        }
        let summary = claim_sources(&scans, &mut notices);
        Self {
            merged: usage_data::merge(&summary),
            notices,
            refreshing: reports.iter().any(|(_, report)| report.refreshing),
            scan: None,
        }
    }
}

struct Scan {
    summary: Summary,
    read_at: i64,
    model_filter: Option<Value>,
    aliases: Vec<(usize, String)>,
}

impl Scan {
    fn new(summary: Summary, value: &Value) -> Self {
        // The shared desktop decoder drops unknown source rows, so match fingerprints by value.
        let aliases = value["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let key = &row["fingerprint"];
                let physical = key["physicalSourceId"]
                    .as_str()
                    .filter(|id| !id.is_empty())?;
                let index = summary.sources.iter().position(|source| {
                    key["provider"] == source.provider.wire()
                        && key["resolvedHomePath"] == source.home
                        && key["hostId"] == source.host_id
                        && key["volumeId"] == source.volume_id
                })?;
                Some((index, physical.to_owned()))
            })
            .collect();
        Self {
            summary,
            read_at: value["readAt"]
                .as_str()
                .and_then(crate::usage::parse_timestamp)
                .unwrap_or_default(),
            model_filter: value.get("modelFilter").cloned(),
            aliases,
        }
    }

    fn buckets_for(&self, source: &Source) -> impl Iterator<Item = (usize, &Bucket)> {
        let only = self
            .summary
            .sources
            .iter()
            .filter(|s| s.provider == source.provider)
            .count()
            == 1;
        self.summary
            .buckets
            .iter()
            .enumerate()
            .filter(move |(_, bucket)| {
                bucket.provider == source.provider
                    && bucket
                        .source_path
                        .as_ref()
                        .map_or(only, |path| path == &source.home)
            })
    }
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Identity<'a> {
    Legacy(&'a str, Provider, &'a str, &'a str),
    Physical(Provider, &'a str),
}

impl<'a> Identity<'a> {
    fn legacy(source: &'a Source) -> Self {
        Self::Legacy(
            &source.host_id,
            source.provider,
            &source.home,
            &source.volume_id,
        )
    }

    fn root(mut self, aliases: &HashMap<Self, Self>) -> Self {
        while let Some(parent) = aliases.get(&self) {
            self = *parent;
        }
        self
    }
}

fn cell(bucket: &Bucket) -> (&str, Option<&str>, &str) {
    (&bucket.day, bucket.hour_start.as_deref(), &bucket.model)
}

fn claim_sources(scans: &[(&str, &Scan)], notices: &mut Vec<String>) -> Summary {
    let mut aliases = HashMap::new();
    let mut readings = Vec::new();
    for (index, &(_, scan)) in scans.iter().enumerate() {
        for (position, physical) in &scan.aliases {
            let source = &scan.summary.sources[*position];
            let legacy = Identity::legacy(source).root(&aliases);
            let physical = Identity::Physical(source.provider, physical).root(&aliases);
            if legacy != physical {
                aliases.insert(legacy, physical);
            }
        }
        for source in &scan.summary.sources {
            let rank = match source.status {
                SourceStatus::Ok => 0,
                SourceStatus::Partial => 1,
                SourceStatus::Failed => 2,
                SourceStatus::Missing => continue,
            };
            readings.push((rank, index, scan, source));
        }
    }
    readings.sort_by_key(|(rank, _, scan, _)| (*rank, Reverse(scan.read_at)));

    let mut sources: Vec<Source> = Vec::new();
    let mut owners = HashMap::new();
    let mut owned = HashSet::new();
    let mut supplemental = HashSet::new();
    let mut seen = HashMap::new();
    let mut duplicates = Vec::new();
    for (_, index, scan, source) in readings {
        let key = Identity::legacy(source).root(&aliases);
        let (position, owner, original) = match owners.entry(key) {
            Entry::Vacant(slot) => {
                slot.insert((sources.len(), scan, source));
                sources.push(source.clone());
                owned.insert((index, source.provider, Some(source.home.as_str())));
                owned.insert((index, source.provider, None));
                continue;
            }
            Entry::Occupied(slot) => *slot.get(),
        };
        if !scans[index].0.is_empty() {
            duplicates.push(format!("{}: {}", scans[index].0, source.home));
        }
        // A later partial scan can only add previously absent cells under the same model filter.
        if source.status != SourceStatus::Partial
            || original.status != SourceStatus::Ok
            || scan.read_at <= owner.read_at
            || scan.model_filter != owner.model_filter
        {
            continue;
        }
        let cells = seen.entry(key).or_insert_with(|| {
            owner
                .buckets_for(original)
                .map(|(_, b)| cell(b))
                .collect::<HashSet<_>>()
        });
        for (row, bucket) in scan.buckets_for(source) {
            if cells.insert(cell(bucket)) {
                supplemental.insert((index, row));
                let sessions = &mut sources[position].distinct_sessions;
                *sessions = sessions.max(source.distinct_sessions);
            }
        }
    }
    if !duplicates.is_empty() {
        notices.push(format!(
            "Counted once across environments sharing a transcript directory: {}",
            duplicates.join(", ")
        ));
    }
    let mut buckets = Vec::new();
    for (index, (_, scan)) in scans.iter().enumerate() {
        for (row, bucket) in scan.summary.buckets.iter().enumerate() {
            if owned.contains(&(index, bucket.provider, bucket.source_path.as_deref())) {
                buckets.push(bucket.clone());
            } else if supplemental.contains(&(index, row)) {
                // A second mount can have a different path from the winning source.
                buckets.push(Bucket {
                    source_path: None,
                    ..bucket.clone()
                });
            }
        }
    }
    Summary {
        contract_version: usage_data::CONTRACT_VERSION,
        time_zone: scans
            .first()
            .map(|(_, scan)| scan.summary.time_zone.clone())
            .unwrap_or_default(),
        buckets,
        sources,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn usage_combines_aliased_sources_and_only_supplements_missing_cells() {
        let scan = |home: &str, day: u8, status: &str, costs: &[u8]| {
            let buckets = costs.iter().enumerate().map(|(i, cost)| json!({
                "provider":"codex","sourcePath":home,"model":"mini","day":format!("2026-01-0{}",i+1),
                "totals":{"uncachedInputTokens":cost,"cachedInputTokens":0,"cacheCreationTokens":0,
                    "outputTokens":0,"reasoningTokens":0},"costUsd":cost,"cacheSavingsUsd":0,
                "costSource":"modelPriced","records":1,"unpricedRecords":0,"sessions":1
            })).collect::<Vec<_>>();
            json!({
                "contractVersion":6,"readAt":format!("2026-01-0{day}T00:00:00Z"),"timeZone":"UTC",
                "sinceDay":"2026-01-01","untilDay":"2026-01-02","scanDurationMs":0,
                "pricing":{"status":"fresh","source":"fixture","fetchedAt":null,"knownModels":1},
                "sources":[{"fingerprint":{"hostId":"host","provider":"codex","resolvedHomePath":home,
                    "volumeId":home,"physicalSourceId":"shared"},"status":status,"scannedFiles":1,
                    "skippedFiles":0,"malformedRecords":0,"distinctSessions":costs.len(),"message":null}],
                "buckets":buckets
            })
        };
        let mut mounted = scan("first", 1, "ok", &[10]);
        let complete = UsageReport::decode(&mounted).unwrap();
        let other = scan("alias", 1, "ok", &[10]);
        for key in ["sources", "buckets"] {
            mounted[key]
                .as_array_mut()
                .unwrap()
                .push(other[key][0].clone());
        }
        assert_eq!(
            UsageReport::decode(&mounted).unwrap().merged,
            complete.merged
        );
        let mut partial = scan("alias", 2, "partial", &[4, 3]);
        let mut legacy = scan("first", 1, "failed", &[7]);
        legacy["sources"][0]["fingerprint"]
            .as_object_mut()
            .unwrap()
            .remove("physicalSourceId");
        let legacy = UsageReport::decode(&legacy).unwrap();
        let merge = |value: &Value| {
            let newer = UsageReport::decode(value).unwrap();
            UsageReport::combine(&[("B", &newer), ("A", &complete), ("C", &legacy)]).merged
        };
        let merged = merge(&partial);
        assert_eq!(
            (merged.cost, merged.total_tokens, merged.sessions),
            (13., 13., 2.)
        );
        assert_eq!(merged.daily[1].cost, 3.);
        partial["modelFilter"] = json!({"exclude":[{"model":"mini"}]});
        assert_eq!(merge(&partial), complete.merged);
    }
}
