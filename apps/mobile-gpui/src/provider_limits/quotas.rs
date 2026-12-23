use super::{Owner, remote_hub};
use crate::usage::{Limits, Window, parse_timestamp};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub key: String,
    pub label: String,
    pub accounts: Vec<Account>,
    checked_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub label: String,
    pub windows: Vec<Window>,
}

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

impl Source {
    pub fn decode(owner: Owner, source: &Value) -> Option<Self> {
        if source["kind"] != "http" {
            return None;
        }
        let id = nonempty(&source["id"])?;
        let accounts: Vec<_> = source["quotaAccounts"]
            .as_array()?
            .iter()
            .filter_map(|account| {
                nonempty(&account["id"])?;
                let windows = account["windows"].as_array()?;
                let decoded = Limits::decode(account)?.windows;
                // HttpQuotaAccount requires a complete set of valid windows. A bad
                // account must not hide its valid siblings in the same snapshot.
                if decoded.len() != windows.len()
                    || decoded.iter().zip(windows).any(|(window, raw)| {
                        window.id.trim().is_empty()
                            || window.label.trim().is_empty()
                            || !(0.0..=100.0).contains(&window.used_percent)
                            || (raw.get("resetsAt").is_some() && window.resets_at.is_none())
                    })
                {
                    return None;
                }
                Some(Account {
                    label: nonempty(&account["label"])?.to_owned(),
                    windows: decoded,
                })
            })
            .collect();
        if accounts.is_empty() {
            return None;
        }
        Some(Self {
            key: source["endpoint"]
                .as_str()
                .and_then(remote_hub)
                .unwrap_or_else(|| format!("{owner}:{id}")),
            label: nonempty(&source["label"])?.to_owned(),
            accounts,
            checked_at: parse_timestamp(source["checkedAt"].as_str()?)?,
        })
    }
}

pub fn collect<'a>(
    selected_count: usize,
    reports: impl Iterator<Item = (&'a str, &'a Source)>,
) -> Vec<Source> {
    // Keep the first position and the freshest whole report. A shared endpoint
    // can have different account lists on either side of a refresh.
    let mut positions = HashMap::new();
    let mut rows: Vec<(&Source, Option<&str>)> = Vec::new();
    for (environment, report) in reports {
        let index = *positions.entry(report.key.as_str()).or_insert(rows.len());
        if let Some((current, single_environment)) = rows.get_mut(index) {
            if *single_environment != Some(environment) {
                *single_environment = None;
            }
            if report.checked_at > current.checked_at {
                *current = report;
            }
        } else {
            rows.push((report, Some(environment)));
        }
    }
    rows.into_iter()
        .map(|(report, environment)| {
            let mut source = report.clone();
            if selected_count > 1
                && let Some(name) = environment
            {
                source.label = format!("{name} · {}", source.label);
            }
            source
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(owner: Owner, endpoint: &str, at: &str, used: u32) -> Source {
        Source::decode(
            owner,
            &json!({
                "id":"gateway", "kind":"http", "label":"Gateway", "endpoint":endpoint,
                "checkedAt":at, "accounts":[], "quotaAccounts":[{
                    "id":"a", "label":"Team", "windows":[{
                        "id":"week", "kind":"weekly", "label":"Weekly", "usedPercent":used
                    }]
                }]
            }),
        )
        .unwrap()
    }

    #[test]
    fn usage_quotas_drop_only_the_account_with_bad_or_incomplete_data() {
        let window = json!({"id":"week","kind":"weekly","label":"Weekly","usedPercent":42});
        let source = json!({
            "id":"gateway", "kind":"http", "label":"Gateway", "checkedAt":"2026-09-03T11:30:00Z",
            "quotaAccounts":[
                {"label":"Missing id", "windows":[window]},
                {"id":"bad", "label":"Partial", "windows":[window, {"kind":"future"}]},
                {"id":"ok", "label":"Valid", "windows":[window]}
            ]
        });
        let decoded = Source::decode(1, &source).unwrap();
        assert_eq!(decoded.accounts.len(), 1);
        assert_eq!(decoded.accounts[0].label, "Valid");
    }

    #[test]
    fn usage_quotas_share_only_the_same_remote_path_and_keep_the_first_freshest_report() {
        let endpoint = "https://gateway.test/quota";
        let before = "2026-09-03T11:00:00Z";
        let at = "2026-09-03T11:30:00Z";
        let old = report(1, endpoint, before, 40);
        let separate = report(1, "https://gateway.test/other", before, 10);
        let latest = report(2, endpoint, at, 70);
        let tie = report(3, endpoint, at, 80);
        let cards = collect(
            3,
            [
                ("Laptop", &old),
                ("Laptop", &separate),
                ("Desktop", &latest),
                ("Third", &tie),
            ]
            .into_iter(),
        );
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0], latest);
        assert_eq!(cards[0].accounts[0].windows[0].remaining_percent(), 30);
        assert_eq!(cards[1].label, "Laptop · Gateway");
        assert!(!cards[0].key.contains("gateway.test"));
    }

    #[test]
    fn usage_quotas_keep_machine_local_sources_separate_and_relabel_after_filtering() {
        for endpoint in ["http://localhost/quota", "http://[::1]/quota", ""] {
            let at = "2026-09-03T11:30:00Z";
            let first = report(1, endpoint, at, 10);
            let second = report(2, endpoint, at, 30);
            let cards = collect(2, [("Laptop", &first), ("Desktop", &second)].into_iter());
            assert_eq!(cards.len(), 2);
            assert_eq!(cards[0].label, "Laptop · Gateway");
            assert_eq!(cards[1].label, "Desktop · Gateway");
            assert_eq!(collect(1, [("Desktop", &second)].into_iter()), [second]);
        }
    }
}
