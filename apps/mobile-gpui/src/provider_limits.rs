use crate::{
    net::Owner,
    usage::{Limits, Reason},
    usage_limits::{Account, Native, Origin, SourceAccount},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::{Host, Url};

pub mod quotas;

pub enum Change {
    Providers(Vec<Native>),
    Sources(Sources),
    Refreshed,
}

#[derive(Default, PartialEq)]
pub struct Sources {
    pub accounts: Vec<SourceAccount>,
    pub quotas: Vec<quotas::Source>,
    pub notices: Vec<String>,
}

// Config snapshots and provider updates never contain the separate source feed.
// In particular, a late settings snapshot must not erase the hub accounts.
pub fn decode_change(owner: Owner, event: &Value) -> Option<Change> {
    let payload = &event["payload"];
    let config = match event["type"].as_str()? {
        "snapshot" => &event["config"],
        "providerStatuses" => payload,
        "usageLimitSourcesUpdated" => {
            let mut sources = Sources::default();
            for source in payload["sources"].as_array()? {
                sources.append(owner, source);
            }
            return Some(Change::Sources(sources));
        }
        _ => return None,
    };
    let mut providers = decode_limits(config)?;
    for provider in &mut providers {
        provider.instance_id = format!("{owner}:{}", provider.instance_id);
    }
    Some(Change::Providers(providers))
}

// Only a remote, canonical hub endpoint identifies the same anonymous accounts
// across machines. Keep the endpoint itself out of the UI and account keys.
fn remote_hub(endpoint: &str) -> Option<String> {
    let url = Url::parse(endpoint).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let local = match url.host()? {
        Host::Domain(host) => {
            let host = host.trim_end_matches('.');
            matches!(host, "localhost" | "*") || host.ends_with(".localhost")
        }
        Host::Ipv4(ip) => ip.is_loopback() || ip.is_unspecified(),
        Host::Ipv6(ip) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_loopback() || v4.is_unspecified())
        }
    };
    (!local).then(|| hex::encode(Sha256::digest(url.as_str().as_bytes())))
}

impl Sources {
    fn append(&mut self, owner: Owner, source: &Value) {
        if let Some(quota) = quotas::Source::decode(owner, source) {
            self.quotas.push(quota);
        }
        let (Some(source_id), Some(accounts)) =
            (source["id"].as_str(), source["accounts"].as_array())
        else {
            return;
        };
        let hub = source["endpoint"]
            .as_str()
            .and_then(remote_hub)
            .unwrap_or_else(|| format!("{owner}:{source_id}"));
        let label = source["label"].as_str().unwrap_or("Usage source");
        if source["error"].is_string() {
            self.notices
                .push(format!("{label}: Could not refresh limits."));
        } else if accounts.is_empty() && source["kind"] != "http" {
            self.notices.push(format!("{label}: No accounts reported."));
        }
        for item in accounts {
            let (Some(id), Some(driver), Some(limits)) = (
                item["id"].as_str(),
                item["driver"].as_str(),
                Limits::decode(&item["usageLimits"]),
            ) else {
                continue;
            };
            let email = item["email"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned);
            let workspace_id = item["workspaceId"].as_str().map(str::to_owned);
            let name = id
                .rsplit_once('.')
                .filter(|(_, ext)| ext.eq_ignore_ascii_case("json"))
                .map_or(id, |(name, _)| name);
            if matches!(limits.unavailable, Some((Reason::ProbeFailed, _))) {
                let message = format!("{label}: Could not read some {driver} limits.");
                if !self.notices.contains(&message) {
                    self.notices.push(message);
                }
            }
            self.accounts.push(SourceAccount {
                account: Account {
                    key: format!(
                        "source:{hub}:{driver}:{id}:{}",
                        workspace_id.as_deref().unwrap_or_default()
                    ),
                    driver: driver.to_owned(),
                    display_name: email.is_none().then(|| name.to_owned()),
                    email,
                    plan: item["plan"].as_str().map(str::to_owned),
                    accent_color: None,
                    origins: vec![Origin::Source {
                        owner,
                        label: label.to_owned(),
                        source_id: source_id.to_owned(),
                        account_id: id.to_owned(),
                        checked_at: limits.checked_at,
                        next_credit_id: item["usageLimits"]["resetCredits"]["nextCreditId"]
                            .as_str()
                            .filter(|id| !id.is_empty())
                            .map(str::to_owned),
                    }],
                    redeem: None,
                    limits,
                },
                workspace_id,
            });
        }
    }
}

