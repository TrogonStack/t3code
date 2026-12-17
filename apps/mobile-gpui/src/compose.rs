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

const RUNTIME: &str = "approval-required";

fn contains(values: &Value, target: &str) -> bool {
    values
        .as_array()
        .is_some_and(|list| list.iter().any(|item| item == target))
}

pub fn granted(session: &Value, scope: &str) -> bool {
    session["authenticated"] == true
        && contains(
            session.get("permissions").unwrap_or(&session["scopes"]),
            scope,
        )
}

pub fn may_read(session: &Value) -> bool {
    granted(session, "orchestration:read")
}

pub fn may_operate(session: &Value) -> bool {
    granted(session, "orchestration:operate")
}

pub fn may_read_diagnostics(session: &Value) -> bool {
    // sessionGrantsScope only inherits the parent on servers predating split permissions.
    granted(session, "diagnostics:read")
        || (session.get("permissions").is_none()
            && session["auth"].get("serverUpdateScope").is_none()
            && may_read(session))
}

pub fn accepts_messages(thread: &Value) -> bool {
    thread["id"]
        .as_str()
        .is_some_and(|id| !id.trim().is_empty())
        && thread["archivedAt"].is_null()
        && thread["deletedAt"].is_null()
        && !(thread["creationSource"] == "provider"
            && thread["lineage"]["relationshipToParent"] == "subagent")
}

fn name(value: &Value) -> Option<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

pub fn models(config: &Value) -> Vec<Model> {
    let settings = &config["settings"];
    let selection = &settings["defaultModelSelection"];
    let preferred = name(&selection["instanceId"]).or_else(|| name(&selection["provider"]));
    let allowed = &config["managedPolicy"]["limits"]["providers"]["allowedDrivers"];
    let mut choices = Vec::new();
    for provider in config["providers"].as_array().into_iter().flatten() {
        let Some(id) = name(&provider["instanceId"]) else {
            continue;
        };
        let instance = &settings["providerInstances"][id];
        if provider["enabled"] != true
            || provider["installed"] == false
            || provider["status"] != "ready"
            || provider["auth"]["status"] == "unauthenticated"
            || provider["availability"] == "unavailable"
            || instance["enabled"] == false
            || instance["config"]["enabled"] == false
            || provider
                .get("supportedRuntimeModes")
                .is_some_and(|modes| !contains(modes, RUNTIME))
            || (!allowed.is_null()
                && !name(&provider["driver"]).is_some_and(|driver| contains(allowed, driver)))
        {
            continue;
        }
        let display = name(&provider["displayName"]).unwrap_or(id);
        let hidden = &settings["providerModelPreferences"][id]["hiddenModels"];
        let mut models = Vec::new();
        for model in provider["models"].as_array().into_iter().flatten() {
            let Some(slug) = name(&model["slug"]) else {
                continue;
            };
            if (model["isCustom"] != true && contains(hidden, slug))
                || provider["subProviders"].as_array().is_some_and(|backends| {
                    backends.iter().any(|backend| {
                        backend["name"] == model["subProvider"]
                            && !backend["unavailableReason"].is_null()
                    })
                })
            {
                continue;
            }
            let title = name(&model["name"]).unwrap_or(slug);
            models.push((
                model["isDefault"] == true,
                Model {
                    instance_id: id.to_owned(),
                    slug: slug.to_owned(),
                    label: format!("{display} · {title}"),
                },
            ));
        }
        models.sort_by_key(|(default, _)| !default);
        choices.extend(models.into_iter().map(|(_, model)| model));
    }
    choices.sort_by_key(|model| {
        let on_preferred = preferred == Some(model.instance_id.as_str());
        (
            !on_preferred,
            on_preferred && selection["model"] != model.slug,
        )
    });
    choices
}

pub(crate) fn new_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| "Could not allocate a message ID.".to_owned())?;
    Ok(hex::encode(bytes))
}

fn message(text: &str) -> Result<(&str, String), String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Enter a message.".into());
    }
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = normalized.chars();
    let mut title: String = chars.by_ref().take(50).collect();
    if chars.next().is_some() {
        title.push_str("...");
    }
    Ok((text, title))
}

pub fn launch(project_id: &str, model: &Model, text: &str) -> Result<Plan, String> {
    if project_id.trim().is_empty()
        || model.instance_id.trim().is_empty()
        || model.slug.trim().is_empty()
    {
        return Err("Choose a project and a model.".into());
    }
    let (text, title) = message(text)?;
    let thread_id = new_id()?;
    let payload = json!({
        "commandId": new_id()?,
        "creationSource": "mobile",
        "threadId": thread_id,
        "projectId": project_id,
        "title": title,
        "generateTitle": true,
        "modelSelection": {"instanceId": model.instance_id, "model": model.slug},
        "runtimeMode": RUNTIME,
        "interactionMode": "default",
        "workspaceStrategy": {"type": "root"},
        "initialMessage": {"messageId": new_id()?, "text": text, "attachments": []},
    });
    Ok(Plan { thread_id, payload })
}

pub fn dispatch(thread_id: &str, running: bool, text: &str) -> Result<Plan, String> {
    if thread_id.trim().is_empty() {
        return Err("Choose a thread.".into());
    }
    let (text, title) = message(text)?;
    let payload = json!({
        "type": "message.dispatch",
        "commandId": new_id()?,
        "createdBy": "user",
        "creationSource": "mobile",
        "threadId": thread_id,
        "messageId": new_id()?,
        "text": text,
        "attachments": [],
        "titleSeed": title,
        "deliveryIntent": if running { "steer" } else { "auto" },
        "dispatchMode": {"type": "start_immediately"},
    });
    Ok(Plan {
        thread_id: thread_id.to_owned(),
        payload,
    })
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
    fn diagnostics_inherits_read_only_on_legacy_servers() {
        let mut session = json!({"authenticated":true, "scopes":["orchestration:read"]});
        assert!(may_read_diagnostics(&session));
        session["auth"] = json!({"serverUpdateScope":"environment:maintain"});
        assert!(!may_read_diagnostics(&session));
        session["scopes"] = json!(["diagnostics:read"]);
        assert!(may_read_diagnostics(&session));
        session["permissions"] = json!(["orchestration:read"]);
        assert!(!may_read_diagnostics(&session));
        session["permissions"] = json!(["diagnostics:read"]);
        assert!(may_read_diagnostics(&session));
        session["authenticated"] = json!(false);
        assert!(!may_read_diagnostics(&session));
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
        assert_eq!(choices[1].slug, "first");
        let plan = launch("project", selected, "  Hello\n world!  ").unwrap();
        let payload = &plan.payload;
        assert_eq!(payload["threadId"], plan.thread_id);
        assert_eq!(payload["projectId"], "project");
        assert_eq!(payload["title"], "Hello world!");
        assert_eq!(payload["initialMessage"]["text"], "Hello\n world!");
        assert_eq!(payload["creationSource"], "mobile");
        assert_eq!(payload["runtimeMode"], "approval-required");
        assert_eq!(payload["workspaceStrategy"], json!({"type":"root"}));
        assert_eq!(
            payload["modelSelection"],
            config["settings"]["defaultModelSelection"]
        );
        assert!(launch("", selected, "x").is_err());
        assert!(launch("project", selected, "   ").is_err());
        config["providers"][1]["enabled"] = json!(false);
        assert_eq!(models(&config)[0].slug, "first");
        config["providers"][0]["supportedRuntimeModes"] = json!(["full-access"]);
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
