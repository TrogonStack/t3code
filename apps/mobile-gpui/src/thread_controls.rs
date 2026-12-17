use serde_json::{Value, json};

pub const MODES: [&str; 4] = [
    "approval-required",
    "auto-accept-edits",
    "auto",
    "full-access",
];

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
            Self::Days => "sidebarAutoSettleAfterDays",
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

#[derive(Clone, Default, Debug)]
pub struct Values {
    data: Value,
    ceiling: Option<usize>,
    locked: Vec<Key>,
}
impl Values {
    pub fn decode(config: &Value) -> Self {
        let policy = &config["managedPolicy"];
        let ceiling = policy["limits"]["maxRuntimeMode"]
            .as_str()
            .map(|s| MODES.iter().position(|m| *m == s).unwrap_or(0));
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
        ] {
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
            ceiling,
            locked,
        }
    }
    pub fn get(&self, key: Key) -> &Value {
        &self.data[key.name()]
    }
    pub fn allows(&self, change: &Change) -> bool {
        if self.locked.contains(&change.key) || self.data.get(change.key.name()).is_none() {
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
            Key::Days => v.is_null() || v.as_u64().is_some_and(|n| (1..=90).contains(&n)),
            _ => v.is_boolean(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