pub(crate) fn decode_limits(reply: &Value) -> Option<Vec<Native>> {
    let providers = reply["providers"].as_array()?;
    Some(
        providers
            .iter()
            .filter_map(|provider| {
                let auth = &provider["auth"];
                Some(Native {
                    instance_id: provider["instanceId"].as_str()?.to_owned(),
                    driver: provider["driver"].as_str()?.to_owned(),
                    display_name: provider["displayName"].as_str().map(str::to_owned),
                    accent_color: provider["accentColor"].as_str().map(str::to_owned),
                    status: provider["status"].as_str()?.to_owned(),
                    enabled: provider["enabled"] == true,
                    installed: provider["installed"] == true,
                    available: provider["availability"] != "unavailable",
                    authenticated: auth["status"] == "authenticated",
                    email: auth["email"].as_str().map(str::to_owned),
                    plan: auth["label"].as_str().map(str::to_owned),
                    workspace_id: auth["workspaceId"].as_str().map(str::to_owned),
                    sharing: auth["subscriptionSharing"] == true,
                    limits: Limits::decode(&provider["usageLimits"]),
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage_limits::collect_accounts_with_sources;
    use serde_json::json;

    #[test]
    fn usage_limits_merge_one_login_across_feeds_but_keep_workspaces_and_drivers_separate() {
        let older = json!({"checkedAt":"2026-01-01T00:00:00Z","windows":[
            {"kind":"weekly","id":"a","label":"Weekly","usedPercent":30}
        ]});
        let mut recent = older.clone();
        recent["checkedAt"] = json!("2026-01-01T01:00:00Z");
        recent["windows"][0]["usedPercent"] = json!(55);
        let providers = decode_limits(&json!({"providers":[{
            "instanceId":"codex","driver":"codex","enabled":true,"installed":true,"status":"ready",
            "auth":{"email":"Sample@Example.test","workspaceId":"one","label":"ChatGPT Plus Subscription"},
            "displayName":"Codex","usageLimits":older
        }]})).unwrap();
        let mut sources = Sources::default();
        for (driver, workspace) in [("codex", "one"), ("codex", "two"), ("grok", "one")] {
            sources.append(1, &json!({"id":"hub","accounts":[{
                "id":"example","driver":driver,"email":"sample@example.test","workspaceId":workspace,
                "usageLimits":recent
            }]}));
        }
        let accounts = collect_accounts_with_sources(&providers, &sources.accounts);
        assert_eq!(accounts.len(), 3);
        assert_eq!(accounts[0].limits.windows[0].used_percent, 55.);
        assert_eq!(
            accounts[0].plan.as_deref(),
            Some("ChatGPT Plus Subscription")
        );
        assert!(accounts[0].display_name.is_none());
        assert!(accounts[1].redeem.is_none());
        assert_eq!(accounts[2].driver, "grok");
    }

    #[test]
    fn usage_limits_only_share_anonymous_source_accounts_at_a_remote_endpoint() {
        for (endpoint, count) in [
            ("https://hub.example.test/api", 1),
            ("http://localhost:1234", 2),
            ("http://sub.localhost", 2),
            ("http://[::ffff:127.0.0.1]", 2),
            ("http://0.0.0.0", 2),
            ("", 2),
        ] {
            let mut sources = Sources::default();
            for owner in [1, 2] {
                sources.append(
                    owner,
                    &json!({"id":"proxy","endpoint":endpoint,"accounts":[{
                        "id":"profile.JSON","driver":"claudeAgent","usageLimits":{"windows":[
                            {"kind":"session","id":"a","label":"Session","usedPercent":30}
                        ]}
                    }]}),
                );
            }
            let accounts = collect_accounts_with_sources(&[], &sources.accounts);
            assert_eq!(accounts.len(), count);
            assert_eq!(accounts[0].display_name.as_deref(), Some("profile"));
            assert!(!accounts[0].key.contains("://"));
        }
    }
}
