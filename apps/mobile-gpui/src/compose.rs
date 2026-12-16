//! Text messages for the mobile client's orchestration v2 connection.

use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub instance_id: String,
    pub slug: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub thread_id: String,
    pub payload: Value,
}

pub fn may_read(_session: &Value) -> bool { false }
pub fn may_operate(_session: &Value) -> bool { false }
pub fn accepts_messages(_thread: &Value) -> bool { false }
pub fn models(_config: &Value) -> Vec<Model> { Vec::new() }
pub fn launch(_project_id: &str, _model: &Model, _text: &str) -> Result<Plan, String> {
    Err("No launch".into())
}
pub fn dispatch(_thread_id: &str, _running: bool, _text: &str) -> Result<Plan, String> {
    Err("No dispatch".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_permissions_replace_legacy_scopes_and_require_authentication() {
        let mut session = json!({
            "authenticated": true, "scopes": ["orchestration:operate"],
            "permissions": ["orchestration:read"]
        });
        assert!(may_read(&session));
        assert!(!may_operate(&session));
        session["permissions"] = json!([]);
        assert!(!may_operate(&session));
        session.as_object_mut().unwrap().remove("permissions");
        assert!(may_operate(&session));
        session["authenticated"] = json!(false);
        assert!(!may_operate(&session));
    }

    #[test]
    fn provider_native_children_and_removed_threads_are_read_only() {
        let mut thread = json!({
            "id": "child", "lineage": {"relationshipToParent":"subagent"}, "creationSource":"provider"
        });
        assert!(!accepts_messages(&thread));
        thread["creationSource"] = json!("mobile");
        assert!(accepts_messages(&thread));
        for key in ["archivedAt", "deletedAt"] {
            thread[key] = json!("2026-01-01T00:00:00Z");
            assert!(!accepts_messages(&thread));
            thread[key] = Value::Null;
        }
    }

    #[test]
    fn new_threads_use_the_selected_available_instance_and_supervised_mode() {
        let provider = json!({
            "driver":"codex", "instanceId":"one", "enabled":true, "status":"ready",
            "models":[{"slug":"first","isDefault":true},{"slug":"second","name":"Second"}]
        });
        let mut second = provider.clone();
        second["instanceId"] = json!("two");
        let mut config = json!({
            "providers":[provider, second],
            "settings":{
                "defaultRuntimeMode":"full-access",
                "defaultModelSelection":{"instanceId":"two","model":"second"},
                "providerModelPreferences":{"two":{"hiddenModels":["first"]}}
            }
        });
        let choices = models(&config);
        assert_eq!(choices.len(), 3);
        let selected = &choices[0];
        assert_eq!(selected.instance_id, "two");
        assert_eq!(selected.slug, "second");
        let plan = launch("project", selected, "  Hello\n world!  ").unwrap();
        let payload = &plan.payload;
        assert_eq!(payload["threadId"], plan.thread_id);
        assert_eq!(payload["projectId"], "project");
        assert_eq!(payload["title"], "Hello world!");
        assert_eq!(payload["initialMessage"]["text"], "Hello\n world!");
        assert_eq!(payload["creationSource"], "mobile");
        assert_eq!(payload["runtimeMode"], "approval-required");
        assert_eq!(payload["workspaceStrategy"], json!({"type":"root"}));
        assert_eq!(payload["modelSelection"], config["settings"]["defaultModelSelection"]);
        assert!(launch("", selected, "x").is_err());
        assert!(launch("project", selected, "   ").is_err());
        config["providers"][0]["supportedRuntimeModes"] = json!(["full-access"]);
        config["providers"][1]["enabled"] = json!(false);
        assert!(models(&config).is_empty());
    }

    #[test]
    fn follow_ups_keep_the_thread_model_and_steer_only_a_running_turn() {
        let reply = dispatch("existing", false, " hello ").unwrap();
        let steer = dispatch("existing", true, "continue").unwrap();
        assert_eq!(reply.thread_id, "existing");
        assert_eq!(reply.payload["threadId"], "existing");
        assert_eq!(reply.payload["text"], "hello");
        assert_eq!(reply.payload["type"], "message.dispatch");
        assert_eq!(reply.payload["creationSource"], "mobile");
        assert_eq!(reply.payload["deliveryIntent"], "auto");
        assert_eq!(steer.payload["deliveryIntent"], "steer");
        assert_ne!(reply.payload["commandId"], steer.payload["commandId"]);
        assert_ne!(reply.payload["messageId"], steer.payload["messageId"]);
        for field in ["modelSelection", "runtimeMode", "workspaceStrategy"] {
            assert!(reply.payload.get(field).is_none());
        }
        assert!(dispatch("", false, "a").is_err());
        assert!(dispatch("existing", false, "\n").is_err());
    }
}
