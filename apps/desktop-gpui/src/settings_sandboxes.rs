//! The Sandboxes tab: the `server.getSandboxInventory` wire model and the state one
//! environment's inventory request settles into.

use crate::settings::{SearchItem, Section};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

/// Call tokens of the Sandboxes tab, above Archive's (`1 << 60`).
pub const TOKEN_BASE: u64 = 1 << 61;
pub const TOKEN_LIMIT: u64 = 1 << 62;

pub fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_LIMIT).contains(&token)
}

/// Unique across panel instances, so reopening the dialog cannot settle an old request.
pub fn next_token() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    debug_assert!(owns(token), "sandbox token range exhausted");
    token
}

pub const ITEMS: &[SearchItem] = &[SearchItem {
    id: "sandboxes",
    title: "Sandboxes",
    section: Section::Sandboxes,
    terms: "sandbox e2b resource workspace pool guest darwin lease isolation repository command",
    desktop_only: false,
}];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConfigurationStatus {
    NotConfigured,
    Ready,
    Error,
    Unsupported,
}

impl ConfigurationStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotConfigured => "Not configured",
            Self::Ready => "Ready",
            Self::Error => "Configuration needs attention",
            Self::Unsupported => "Unsupported",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Execution {
    Host,
    DarwinVm,
}

impl Execution {
    pub fn label(self) -> &'static str {
        match self {
            Self::Host => "Host workspace",
            Self::DarwinVm => "Darwin sandbox",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestState {
    Planned,
    Creating,
    Ready,
    Stopping,
    Stopped,
}

/// One entry of `ServerSandboxInventory["projects"]`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoolProject {
    pub project_root: String,
    pub repository: String,
    pub pool_root: String,
    pub slot_count: u64,
    pub execution: Execution,
    pub profile: Option<String>,
    pub provider_instance_id: Option<String>,
}

/// One entry of `ServerSandboxInventory["workspaces"]`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceReservation {
    pub thread_id: String,
    pub project_root: String,
    pub repository: String,
    pub branch: String,
    pub path: Option<String>,
    pub execution: Execution,
    pub guest_state: Option<GuestState>,
    pub lease_id: Option<String>,
    pub deadline_ms: Option<u64>,
    pub expired: bool,
}

/// `ServerSandboxInventory`, decoded as the contract declares it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxInventory {
    pub configured: bool,
    pub configuration_status: ConfigurationStatus,
    pub projects: Vec<PoolProject>,
    pub workspaces: Vec<WorkspaceReservation>,
}

impl SandboxInventory {
    pub fn decode(value: Value) -> Result<Self, String> {
        serde_json::from_value(value)
            .map_err(|error| format!("The server returned an invalid sandbox inventory: {error}"))
    }

    /// The web summary counts Darwin sandboxes and distinct pool roots.
    pub fn sandbox_count(&self) -> usize {
        self.workspaces
            .iter()
            .filter(|workspace| workspace.execution == Execution::DarwinVm)
            .count()
    }

    pub fn pool_count(&self) -> usize {
        self.projects
            .iter()
            .map(|project| &project.pool_root)
            .collect::<HashSet<_>>()
            .len()
    }

    pub fn summary(&self) -> String {
        let configuration =
            if !self.configured && self.configuration_status == ConfigurationStatus::Ready {
                "Not configured"
            } else {
                self.configuration_status.label()
            };
        format!(
            "{configuration} · {} thread sandbox{} · {} pool{}",
            self.sandbox_count(),
            if self.sandbox_count() == 1 { "" } else { "es" },
            self.pool_count(),
            if self.pool_count() == 1 { "" } else { "s" },
        )
    }
}

/// The result side of one inventory request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum InventoryState {
    #[default]
    Idle,
    Loading,
    Ready(SandboxInventory),
    Failed(String),
}

impl InventoryState {
    pub fn settle(&mut self, result: Result<SandboxInventory, String>) {
        *self = match result {
            Ok(inventory) => Self::Ready(inventory),
            Err(message) => Self::Failed(message),
        };
    }
}

/// `environment.capabilities.sandboxInventory` from `server.getConfig`.
pub fn supports_inventory(config: &Value) -> bool {
    config
        .pointer("/environment/capabilities/sandboxInventory")
        .and_then(Value::as_bool)
        == Some(true)
}

/// The server's EnvironmentAuthorizationError message for a missing read scope.
pub fn permission_denied(message: &str) -> bool {
    message.starts_with("The authenticated token is missing required scope:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decodes_the_contract_and_settles_the_inventory_request() {
        let value = json!({
            "configured": true,
            "configurationStatus": "ready",
            "projects": [{
                "projectRoot": "/work/app",
                "repository": "github.com/acme/app",
                "poolRoot": "/pools/app",
                "slotCount": 3,
                "execution": "darwin_vm",
                "profile": "sandbox",
                "providerInstanceId": "codex-1"
            }],
            "workspaces": [{
                "threadId": "thread-1",
                "projectRoot": "/work/app",
                "repository": "github.com/acme/app",
                "branch": "feature/sandboxes",
                "path": "/pools/app/slot-1",
                "execution": "darwin_vm",
                "guestState": "ready",
                "leaseId": "lease-1",
                "deadlineMs": 1_700_000_000_000u64,
                "expired": false
            }]
        });
        let inventory = SandboxInventory::decode(value).expect("contract inventory");
        assert_eq!(inventory.projects[0].pool_root, "/pools/app");
        assert_eq!(inventory.projects[0].slot_count, 3);
        assert_eq!(inventory.projects[0].execution, Execution::DarwinVm);
        assert_eq!(inventory.workspaces[0].thread_id, "thread-1");
        assert_eq!(inventory.workspaces[0].guest_state, Some(GuestState::Ready));
        assert_eq!(inventory.workspaces[0].deadline_ms, Some(1_700_000_000_000));
        assert_eq!(inventory.summary(), "Ready · 1 thread sandbox · 1 pool");

        let mut state = InventoryState::Loading;
        state.settle(Ok(inventory));
        assert!(matches!(state, InventoryState::Ready(_)));

        state.settle(Err(
            "Could not read sandbox workspace reservations.".to_owned()
        ));
        assert_eq!(
            state,
            InventoryState::Failed("Could not read sandbox workspace reservations.".to_owned())
        );
    }

    #[test]
    fn capability_and_permission_are_read_from_server_values() {
        assert!(supports_inventory(&json!({
            "environment": {"capabilities": {"sandboxInventory": true}}
        })));
        assert!(!supports_inventory(&json!({
            "environment": {"capabilities": {}}
        })));
        assert!(permission_denied(
            "The authenticated token is missing required scope: orchestration:read."
        ));
        assert!(!permission_denied(
            "Could not read sandbox workspace reservations."
        ));
    }
}
