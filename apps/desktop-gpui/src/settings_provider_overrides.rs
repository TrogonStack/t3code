//! The Providers tab's project-scoped enable overrides. Mirrors
//! `buildProviderInstanceOverridePatch` in `ProviderSettingsPanel.logic.ts`: an explicit override
//! lives at `projectSettingsOverrides[projectId].providerInstances[instanceId].enabled`, and
//! clearing it restores the environment's own value.

use serde_json::{Map, Value, json};

/// The override shown for a project group. The web reads the representative (first) project id.
pub fn override_value(settings: &Value, project_ids: &[String], instance_id: &str) -> Option<bool> {
    let project_id = project_ids.first()?;
    settings
        .pointer(&format!(
            "/projectSettingsOverrides/{}/providerInstances/{}/enabled",
            pointer_escape(project_id),
            pointer_escape(instance_id)
        ))
        .and_then(Value::as_bool)
}

/// The value the switch shows: the project override, or the environment's effective value.
pub fn effective_enabled(
    settings: &Value,
    project_ids: &[String],
    instance_id: &str,
    device_enabled: bool,
    driver: &str,
) -> bool {
    if driver == "grok" {
        return false;
    }
    override_value(settings, project_ids, instance_id).unwrap_or(device_enabled)
}

/// `buildProviderInstanceOverridePatch`: `None` removes the override. Every project id in the
/// scope gets the same value, and an emptied override entry is sent as `null` so it disappears.
pub fn patch(
    settings: &Value,
    project_ids: &[String],
    instance_id: &str,
    value: Option<bool>,
) -> Value {
    let mut patch = Map::new();
    for project_id in project_ids {
        let current = settings
            .get("projectSettingsOverrides")
            .and_then(|overrides| overrides.get(project_id))
            .and_then(Value::as_object);
        let mut instances = current
            .and_then(|entry| entry.get("providerInstances"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut instance = instances
            .get(instance_id)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        match value {
            Some(enabled) => {
                instance.insert("enabled".to_owned(), json!(enabled));
            }
            None => {
                instance.remove("enabled");
            }
        }
        if instance.is_empty() {
            instances.remove(instance_id);
        } else {
            instances.insert(instance_id.to_owned(), Value::Object(instance));
        }
        let mut rest = current.cloned().unwrap_or_default();
        rest.remove("providerInstances");
        let next = if rest.is_empty() && instances.is_empty() {
            Value::Null
        } else {
            let mut entry = rest;
            entry.insert("providerInstances".to_owned(), Value::Object(instances));
            Value::Object(entry)
        };
        patch.insert(project_id.clone(), next);
    }
    json!({ "projectSettingsOverrides": patch })
}

/// RFC 6901 escaping for the two user-controlled path segments above.
fn pointer_escape(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Value {
        json!({
            "providerInstances": {
                "codex": {"driver": "codex", "enabled": true}
            },
            "projectSettingsOverrides": {
                "p1": {
                    "projectInstructions": "keep me",
                    "providerInstances": {
                        "codex": {"enabled": false},
                        "other": {"enabled": true}
                    }
                },
                "p2": {
                    "providerInstances": {
                        "codex": {"enabled": false}
                    }
                }
            }
        })
    }

    #[test]
    fn reads_the_representative_project_and_honors_grok() {
        let settings = settings();
        assert_eq!(
            override_value(&settings, &["p1".into(), "p2".into()], "codex"),
            Some(false)
        );
        assert_eq!(
            effective_enabled(&settings, &["p1".into()], "codex", true, "codex"),
            false
        );
        assert_eq!(
            effective_enabled(&settings, &[], "codex", true, "codex"),
            true
        );
        assert_eq!(
            effective_enabled(&settings, &[], "grok", true, "grok"),
            false
        );
    }

    #[test]
    fn writes_the_same_override_to_every_project_and_preserves_siblings() {
        let patch = patch(
            &settings(),
            &["p1".into(), "p2".into()],
            "codex",
            Some(true),
        );
        let overrides = &patch["projectSettingsOverrides"];
        assert_eq!(overrides["p1"]["projectInstructions"], "keep me");
        assert_eq!(
            overrides["p1"]["providerInstances"]["other"]["enabled"],
            true
        );
        assert_eq!(
            overrides["p1"]["providerInstances"]["codex"]["enabled"],
            true
        );
        assert_eq!(
            overrides["p2"]["providerInstances"]["codex"]["enabled"],
            true
        );
    }

    #[test]
    fn reset_removes_only_the_instance_override_and_nulls_an_empty_entry() {
        let overrides = patch(&settings(), &["p2".into()], "codex", None);
        assert_eq!(overrides["projectSettingsOverrides"]["p2"], Value::Null);

        let settings = json!({
            "projectSettingsOverrides": {
                "p1": {
                    "projectInstructions": "keep",
                    "providerInstances": {"codex": {"enabled": false}}
                }
            }
        });
        let reset = patch(&settings, &["p1".into()], "codex", None);
        assert_eq!(
            reset["projectSettingsOverrides"]["p1"],
            json!({"projectInstructions": "keep", "providerInstances": {}})
        );
    }
}
