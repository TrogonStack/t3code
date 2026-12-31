use crate::compose::{LaunchOptions, Model};
use serde_json::{Value, json};
use std::collections::HashMap;

pub const MODES: [&str; 4] = [
    "approval-required",
    "auto-accept-edits",
    "auto",
    "full-access",
];

fn runtime_ceiling(policy: &Value) -> Option<usize> {
    policy["limits"]["maxRuntimeMode"]
        .as_str()
        .map(|s| MODES.iter().position(|m| *m == s).unwrap_or(0))
}

pub fn supported_modes(provider: &Value, policy: &Value) -> Vec<&'static str> {
    let modes = provider["supportedRuntimeModes"].as_array();
    MODES
        .into_iter()
        .take(runtime_ceiling(policy).map_or(MODES.len(), |max| max + 1))
        .filter(|mode| {
            modes.is_none_or(|list| {
                list.is_empty() || list.iter().any(|m| m.as_str() == Some(*mode))
            })
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Workspace,
    Permissions,
    Streaming,
    Browser,
    Resume,
    Snooze,
    Merged,
    Days,
    Quiet,
    StartFromOrigin,
    Submodules,
    BranchNamingMode,
    BranchPrefix,
    BranchInstructions,
    AutoPull,
    HostFolders,
    RemoveCredits,
    ProviderUpdates,
    ContinueThreads,
    KeepAwake,
    ThreadGroups,
    PeerLinks,
    FastCheckout,
    Feedback,
}
impl Key {
    pub fn name(self) -> &'static str {
        match self {
            Self::Workspace => "defaultThreadEnvMode",
            Self::Permissions => "defaultRuntimeMode",
            Self::Streaming => "responseStreamingMode",
            Self::Browser => "enableAgentBrowserAccess",
            Self::Resume => "autoResumeLimitedThreads",
            Self::Snooze => "snoozeLimitedThreads",
            Self::Merged => "sidebarAutoSettleOnMerge",
            Self::Quiet => "delegatedTaskStallThreshold",
            Self::Days => "sidebarAutoSettleAfterDays",
            Self::StartFromOrigin => "newWorktreesStartFromOrigin",
            Self::Submodules => "worktreeSubmodules",
            Self::BranchNamingMode => "branchNamingMode",
            Self::BranchPrefix => "branchNamePrefix",
            Self::BranchInstructions => "branchNameInstructions",
            Self::AutoPull => "defaultAutoPull",
            Self::HostFolders => "ghqCloneLayout",
            Self::RemoveCredits => "removeAgentCreditsOnMerge",
            Self::ProviderUpdates => "enableProviderUpdateChecks",
            Self::ContinueThreads => "continueThreadsAfterServerUpdate",
            Self::KeepAwake => "keepAwakeWhileAgentsWork",
            Self::ThreadGroups => "threadGroupsEnabled",
            Self::PeerLinks => "linkedEnvironmentsEnabled",
            Self::FastCheckout => "fastWorktreeCheckout",
            Self::Feedback => "agentFeedback",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Change {
    pub key: Key,
    pub value: Value,
}
impl Change {
    pub fn payload(&self) -> Value {
        json!({"patch":{(self.key.name()):self.value}})
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ProjectPage {
    Threads,
    Worktrees,
    SourceControl,
    Maintenance,
}
impl ProjectPage {
    pub fn keys(self) -> &'static [Key] {
        use Key::*;
        match self {
            Self::Threads => &[Workspace, Permissions, Streaming, Browser, Merged, Days],
            Self::Worktrees => &[
                StartFromOrigin,
                Submodules,
                BranchNamingMode,
                BranchPrefix,
                BranchInstructions,
            ],
            Self::SourceControl => &[AutoPull, RemoveCredits],
            Self::Maintenance => &[ContinueThreads],
        }
    }
}
#[derive(Clone, Debug)]
pub struct ProjectEdit {
    pub project: String,
    pub page: ProjectPage,
    pub change: Option<Change>,
}
#[derive(Clone, Default, Debug)]
pub struct Values {
    data: Value,
    provider_modes: std::sync::Arc<HashMap<String, Vec<&'static str>>>,
    overrides: std::sync::Arc<Value>,
    project_locked: bool,
    project_settings_folded: bool,
    new_projects_root: Option<String>,
    ceiling: Option<usize>,
    locked: Vec<Key>,
}
impl Values {
    pub fn decode(config: &Value) -> Self {
        let policy = &config["managedPolicy"];
        let ceiling = runtime_ceiling(policy);
        let provider_modes = config["providers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|provider| {
                let id = provider["instanceId"].as_str()?.trim();
                Some((id.to_owned(), supported_modes(provider, policy)))
            })
            .collect::<HashMap<_, _>>()
            .into();
        let mut data = json!({});
        let mut locked = Vec::new();
        for key in [
            Key::Workspace,
            Key::Permissions,
            Key::Streaming,
            Key::Browser,
            Key::Resume,
            Key::Snooze,
            Key::Merged,
            Key::Days,
            Key::Quiet,
            Key::StartFromOrigin,
            Key::Submodules,
            Key::BranchNamingMode,
            Key::BranchPrefix,
            Key::BranchInstructions,
            Key::AutoPull,
            Key::HostFolders,
            Key::RemoveCredits,
            Key::ProviderUpdates,
            Key::ContinueThreads,
            Key::KeepAwake,
            Key::ThreadGroups,
            Key::PeerLinks,
            Key::FastCheckout,
            Key::Feedback,
        ] {
            let capability = match key {
                Key::ThreadGroups => Some("threadGroups"),
                Key::PeerLinks => Some("peerLinks"),
                Key::FastCheckout => Some("fastWorktreeCheckout"),
                Key::Feedback => Some("agentFeedback"),
                _ => None,
            };
            if capability.is_some_and(|c| config["environment"]["capabilities"][c] != true) {
                continue;
            }
            let name = key.name();
            if let Some(value) = config["settings"].get(name) {
                data[name] = value.clone();
            }
            if policy["lockedSettings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|p| p.split('.').next() == Some(name))
            {
                locked.push(key);
            }
        }
        Self {
            data,
            provider_modes,
            project_settings_folded: config["settings"]["projectSettingsFolded"] == true,
            new_projects_root: config["newProjectsRoot"].as_str().map(str::to_owned),
            overrides: std::sync::Arc::new(config["settings"]["projectSettingsOverrides"].clone()),
            project_locked: policy["lockedSettings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|path| path.split('.').next() == Some("projectSettingsOverrides")),
            ceiling,
            locked,
        }
    }
    pub fn launch_modes(&self, model: &Model) -> Vec<&'static str> {
        self.provider_modes
            .get(&model.instance_id)
            .cloned()
            .unwrap_or_else(|| vec![MODES[0]])
    }
    pub fn workspace_default(
        &self,
        project: &crate::shell_model::Project,
        has_threads: bool,
    ) -> Option<bool> {
        if project.scratch {
            return Some(false);
        }
        let mode = self.overrides[&project.id][Key::Workspace.name()].as_str();
        if let Some(mode) = mode {
            return Some(mode == "worktree");
        }
        if !self.project_settings_folded && project.default_worktree.is_some() {
            return project.default_worktree;
        }
        let mode = self.get(Key::Workspace).as_str()?;
        if !has_threads && let Some(root) = &self.new_projects_root {
            let folder = project.root.replace('\\', "/");
            let parent = root.replace('\\', "/");
            if std::path::Path::new(&folder).parent() == Some(std::path::Path::new(&parent)) {
                return Some(false);
            }
        }
        Some(mode == "worktree")
    }
    pub fn launch_options(&self, project: &str, model: &Model) -> LaunchOptions {
        let resolved = |key: Key| {
            self.overrides[project]
                .get(key.name())
                .unwrap_or_else(|| self.get(key))
        };
        let modes = self.launch_modes(model);
        let preferred = resolved(Key::Permissions).as_str().unwrap_or(MODES[0]);
        // A model change must never silently raise the permission level.
        let runtime = MODES
            .iter()
            .position(|m| *m == preferred)
            .and_then(|rank| MODES[..=rank].iter().rfind(|m| modes.contains(m)))
            .copied()
            .unwrap_or(MODES[0]);
        LaunchOptions {
            worktree: resolved(Key::Workspace) == "worktree",
            remote: resolved(Key::StartFromOrigin) != false,
            base_branch: None,
            runtime: runtime.to_owned(),
            ..Default::default()
        }
    }
    pub fn allows_launch(&self, project: &str, model: &Model, options: &LaunchOptions) -> bool {
        self.overrides[project]["providerInstances"][&model.instance_id]["enabled"] != false
            && self.launch_modes(model).contains(&options.runtime.as_str())
    }
    pub fn scoped(&self, id: &str, page: ProjectPage) -> Self {
        let mut scoped = self.clone();
        for key in page.keys() {
            if let Some(value) = self.overrides[id].get(key.name()) {
                scoped.data[key.name()] = value.clone();
            }
            if self.project_locked {
                scoped.locked.push(*key);
            }
        }
        scoped
    }
    pub fn project_patch(&self, edit: &ProjectEdit) -> Option<Value> {
        if self.project_locked || edit.project.is_empty() || !self.overrides.is_object() {
            return None;
        }
        let id = &edit.project;
        let mut next = match self.overrides.get(id) {
            Some(current) => current.as_object()?.clone(),
            None => Default::default(),
        };
        if let Some(change) = &edit.change {
            if !edit.page.keys().contains(&change.key) || !self.allows(change) {
                return None;
            }
            let name = change.key.name();
            if change.value.is_null() && change.key != Key::Days {
                next.remove(name);
            } else {
                next.insert(name.into(), change.value.clone());
            }
        } else {
            let before = next.len();
            for key in edit.page.keys() {
                if next.remove(key.name()).is_some() && self.locked(*key) {
                    return None;
                }
            }
            if next.len() == before {
                return None;
            }
        }
        let entry = if next.is_empty() {
            Value::Null
        } else {
            Value::Object(next)
        };
        Some(json!({"patch":{"projectSettingsOverrides":{(id):entry}}}))
    }
    pub fn get(&self, key: Key) -> &Value {
        &self.data[key.name()]
    }
    pub fn supports(&self, key: Key) -> bool {
        self.data.get(key.name()).is_some()
    }
    pub fn locked(&self, key: Key) -> bool {
        self.locked.contains(&key)
    }
    pub fn allows(&self, change: &Change) -> bool {
        if self.locked(change.key) || !self.supports(change.key) {
            return false;
        }
        let v = &change.value;
        match change.key {
            Key::Workspace => v.is_null() || v == "local" || v == "worktree",
            Key::Permissions => MODES
                .iter()
                .position(|m| v == *m)
                .is_some_and(|i| self.ceiling.is_none_or(|max| i <= max)),
            Key::Streaming => v == "turn" || v == "paragraph",
            Key::Quiet => v
                .as_u64()
                .is_some_and(|ms| ms % 60000 == 0 && ms <= 9007199254740991),
            Key::Days => v.is_null() || v.as_u64().is_some_and(|n| (1..=90).contains(&n)),
            Key::Submodules => {
                v.is_null() || matches!(v.as_str(), Some("recursive" | "top-level" | "none"))
            }
            Key::BranchNamingMode => matches!(v.as_str(), Some("static" | "semantic" | "custom")),
            Key::BranchPrefix | Key::BranchInstructions => v.is_string(),
            Key::Feedback => {
                v.as_object().is_some_and(|o| o.len() == 1)
                    && matches!(v["mode"].as_str(), Some("off" | "on-request" | "auto"))
            }
            _ => v.is_boolean(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn draft_defaults_follow_project_and_do_not_raise_permission_for_a_model() {
        let config = json!({
            "managedPolicy":{"limits":{"maxRuntimeMode":"auto"}},
            "settings":{"defaultThreadEnvMode":"worktree","defaultRuntimeMode":"full-access",
                        "projectSettingsOverrides":{"p":{"newWorktreesStartFromOrigin":false,"defaultRuntimeMode":"approval-required"},
                        "q":{"providerInstances":{"one":{"enabled":false}}}}},
            "providers":[{"instanceId":"one","supportedRuntimeModes":["auto","full-access"]}]
        });
        let values = Values::decode(&config);
        let model = Model {
            instance_id: "one".into(),
            slug: "model".into(),
            options: vec![],
            label: "Model".into(),
        };
        let defaults = values.launch_options("other", &model);
        assert_eq!(values.launch_modes(&model), ["auto"]);
        assert!(defaults.worktree && defaults.remote);
        assert_eq!(defaults.runtime, "auto");
        assert!(!values.allows_launch("q", &model, &defaults));
        let local = values.launch_options("p", &model);
        assert!(local.worktree && !local.remote);
        assert_eq!(local.runtime, "approval-required");
        assert!(!values.allows_launch("p", &model, &local));
    }
    #[test]
    fn project_edits_keep_siblings_and_clear_only_page_keys() {
        let config = json!({"settings":{"defaultThreadEnvMode":"local","sidebarAutoSettleAfterDays":5,"delegatedTaskStallThreshold":300000,"projectSettingsOverrides":{"p":{"defaultThreadEnvMode":"worktree","branchNamePrefix":"feature/","instructions":"keep"}}}});
        let values = Values::decode(&config);
        assert_eq!(
            values.scoped("p", ProjectPage::Threads).get(Key::Workspace),
            "worktree"
        );
        let mut edit = ProjectEdit {
            project: "p".into(),
            page: ProjectPage::Threads,
            change: Some(Change {
                key: Key::Days,
                value: Value::Null,
            }),
        };
        let patch = values.project_patch(&edit).unwrap();
        let entry = &patch["patch"]["projectSettingsOverrides"]["p"];
        assert_eq!(entry.get("sidebarAutoSettleAfterDays"), Some(&Value::Null));
        assert_eq!(entry["instructions"], "keep");
        edit.change = Some(Change {
            key: Key::Quiet,
            value: json!(900000),
        });
        assert!(values.allows(edit.change.as_ref().unwrap()));
        assert!(values.project_patch(&edit).is_none());
        edit.change = None;
        assert_eq!(
            values.project_patch(&edit).unwrap()["patch"]["projectSettingsOverrides"]["p"],
            json!({"branchNamePrefix":"feature/","instructions":"keep"})
        );
    }
    #[test]
    fn labs_require_advertised_capabilities_and_respect_nested_locks() {
        let mut config = json!({"settings":{"threadGroupsEnabled":false,"agentFeedback":{"mode":"off"},"worktreeSubmodules":null,"keepAwakeWhileAgentsWork":false,"defaultAutoPull":false}});
        let groups = Change {
            key: Key::ThreadGroups,
            value: json!(true),
        };
        let feedback = Change {
            key: Key::Feedback,
            value: json!({"mode":"on-request"}),
        };
        assert!(!Values::decode(&config).allows(&groups));
        config["environment"] = json!({"capabilities":{"threadGroups":true,"agentFeedback":true}});
        let values = Values::decode(&config);
        assert!(values.allows(&groups) && values.allows(&feedback));
        assert_eq!(
            feedback.payload(),
            json!({"patch":{"agentFeedback":{"mode":"on-request"}}})
        );
        assert!(!values.allows(&Change {
            key: Key::Feedback,
            value: json!({"mode":"invalid"})
        }));
        for key in [Key::KeepAwake, Key::AutoPull] {
            assert!(values.allows(&Change {
                key,
                value: json!(true)
            }));
        }
        assert!(!values.allows(&Change {
            key: Key::Submodules,
            value: json!("invalid")
        }));
        config["managedPolicy"] = json!({"lockedSettings":["agentFeedback.mode"]});
        assert!(!Values::decode(&config).allows(&feedback));
    }
    #[test]
    fn settings_respect_locks_and_runtime_ceiling() {
        let state = Values::decode(
            &json!({"managedPolicy":{"lockedSettings":["enableAgentBrowserAccess"],"limits":{"maxRuntimeMode":"auto"}},"settings":{"defaultRuntimeMode":"approval-required","enableAgentBrowserAccess":false,"sidebarAutoSettleAfterDays":null}}),
        );
        let can = |key, value| state.allows(&Change { key, value });
        assert!(!can(Key::Browser, json!(true)));
        assert!(!can(Key::Permissions, json!("full-access")));
        assert!(can(Key::Permissions, json!("auto")));
        assert!(!can(Key::Resume, json!(true)));
        assert!(can(Key::Days, json!(5)));
        assert!(!can(Key::Days, json!(91)));
    }
}
