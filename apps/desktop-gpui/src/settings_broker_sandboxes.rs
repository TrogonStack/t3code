//! Broker-managed E2B sandboxes: the `sandboxes.*` wire contracts and the
//! permission/summary rules the Sandboxes tab renders.

use crate::permissions::{PermissionState, ScopeRequirement};
use crate::settings_labs::Environment;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn supports_broker_sandboxes(config: &Value) -> bool {
    config
        .pointer("/environment/capabilities/brokerSandboxes")
        .and_then(Value::as_bool)
        == Some(true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceState {
    Creating,
    Running,
    Paused,
    Stopping,
    Stopped,
    Unknown,
}

impl ResourceState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Creating => "Creating",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::Stopping => "Stopping",
            Self::Stopped => "Stopped",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerSandboxResource {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub lease_id: Option<String>,
    pub state: ResourceState,
    pub deadline_ms: Option<u64>,
    pub created_at_ms: u64,
    pub observed_at_ms: Option<u64>,
    pub conversation_count: u64,
}

impl BrokerSandboxResource {
    pub fn decode(value: Value) -> Result<Self, String> {
        serde_json::from_value(value)
            .map_err(|error| format!("The server returned an invalid E2B sandbox: {error}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerSandboxList {
    pub configured: bool,
    #[serde(default)]
    pub conversation_configured: Option<bool>,
    pub resources: Vec<BrokerSandboxResource>,
}

impl BrokerSandboxList {
    pub fn decode(value: Value) -> Result<Self, String> {
        serde_json::from_value(value)
            .map_err(|error| format!("The server returned invalid E2B sandboxes: {error}"))
    }

    pub fn summary_visible(&self) -> bool {
        self.configured || !self.resources.is_empty()
    }

    pub fn summary(&self, now_ms: u64) -> BrokerSummary {
        let resources: Vec<_> = self
            .resources
            .iter()
            .filter(|resource| resource.state != ResourceState::Stopped)
            .collect();
        BrokerSummary {
            count: resources.len(),
            running: resources
                .iter()
                .filter(|resource| {
                    resource.state == ResourceState::Running
                        && resource.observed_at_ms.is_some()
                        && resource
                            .deadline_ms
                            .is_none_or(|deadline_ms| deadline_ms > now_ms)
                })
                .count(),
            unknown: resources
                .iter()
                .filter(|resource| resource.state == ResourceState::Unknown)
                .count(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerSandboxConversation {
    pub thread_id: String,
    pub title: String,
    pub active: bool,
    pub created_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerSandboxConversationPage {
    pub conversations: Vec<BrokerSandboxConversation>,
    pub next_cursor: Option<String>,
}

impl BrokerSandboxConversationPage {
    pub fn decode(value: Value) -> Result<Self, String> {
        serde_json::from_value(value)
            .map_err(|error| format!("The server returned invalid sandbox conversations: {error}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerSandboxStartConversation {
    pub thread_id: String,
    pub project_id: String,
}

impl BrokerSandboxStartConversation {
    pub fn decode(value: Value) -> Result<Self, String> {
        serde_json::from_value(value).map_err(|error| {
            format!("The server returned an invalid sandbox conversation: {error}")
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrokerSummary {
    pub count: usize,
    pub running: usize,
    pub unknown: usize,
}

impl BrokerSummary {
    pub fn label(self) -> String {
        format!(
            "{} E2B sandbox{}",
            self.count,
            if self.count == 1 { "" } else { "es" }
        )
    }

    pub fn running_label(self) -> String {
        format!("{} running at last check", self.running)
    }

    pub fn unknown_label(self) -> Option<String> {
        (self.unknown > 0).then(|| format!("{} with unknown status", self.unknown))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvironmentSummary {
    Available(BrokerSummary),
    Unavailable,
}

impl EnvironmentSummary {
    pub fn label(&self) -> String {
        match self {
            Self::Available(summary) => summary.label(),
            Self::Unavailable => "E2B status unavailable".to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Offline,
    Checking,
    Denied,
    ReadOnly,
    ReadWrite,
}

impl Access {
    pub fn from_environment(environment: &Environment) -> Self {
        if !environment.connected {
            return Self::Offline;
        }
        match &environment.permission {
            PermissionState::Unknown => Self::Checking,
            PermissionState::Known(_) => {
                if !environment
                    .permission
                    .grants(ScopeRequirement::OrchestrationRead)
                {
                    Self::Denied
                } else if environment
                    .permission
                    .grants(ScopeRequirement::OrchestrationOperate)
                {
                    Self::ReadWrite
                } else {
                    Self::ReadOnly
                }
            }
        }
    }

    pub fn can_read(self) -> bool {
        matches!(self, Self::ReadOnly | Self::ReadWrite)
    }

    pub fn can_create(self) -> bool {
        matches!(self, Self::ReadWrite)
    }

    /// `sandboxes.startConversation` requires both orchestration and terminal operation.
    pub fn can_start_conversation(self, permission: &PermissionState) -> bool {
        self.can_create() && permission.grants(ScopeRequirement::TerminalOperate)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateDraft {
    pub name: String,
    pub lifetime_minutes: String,
    pub request_id: String,
}

impl CreateDraft {
    pub fn new(request_id: String) -> Self {
        Self {
            name: String::new(),
            lifetime_minutes: "15".to_owned(),
            request_id,
        }
    }

    pub fn payload(&self) -> Option<Value> {
        let name = self.name.trim();
        let lifetime = self.lifetime_minutes.trim().parse::<u64>().ok()?;
        if name.is_empty()
            || name.chars().count() > 128
            || !(1..=60).contains(&lifetime)
            || self.request_id.trim().is_empty()
        {
            return None;
        }
        Some(json!({
            "requestId": self.request_id,
            "name": name,
            "timeoutMs": lifetime * 60_000,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::MachineKind;

    fn environment(connected: bool, permission: PermissionState) -> Environment {
        Environment {
            id: "primary".to_owned(),
            label: "Primary".to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected,
            writable: true,
            permission,
        }
    }

    fn resource(
        name: &str,
        state: &str,
        observed_at_ms: Option<u64>,
        deadline_ms: Option<u64>,
    ) -> Value {
        json!({
            "id": name,
            "name": name,
            "provider": "e2b",
            "leaseId": "lease-1",
            "state": state,
            "deadlineMs": deadline_ms,
            "createdAtMs": 1_700_000_000_000u64,
            "observedAtMs": observed_at_ms,
            "conversationCount": 0
        })
    }

    #[test]
    fn decodes_the_broker_contract_and_derives_the_web_summary() {
        let list = BrokerSandboxList::decode(json!({
            "configured": true,
            "conversationConfigured": true,
            "resources": [
                resource("running", "running", Some(1_700_000_000_000), Some(2_000)),
                resource("expired", "running", Some(1_700_000_000_000), Some(1_000)),
                resource("unknown", "unknown", Some(1_700_000_000_000), None),
                resource("creating", "creating", None, None),
                resource("stopped", "stopped", Some(1_700_000_000_000), None)
            ]
        }))
        .expect("broker list");

        assert_eq!(list.conversation_configured, Some(true));
        assert_eq!(list.resources[0].state, ResourceState::Running);
        assert_eq!(list.resources[0].conversation_count, 0);
        assert_eq!(
            list.summary(1_500),
            BrokerSummary {
                count: 4,
                running: 1,
                unknown: 1
            }
        );
        assert_eq!(list.summary(1_500).label(), "4 E2B sandboxes");
        assert_eq!(
            list.summary(1_500).running_label(),
            "1 running at last check"
        );
        assert_eq!(
            list.summary(1_500).unknown_label().as_deref(),
            Some("1 with unknown status")
        );
        assert!(list.summary_visible());
    }

    #[test]
    fn summary_visibility_matches_the_environment_summary_rule() {
        let empty = BrokerSandboxList::decode(json!({
            "configured": false,
            "resources": []
        }))
        .expect("empty list");
        assert!(!empty.summary_visible());
        assert_eq!(
            empty.summary(0),
            BrokerSummary {
                count: 0,
                running: 0,
                unknown: 0
            }
        );

        let retained = BrokerSandboxList::decode(json!({
            "configured": false,
            "resources": [resource("retained", "stopped", None, None)]
        }))
        .expect("retained list");
        assert!(retained.summary_visible());
        assert_eq!(retained.summary(0).count, 0);
    }

    #[test]
    fn capability_and_access_follow_server_values_and_scoped_grants() {
        assert!(supports_broker_sandboxes(&json!({
            "environment": {"capabilities": {"brokerSandboxes": true}}
        })));
        assert!(!supports_broker_sandboxes(&json!({
            "environment": {"capabilities": {}}
        })));

        assert_eq!(
            Access::from_environment(&environment(false, PermissionState::Unknown)),
            Access::Offline
        );
        assert_eq!(
            Access::from_environment(&environment(true, PermissionState::Unknown)),
            Access::Checking
        );
        assert_eq!(
            Access::from_environment(&environment(true, PermissionState::denied())),
            Access::Denied
        );
        let read = PermissionState::granted(ScopeRequirement::OrchestrationRead);
        assert_eq!(
            Access::from_environment(&environment(true, read)),
            Access::ReadOnly
        );
        assert!(!Access::ReadOnly.can_create());
        let operate =
            PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
                ScopeRequirement::OrchestrationRead.as_str().to_owned(),
                ScopeRequirement::OrchestrationOperate.as_str().to_owned(),
            ]));
        assert!(!Access::ReadWrite.can_start_conversation(&operate));
        assert_eq!(
            Access::from_environment(&environment(true, operate)),
            Access::ReadWrite
        );
        assert!(Access::ReadWrite.can_read());
        assert!(Access::ReadWrite.can_create());
        let full =
            PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
                ScopeRequirement::OrchestrationRead.as_str().to_owned(),
                ScopeRequirement::OrchestrationOperate.as_str().to_owned(),
                ScopeRequirement::TerminalOperate.as_str().to_owned(),
            ]));
        let full_environment = environment(true, full.clone());
        assert!(Access::from_environment(&full_environment).can_start_conversation(&full));
    }

    #[test]
    fn decodes_a_conversation_page_and_start_result() {
        let page = BrokerSandboxConversationPage::decode(json!({
            "conversations": [{
                "threadId": "thread-1",
                "title": "Review changes",
                "active": true,
                "createdAtMs": 1_700_000_000_000u64
            }],
            "nextCursor": "thread-1"
        }))
        .expect("conversation page");
        assert_eq!(page.conversations[0].thread_id, "thread-1");
        assert_eq!(page.conversations[0].title, "Review changes");
        assert!(page.conversations[0].active);
        assert_eq!(page.next_cursor.as_deref(), Some("thread-1"));

        let started = BrokerSandboxStartConversation::decode(json!({
            "threadId": "thread-2",
            "projectId": "project-1"
        }))
        .expect("start result");
        assert_eq!(started.thread_id, "thread-2");
        assert_eq!(started.project_id, "project-1");
    }

    #[test]
    fn create_payload_validates_the_web_bounds_and_keeps_one_request_id() {
        let mut draft = CreateDraft::new("command-1".to_owned());
        assert_eq!(draft.payload(), None);

        draft.name = "  review-sandbox  ".to_owned();
        assert_eq!(
            draft.payload(),
            Some(json!({
                "requestId": "command-1",
                "name": "review-sandbox",
                "timeoutMs": 900_000
            }))
        );
        assert_eq!(draft.payload(), draft.payload());

        draft.lifetime_minutes = "0".to_owned();
        assert_eq!(draft.payload(), None);
        draft.lifetime_minutes = "61".to_owned();
        assert_eq!(draft.payload(), None);
        draft.lifetime_minutes = "1.5".to_owned();
        assert_eq!(draft.payload(), None);
        draft.lifetime_minutes = "15".to_owned();
        draft.name = "x".repeat(129);
        assert_eq!(draft.payload(), None);
    }
}
