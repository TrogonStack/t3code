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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InventorySummary {
    Counts { sandboxes: usize, pools: usize },
    ConfigurationError,
    Unavailable,
}

impl InventorySummary {
    pub fn label(self) -> String {
        match self {
            Self::Counts { sandboxes, .. } => format!(
                "{sandboxes} thread sandbox{}",
                if sandboxes == 1 { "" } else { "es" }
            ),
            Self::ConfigurationError => "Sandbox configuration needs attention".to_owned(),
            Self::Unavailable => "Sandbox inventory unavailable".to_owned(),
        }
    }

    pub fn pools_label(self) -> Option<String> {
        match self {
            Self::Counts { pools, .. } => {
                Some(format!("{pools} pool{}", if pools == 1 { "" } else { "s" }))
            }
            Self::ConfigurationError | Self::Unavailable => None,
        }
    }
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

    pub fn summary_hidden(&self) -> bool {
        self.configuration_status == ConfigurationStatus::NotConfigured
            && self.workspaces.is_empty()
    }

    pub fn summary(&self) -> InventorySummary {
        if self.configuration_status == ConfigurationStatus::Error {
            InventorySummary::ConfigurationError
        } else {
            InventorySummary::Counts {
                sandboxes: self.sandbox_count(),
                pools: self.pool_count(),
            }
        }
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
            "projects": [
                {
                    "projectRoot": "/work/app",
                    "repository": "github.com/acme/app",
                    "poolRoot": "/pools/app",
                    "slotCount": 3,
                    "execution": "darwin_vm",
                    "profile": "sandbox",
                    "providerInstanceId": "codex-1"
                },
                {
                    "projectRoot": "/work/host",
                    "repository": "github.com/acme/host",
                    "poolRoot": "/pools/app",
                    "slotCount": 1,
                    "execution": "host",
                    "profile": null,
                    "providerInstanceId": null
                }
            ],
            "workspaces": [
                {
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
                },
                {
                    "threadId": "thread-2",
                    "projectRoot": "/work/host",
                    "repository": "github.com/acme/host",
                    "branch": "main",
                    "path": null,
                    "execution": "host",
                    "guestState": null,
                    "leaseId": null,
                    "deadlineMs": null,
                    "expired": false
                }
            ]
        });
        let inventory = SandboxInventory::decode(value).expect("contract inventory");
        assert_eq!(inventory.projects[0].pool_root, "/pools/app");
        assert_eq!(inventory.projects[0].slot_count, 3);
        assert_eq!(inventory.projects[0].execution, Execution::DarwinVm);
        assert_eq!(inventory.projects[1].profile, None);
        assert_eq!(inventory.projects[1].provider_instance_id, None);
        assert_eq!(inventory.workspaces[0].thread_id, "thread-1");
        assert_eq!(inventory.workspaces[0].guest_state, Some(GuestState::Ready));
        assert_eq!(inventory.workspaces[0].deadline_ms, Some(1_700_000_000_000));
        assert_eq!(inventory.workspaces[1].path, None);
        assert_eq!(inventory.workspaces[1].guest_state, None);
        assert_eq!(inventory.pool_count(), 1);
        assert_eq!(
            inventory.summary(),
            InventorySummary::Counts {
                sandboxes: 1,
                pools: 1
            }
        );
        assert_eq!(inventory.summary().label(), "1 thread sandbox");
        assert_eq!(inventory.summary().pools_label().as_deref(), Some("1 pool"));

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

    #[test]
    fn summary_visibility_and_states_follow_the_web_rules() {
        let empty = SandboxInventory {
            configured: false,
            configuration_status: ConfigurationStatus::NotConfigured,
            projects: Vec::new(),
            workspaces: Vec::new(),
        };
        assert!(empty.summary_hidden());

        let error = SandboxInventory {
            configuration_status: ConfigurationStatus::Error,
            ..empty.clone()
        };
        assert!(!error.summary_hidden());
        assert_eq!(error.summary(), InventorySummary::ConfigurationError);
        assert_eq!(error.summary().pools_label(), None);
        assert_eq!(
            InventorySummary::Unavailable.label(),
            "Sandbox inventory unavailable"
        );

        let ready = SandboxInventory {
            configured: true,
            configuration_status: ConfigurationStatus::Ready,
            projects: Vec::new(),
            workspaces: Vec::new(),
        };
        assert!(!ready.summary_hidden());
        assert_eq!(
            ready.summary(),
            InventorySummary::Counts {
                sandboxes: 0,
                pools: 0
            }
        );
        assert_eq!(ready.summary().label(), "0 thread sandboxes");
        assert_eq!(ready.summary().pools_label().as_deref(), Some("0 pools"));
    }
}
