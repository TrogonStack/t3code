//! The settings of a thread over a catalog like the one a real environment sends.

use super::*;

fn catalog(extra: impl FnOnce(&mut Value)) -> Value {
    let level = |id: &str, label: &str| json!({"id":id,"label":label,"isDefault":id == "medium"});
    let options = json!({"optionDescriptors":[
        {"id":"effort","type":"select","label":"Reasoning","options":[
            level("low", "Low"), level("medium", "Medium"), level("high", "High"),
            level("xhigh", "Extra High"), level("max", "Max")]},
        {"id":"ultracode","type":"boolean","label":"Ultracode","currentValue":false}
    ]});
    let model = |slug: &str, name: &str| json!({"slug":slug,"name":name,"capabilities":options});
    let mut models = [
        ("claude-opus-5-6", "Claude Opus 5.6"),
        ("claude-sonnet-5-6", "Claude Sonnet 5.6"),
        ("claude-opus-5-5", "Claude Opus 5.5"),
        ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
        ("claude-fable-5-2", "Claude Fable 5.2"),
        ("claude-haiku-5-5", "Claude Haiku 5.5"),
        ("claude-sonnet-5", "Claude Sonnet 5"),
        ("claude-sonnet-4-6", "Claude Sonnet 4.6"),
    ]
    .map(|(slug, name)| model(slug, name));
    models[0]["isDefault"] = json!(true);
    models[6]["isLegacy"] = json!(true);
    models[7]["isLegacy"] = json!(true);
    let routed =
        |slug: &str, name: &str, sub: &str| json!({"slug":slug,"name":name,"subProvider":sub});
    let mut config = config();
    config["providers"] = json!([
        {"instanceId":"claude","driver":"claudeAgent","displayName":"Claude","enabled":true,"installed":true,
         "status":"ready","auth":{"status":"authenticated"},"models":models},
        {"instanceId":"opencode","driver":"opencode","displayName":"OpenCode","enabled":true,"installed":true,
         "status":"ready","auth":{"status":"authenticated"},
         "subProviders":[{"name":"OpenCode Zen"},{"name":"OpenRouter"},
            {"name":"GitHub Copilot","unavailableReason":"Sign in to GitHub Copilot in OpenCode."}],
         "models":[
            routed("zen/big-pickle", "Big Pickle", "OpenCode Zen"),
            routed("zen/glm-5", "GLM 5", "OpenCode Zen"),
            routed("openrouter/gpt-5.6", "GPT-5.6", "OpenRouter"),
            routed("openrouter/kimi", "Kimi K3 with a name too long for one line of a phone", "OpenRouter")]},
        {"instanceId":"codex","driver":"codex","displayName":"Codex","enabled":true,"installed":true,
         "status":"ready","auth":{"status":"authenticated"},"models":[
            {"slug":"gpt-5.5","name":"GPT-5.5","isDefault":true},{"slug":"gpt-5.5-mini","name":"GPT-5.5 Mini"}]}
    ]);
    config["settings"]["favorites"] = json!([{"provider":"claude","model":"claude-sonnet-5-6"}]);
    extra(&mut config);
    config
}

impl Phone {
    fn models(&mut self, config: &Value) {
        self.apply(
            1,
            Update::Models(
                crate::compose::models(config),
                Some(Box::new(Info::decode(config))),
            ),
        );
    }

    fn claude_thread(&mut self, config: &Value) {
        self.short_thread();
        self.with(|app, _| {
            for row in &mut app.environments[0].rows {
                row.model = Some(("claude".into(), "claude-opus-5-6".into()));
            }
        });
        self.models(config);
    }
}

#[test]
fn thread_settings() {
    capture(&[], |phone| {
        phone.claude_thread(&catalog(|_| {}));
        phone.shot("settings--composer");
        phone.tap("pick-model");
        phone.shot("settings--sheet");
        phone.tap("settings-filters");
        phone.shot("settings--filters");
        phone.tap("show-legacy");
        phone.shot_pages("settings--legacy");
        phone.tap("settings-option-effort");
        phone.shot("settings--reasoning");
        phone.tap("settings-choice-high");
        phone.tap("settings-option-runtime");
        phone.shot("settings--runtime");
        phone.tap("settings-back");
        phone.tap("settings-option-manage-hidden");
        phone.shot("settings--manage-hidden");
        phone.tap("settings-search");
        phone.type_text("son");
        phone.shot("settings--search");
        phone.type_text("zzz");
        phone.shot("settings--no-match");
    });
    capture(&[], |phone| {
        phone.claude_thread(&catalog(|config| {
            config["settings"]["favorites"] = json!([]);
        }));
        let state = queue_wire::State {
            hands_off: true,
            ..Default::default()
        };
        phone.apply(1, Update::Queue("done".into(), Arc::new(state)));
        phone.tap("pick-model");
        phone.shot("settings--providers");
        phone.tap("settings-section-opencode");
        phone.tap("settings-section-opencode:sub-provider:OpenRouter");
        phone.shot_pages("settings--backends");
        phone.tap("settings-search");
        phone.type_text("o");
        phone.shot("settings--provider-search");
        phone.tap("settings-filters");
        phone.tap("favorites-only");
        phone.shot("settings--no-favorites");
        phone.tap("settings-filters");
        phone.tap("favorites-only");
        phone.tap("settings-model-gpt-5.5");
        phone.models(&catalog(|config| {
            config["providers"][2]["models"] = json!([]);
        }));
        phone.tap("settings-save");
        phone.shot("settings--pick-lost");
    });
    capture(&[], |phone| {
        phone.claude_thread(&catalog(|config| {
            config["providers"][0]["enabled"] = json!(false);
            config["settings"]["providerInstances"] =
                json!({"claude":{"driver":"claudeAgent","enabled":false}});
        }));
        phone.shot("settings--model-unavailable");
        phone.tap("pick-model");
        phone.shot("settings--no-models");
    });
    capture(&[], |phone| {
        phone.claude_thread(&catalog(|config| {
            config["managedPolicy"] = json!({"organization":"Acme",
                "limits":{"maxRuntimeMode":"auto-accept-edits"}});
        }));
        phone.shot("settings--managed-mode");
        phone.tap("pick-model");
        phone.tap("settings-option-runtime");
        phone.shot("settings--managed-runtime");
    });
    capture(&[], |phone| {
        phone.claude_thread(&catalog(|config| {
            config["providers"][0]["compatibilityAdvisory"] = json!({"status":"broken",
                "message":"Claude Code 2.1.0 has a known problem with resumed sessions. Update it to keep working."});
        }));
        phone.shot("settings--advisory");
    });
}
