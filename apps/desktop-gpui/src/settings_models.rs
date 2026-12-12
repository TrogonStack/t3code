//! The Providers tab's Models section (`ProviderModelsSection.tsx` and
//! `customModelEditor.logic.ts`): the models a provider reports, the custom models saved in its
//! instance config, and the environment-wide model preferences. The view only lays these out.

use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

pub const MAX_CUSTOM_MODEL_LENGTH: usize = 256;
pub const FILTER_THRESHOLD: usize = 8;

/// `REASONING_DESCRIPTOR_IDS` from the web's `modelTraits.ts`: the option ids that mean a model
/// exposes reasoning, plus `thinking`.
pub(crate) const REASONING_DESCRIPTOR_IDS: &[&str] = &[
    "reasoningEffort",
    "effort",
    "reasoning",
    "variant",
    "reasoning_effort",
    "thinking_level",
    "thought_level",
    "thinking",
];

const PROVIDER_ALIAS_SLUGS: &[&str] = &["default", "auto"];

/// One model row: a provider-reported model or a custom model from the instance config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderModel {
    pub slug: String,
    pub name: String,
    pub is_custom: bool,
    pub capabilities: Option<Value>,
    pub short_name: Option<String>,
    pub sub_provider: Option<String>,
    pub legacy: bool,
    pub new: bool,
}

impl ProviderModel {
    pub fn custom(slug: String, name: String, capabilities: Option<Value>) -> Self {
        Self {
            slug,
            name,
            is_custom: true,
            capabilities,
            short_name: None,
            sub_provider: None,
            legacy: false,
            new: false,
        }
    }
}

/// A `customModels` entry of a provider instance's config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomModel {
    pub slug: String,
    pub name: String,
    pub capabilities: Option<Value>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelPreferences {
    pub hidden_models: Vec<String>,
    pub model_order: Vec<String>,
}

/// `normalizeCustomModelSlug`: provider-owned slugs are only trimmed.
pub fn normalize_slug(input: &str) -> Option<String> {
    let trimmed = input.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// `readCustomModelEntries`: strings or `{slug, name, capabilities}` objects, first slug wins.
pub fn custom_models(config: &Value) -> Vec<CustomModel> {
    let Some(entries) = config.get("customModels").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for entry in entries {
        let (slug, name, capabilities) = match entry {
            Value::String(slug) => (Some(slug.clone()), None, None),
            Value::Object(object) => (
                object
                    .get("slug")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                object
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                object.get("capabilities"),
            ),
            _ => (None, None, None),
        };
        let Some(slug) = slug.as_deref().and_then(normalize_slug) else {
            continue;
        };
        if !seen.insert(slug.clone()) {
            continue;
        }
        let name = name
            .as_deref()
            .and_then(normalize_slug)
            .unwrap_or_else(|| slug.clone());
        models.push(CustomModel {
            slug,
            name,
            capabilities: capabilities.and_then(normalize_capabilities),
        });
    }
    models
}

/// The custom models a driver shows. Antigravity has no custom model support.
pub fn custom_models_for(config: &Value, driver: &str) -> Vec<CustomModel> {
    if driver == "antigravity" {
        return Vec::new();
    }
    custom_models(config)
}

fn normalize_capabilities(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let descriptors = object
        .get("optionDescriptors")
        .and_then(Value::as_array)
        .map(|descriptors| {
            descriptors
                .iter()
                .filter_map(normalize_descriptor)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Some(json!({ "optionDescriptors": descriptors }))
}

fn nonempty(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// The schema's descriptor shape, dropping what the custom editor cannot carry.
fn normalize_descriptor(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let id = nonempty(object.get("id"))?;
    let label = nonempty(object.get("label"))?;
    let kind = object.get("type").and_then(Value::as_str)?;
    let description = nonempty(object.get("description"));
    let mut descriptor = Map::new();
    descriptor.insert("id".into(), json!(id));
    descriptor.insert("label".into(), json!(label));
    descriptor.insert("type".into(), json!(kind));
    if let Some(description) = description {
        descriptor.insert("description".into(), json!(description));
    }
    if let Some(role) = object.get("role").and_then(Value::as_str)
        && (role == "mode" || (kind == "select" && role == "reasoning"))
    {
        descriptor.insert("role".into(), json!(role));
    }
    match kind {
        "boolean" => {
            if let Some(current) = object.get("currentValue").and_then(Value::as_bool) {
                descriptor.insert("currentValue".into(), json!(current));
            }
        }
        "select" => {
            let options = object
                .get("options")
                .and_then(Value::as_array)
                .map(|options| {
                    options
                        .iter()
                        .filter_map(normalize_choice)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            descriptor.insert("options".into(), Value::Array(options));
            if let Some(current) = nonempty(object.get("currentValue")) {
                descriptor.insert("currentValue".into(), json!(current));
            }
            if let Some(values) = object.get("promptInjectedValues").and_then(Value::as_array) {
                let values: Vec<_> = values
                    .iter()
                    .filter_map(|value| nonempty(Some(value)))
                    .collect();
                descriptor.insert("promptInjectedValues".into(), json!(values));
            }
        }
        _ => return None,
    }
    Some(Value::Object(descriptor))
}

fn normalize_choice(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let id = nonempty(object.get("id"))?;
    let label = nonempty(object.get("label"))?;
    let mut choice = Map::new();
    choice.insert("id".into(), json!(id));
    choice.insert("label".into(), json!(label));
    if let Some(description) = nonempty(object.get("description")) {
        choice.insert("description".into(), json!(description));
    }
    if object.get("isDefault").and_then(Value::as_bool) == Some(true) {
        choice.insert("isDefault".into(), json!(true));
    }
    Some(Value::Object(choice))
}

/// `toCustomModelSetting`: a bare slug when it has no display name or options.
pub fn custom_model_setting(model: &CustomModel) -> Value {
    let name = normalize_slug(&model.name).unwrap_or_else(|| model.slug.clone());
    let descriptors = model
        .capabilities
        .as_ref()
        .and_then(|capabilities| capabilities.get("optionDescriptors"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if name == model.slug && descriptors.is_empty() {
        return json!(model.slug);
    }
    let mut entry = Map::new();
    entry.insert("slug".into(), json!(model.slug));
    if name != model.slug {
        entry.insert("name".into(), json!(name));
    }
    if !descriptors.is_empty() {
        entry.insert(
            "capabilities".into(),
            json!({ "optionDescriptors": descriptors }),
        );
    }
    Value::Object(entry)
}

/// The instance config with `customModels` replaced, keeping every other key.
pub fn with_custom_models(config: &Value, models: &[CustomModel]) -> Value {
    let mut config = config.as_object().cloned().unwrap_or_default();
    config.insert(
        "customModels".into(),
        Value::Array(models.iter().map(custom_model_setting).collect()),
    );
    Value::Object(config)
}

/// `readInstanceModelPreferences`.
pub fn preferences(settings: &Value, instance_id: &str) -> ModelPreferences {
    let Some(preferences) = settings
        .get("providerModelPreferences")
        .and_then(|preferences| preferences.get(instance_id))
    else {
        return ModelPreferences::default();
    };
    if preferences.get("hiddenModels").is_none() {
        return ModelPreferences::default();
    }
    let strings = |key: &str| {
        preferences
            .get(key)
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    ModelPreferences {
        hidden_models: strings("hiddenModels"),
        model_order: strings("modelOrder"),
    }
}

/// The starred model slugs of one instance, in settings order.
pub fn favorites(settings: &Value, instance_id: &str) -> Vec<String> {
    settings
        .get("favorites")
        .and_then(Value::as_array)
        .map(|favorites| {
            favorites
                .iter()
                .filter(|favorite| {
                    favorite.get("provider").and_then(Value::as_str) == Some(instance_id)
                })
                .filter_map(|favorite| favorite.get("model").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// `deriveProviderModelsForDisplay`: the provider's built-ins, then the saved custom models.
/// Live custom snapshots only supply capabilities for an entry that has none.
pub fn merged_models(server: &[ProviderModel], custom: &[CustomModel]) -> Vec<ProviderModel> {
    let live_custom: HashMap<&str, &ProviderModel> = server
        .iter()
        .filter(|model| model.is_custom)
        .map(|model| (model.slug.as_str(), model))
        .collect();
    let built_ins: Vec<ProviderModel> = server
        .iter()
        .filter(|model| !model.is_custom)
        .cloned()
        .collect();
    let built_in_slugs: HashSet<String> =
        built_ins.iter().map(|model| model.slug.clone()).collect();
    let mut seen = HashSet::new();
    let mut merged = built_ins;
    for entry in custom {
        if built_in_slugs.contains(&entry.slug) || !seen.insert(entry.slug.clone()) {
            continue;
        }
        let capabilities = entry.capabilities.clone().or_else(|| {
            live_custom
                .get(entry.slug.as_str())
                .and_then(|model| model.capabilities.clone())
        });
        merged.push(ProviderModel::custom(
            entry.slug.clone(),
            entry.name.clone(),
            capabilities,
        ));
    }
    merged
}

/// `sortModelsForProviderInstance` with `groupFavorites`, then the section's three groups.
pub fn grouped_models(
    models: &[ProviderModel],
    favorites: &[String],
    hidden: &[String],
    order: &[String],
) -> Vec<ProviderModel> {
    let favorite_set: HashSet<&str> = favorites.iter().map(String::as_str).collect();
    let hidden_set: HashSet<&str> = hidden.iter().map(String::as_str).collect();
    let rank: HashMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(index, slug)| (slug.as_str(), index))
        .collect();
    let mut indexed: Vec<(usize, &ProviderModel)> = models.iter().enumerate().collect();
    indexed.sort_by_key(|(index, model)| {
        (
            !favorite_set.contains(model.slug.as_str()),
            rank.get(model.slug.as_str()).copied().unwrap_or(usize::MAX),
            *index,
        )
    });
    let ordered: Vec<ProviderModel> = indexed
        .into_iter()
        .map(|(_, model)| model.clone())
        .collect();
    let is_hidden =
        |model: &ProviderModel| !model.is_custom && hidden_set.contains(model.slug.as_str());
    let mut grouped = Vec::with_capacity(ordered.len());
    grouped.extend(
        ordered
            .iter()
            .filter(|model| favorite_set.contains(model.slug.as_str()))
            .cloned(),
    );
    grouped.extend(
        ordered
            .iter()
            .filter(|model| !favorite_set.contains(model.slug.as_str()) && !is_hidden(model))
            .cloned(),
    );
    grouped.extend(
        ordered
            .into_iter()
            .filter(|model| !favorite_set.contains(model.slug.as_str()) && is_hidden(model)),
    );
    grouped
}

/// The models that keep a row even when the provider no longer reports them, so their star can
/// be cleared (`unreportedFavoriteModels`).
pub fn with_unreported_favorites(
    models: &[ProviderModel],
    favorites: &[String],
) -> Vec<ProviderModel> {
    let reported: HashSet<&str> = models.iter().map(|model| model.slug.as_str()).collect();
    let mut listed = models.to_vec();
    listed.extend(
        favorites
            .iter()
            .filter(|slug| !reported.contains(slug.as_str()))
            .map(|slug| ProviderModel {
                slug: slug.clone(),
                name: slug.clone(),
                is_custom: false,
                capabilities: None,
                short_name: None,
                sub_provider: None,
                legacy: false,
                new: false,
            }),
    );
    listed
}

fn capability_descriptors(model: &ProviderModel) -> &[Value] {
    model
        .capabilities
        .as_ref()
        .and_then(|capabilities| capabilities.get("optionDescriptors"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn is_reasoning_descriptor(descriptor: &Value) -> bool {
    let id = descriptor.get("id").and_then(Value::as_str).unwrap_or("");
    let reasoning_role = descriptor.get("type").and_then(Value::as_str) == Some("select")
        && descriptor.get("role").and_then(Value::as_str) == Some("reasoning");
    reasoning_role || REASONING_DESCRIPTOR_IDS.contains(&id)
}

pub fn has_reasoning_control(model: &ProviderModel) -> bool {
    capability_descriptors(model)
        .iter()
        .any(is_reasoning_descriptor)
}

fn has_fast_mode(descriptor: &Value) -> bool {
    let id = descriptor.get("id").and_then(Value::as_str).unwrap_or("");
    if id == "fastMode" {
        return true;
    }
    id == "serviceTier"
        && descriptor.get("type").and_then(Value::as_str) == Some("select")
        && descriptor
            .get("options")
            .and_then(Value::as_array)
            .is_some_and(|options| {
                options.iter().any(|option| {
                    option.get("id").and_then(Value::as_str) == Some("fast")
                        || option.get("label").and_then(Value::as_str) == Some("Fast")
                })
            })
}

/// `describeModelCapabilities`: the badges a model row shows beside its name. Reasoning is the
/// norm, so only its absence is labeled, and only when another model in the list has it.
pub fn capability_labels(model: &ProviderModel, flag_missing_reasoning: bool) -> Vec<&'static str> {
    let descriptors = capability_descriptors(model);
    let mut labels = Vec::new();
    if descriptors.iter().any(has_fast_mode) {
        labels.push("Fast mode");
    }
    if flag_missing_reasoning
        && !model.is_custom
        && model.capabilities.is_some()
        && !PROVIDER_ALIAS_SLUGS.contains(&model.slug.as_str())
        && !has_reasoning_control(model)
    {
        labels.push("No reasoning");
    }
    labels
}

/// `nextHiddenModelsForBulkToggle`.
pub fn next_hidden_for_bulk(models: &[ProviderModel], hidden: &[String]) -> Vec<String> {
    let built_in: Vec<&str> = models
        .iter()
        .filter(|model| !model.is_custom)
        .map(|model| model.slug.as_str())
        .collect();
    let built_in_set: HashSet<&str> = built_in.iter().copied().collect();
    let all_hidden = !built_in.is_empty()
        && built_in
            .iter()
            .all(|slug| hidden.iter().any(|hidden| hidden == slug));
    if all_hidden {
        return hidden
            .iter()
            .filter(|slug| !built_in_set.contains(slug.as_str()))
            .cloned()
            .collect();
    }
    let mut next = hidden.to_vec();
    for slug in built_in {
        if !next.iter().any(|hidden| hidden == slug) {
            next.push(slug.to_owned());
        }
    }
    next
}

pub fn set_models_hidden(provider: &str, changes: &[(&str, bool)]) -> Value {
    json!({
        "setModelsHidden": changes
            .iter()
            .map(|(model, hidden)| json!({"provider": provider, "model": model, "hidden": hidden}))
            .collect::<Vec<_>>()
    })
}

pub fn set_model_favorite(provider: &str, slug: &str, favorite: bool) -> Value {
    json!({"setModelFavorites": [{"provider": provider, "model": slug, "favorite": favorite}]})
}

pub fn set_model_order(provider: &str, order: &[String]) -> Value {
    json!({"setProviderModelOrder": {"provider": provider, "modelOrder": order}})
}

/// The slice of `applyServerSettingsPatch` that edits model preferences.
pub fn apply_settings_patch(settings: &mut Value, patch: &Value) {
    if !settings.is_object() {
        *settings = json!({});
    }
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    if let Some(favorites) = patch.get("favorites") {
        root.insert("favorites".into(), favorites.clone());
    }
    if let Some(preferences) = patch.get("providerModelPreferences") {
        root.insert("providerModelPreferences".into(), preferences.clone());
    }
    if let Some(changes) = patch.get("setModelFavorites").and_then(Value::as_array) {
        let mut favorites = root
            .get("favorites")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for change in changes {
            let (Some(provider), Some(model)) = (
                change.get("provider").and_then(Value::as_str),
                change.get("model").and_then(Value::as_str),
            ) else {
                continue;
            };
            let favorite = change.get("favorite").and_then(Value::as_bool) == Some(true);
            favorites.retain(|entry| {
                entry.get("provider").and_then(Value::as_str) != Some(provider)
                    || entry.get("model").and_then(Value::as_str) != Some(model)
            });
            if favorite {
                favorites.push(json!({"provider": provider, "model": model}));
            }
        }
        root.insert("favorites".into(), Value::Array(favorites));
    }
    if let Some(changes) = patch.get("setModelsHidden").and_then(Value::as_array)
        && !changes.is_empty()
    {
        let mut preferences = root
            .get("providerModelPreferences")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for change in changes {
            let (Some(provider), Some(model)) = (
                change.get("provider").and_then(Value::as_str),
                change.get("model").and_then(Value::as_str),
            ) else {
                continue;
            };
            let hidden = change.get("hidden").and_then(Value::as_bool) == Some(true);
            let entry = preferences
                .entry(provider.to_owned())
                .or_insert_with(|| json!({"hiddenModels": [], "modelOrder": []}));
            let mut hidden_models: Vec<String> = entry
                .get("hiddenModels")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            hidden_models.retain(|candidate| candidate != model);
            if hidden {
                hidden_models.push(model.to_owned());
            }
            if let Some(entry) = entry.as_object_mut() {
                entry.insert("hiddenModels".into(), json!(hidden_models));
                entry
                    .entry("modelOrder".to_owned())
                    .or_insert_with(|| json!([]));
            }
        }
        root.insert(
            "providerModelPreferences".into(),
            Value::Object(preferences),
        );
    }
    if let Some(order) = patch.get("setProviderModelOrder") {
        let (Some(provider), Some(model_order)) = (
            order.get("provider").and_then(Value::as_str),
            order.get("modelOrder").and_then(Value::as_array),
        ) else {
            return;
        };
        let mut preferences = root
            .get("providerModelPreferences")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let entry = preferences
            .entry(provider.to_owned())
            .or_insert_with(|| json!({"hiddenModels": [], "modelOrder": []}));
        if let Some(entry) = entry.as_object_mut() {
            entry.insert("modelOrder".into(), Value::Array(model_order.clone()));
            entry
                .entry("hiddenModels".to_owned())
                .or_insert_with(|| json!([]));
        }
        root.insert(
            "providerModelPreferences".into(),
            Value::Object(preferences),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(slug: &str, custom: bool) -> ProviderModel {
        ProviderModel {
            slug: slug.to_owned(),
            name: slug.to_uppercase(),
            is_custom: custom,
            capabilities: None,
            short_name: None,
            sub_provider: None,
            legacy: false,
            new: false,
        }
    }

    #[test]
    fn custom_entries_read_strings_and_objects_like_the_web() {
        let config = json!({"customModels": [
            " bare ",
            {"slug": "named", "name": " Named "},
            {"slug": "bare", "name": "duplicate"},
            {"slug": " ", "name": "empty"},
            {"slug": "with-caps", "capabilities": {"optionDescriptors": [
                {"id": "effort", "label": "Effort", "type": "select", "options": [
                    {"id": "low", "label": "Low"}
                ]}
            ]}},
            {"slug": "bad-caps", "capabilities": 7}
        ]});
        let models = custom_models(&config);
        assert_eq!(models.len(), 4);
        assert_eq!(
            models[0],
            CustomModel {
                slug: "bare".into(),
                name: "bare".into(),
                capabilities: None
            }
        );
        assert_eq!(models[1].name, "Named");
        assert_eq!(models[3].slug, "bad-caps");
        assert!(models[3].capabilities.is_none());
    }

    #[test]
    fn custom_models_write_back_in_the_settings_shape() {
        let config = json!({"binaryPath": "codex", "customModels": ["old"]});
        let models = vec![
            CustomModel {
                slug: "plain".into(),
                name: "plain".into(),
                capabilities: None,
            },
            CustomModel {
                slug: "named".into(),
                name: "Named".into(),
                capabilities: Some(json!({"optionDescriptors": [
                    {"id": "fast", "label": "Fast", "type": "boolean", "currentValue": true}
                ]})),
            },
        ];
        let next = with_custom_models(&config, &models);
        assert_eq!(next["binaryPath"], json!("codex"));
        assert_eq!(
            next["customModels"],
            json!([
                "plain",
                {"slug": "named", "name": "Named", "capabilities": {"optionDescriptors": [
                    {"id": "fast", "label": "Fast", "type": "boolean", "currentValue": true}
                ]}}
            ])
        );
        assert_eq!(with_custom_models(&config, &[])["customModels"], json!([]));
    }

    #[test]
    fn saving_a_sibling_model_preserves_existing_option_roles() {
        let config = json!({"customModels": [{"slug": "existing", "capabilities": {
            "optionDescriptors": [{
                "id": "thought_level", "label": "Effort", "type": "select", "role": "reasoning",
                "options": [{"id": "deep", "label": "Deep"}], "promptInjectedValues": ["deep"]
            }]
        }}]});
        let mut models = custom_models(&config);
        models.push(CustomModel {
            slug: "new".into(),
            name: "new".into(),
            capabilities: None,
        });
        let updated = with_custom_models(&config, &models);
        assert_eq!(updated["customModels"][0], config["customModels"][0]);
    }

    #[test]
    fn saved_custom_models_replace_stale_provider_snapshots() {
        let mut stale = model("mine", true);
        stale.capabilities =
            Some(json!({"optionDescriptors": [{"id": "old", "label": "Old", "type": "boolean"}]}));
        let server = vec![model("built-in", false), stale, model("other", false)];
        let custom = vec![CustomModel {
            slug: "mine".into(),
            name: "Mine".into(),
            capabilities: None,
        }];
        let merged = merged_models(&server, &custom);
        assert_eq!(
            merged
                .iter()
                .map(|model| model.slug.as_str())
                .collect::<Vec<_>>(),
            ["built-in", "other", "mine"]
        );
        assert_eq!(merged[2].name, "Mine");
        assert_eq!(
            merged[2].capabilities,
            Some(json!({"optionDescriptors": [{"id": "old", "label": "Old", "type": "boolean"}]}))
        );
    }

    #[test]
    fn grouping_sorts_favorites_then_visible_then_hidden() {
        let models = vec![
            model("a", false),
            model("b", false),
            model("c", false),
            model("d", false),
        ];
        let grouped = grouped_models(
            &models,
            &["c".into()],
            &["a".into()],
            &["d".into(), "b".into()],
        );
        let slugs: Vec<&str> = grouped.iter().map(|model| model.slug.as_str()).collect();
        assert_eq!(slugs, ["c", "d", "b", "a"]);
    }

    fn capabilities(descriptors: Value) -> Option<Value> {
        Some(json!({"optionDescriptors": descriptors}))
    }

    #[test]
    fn capability_badges_match_the_web_rows() {
        let mut fast = model("claude-opus", false);
        fast.capabilities = capabilities(json!([
            {"id": "effort", "label": "Effort", "type": "select", "role": "reasoning",
             "options": []},
            {"id": "fastMode", "label": "Fast Mode", "type": "boolean", "currentValue": false}
        ]));
        assert_eq!(capability_labels(&fast, true), ["Fast mode"]);

        let mut service_tier = model("gpt-6", false);
        service_tier.capabilities = capabilities(json!([
            {"id": "reasoningEffort", "label": "Reasoning", "type": "select", "options": []},
            {"id": "serviceTier", "label": "Speed", "type": "select", "options": [
                {"id": "standard", "label": "Standard"},
                {"id": "fast", "label": "Fast"}
            ]}
        ]));
        assert_eq!(capability_labels(&service_tier, true), ["Fast mode"]);

        let mut plain = model("plain", false);
        plain.capabilities = capabilities(json!([
            {"id": "contextWindow", "label": "Context", "type": "select", "options": []}
        ]));
        assert_eq!(capability_labels(&plain, true), ["No reasoning"]);
        assert!(capability_labels(&plain, false).is_empty());

        let mut alias = model("default", false);
        alias.capabilities = plain.capabilities.clone();
        assert!(capability_labels(&alias, true).is_empty());
        let mut auto = model("auto", false);
        auto.capabilities = plain.capabilities.clone();
        assert!(capability_labels(&auto, true).is_empty());

        let custom = ProviderModel {
            is_custom: true,
            ..model("mine", true)
        };
        assert!(capability_labels(&custom, true).is_empty());
        let mut custom_fast = ProviderModel {
            is_custom: true,
            ..model("mine-fast", true)
        };
        custom_fast.capabilities = capabilities(json!([
            {"id": "fastMode", "label": "Fast Mode", "type": "boolean"}
        ]));
        assert_eq!(capability_labels(&custom_fast, true), ["Fast mode"]);
        assert!(capability_labels(&model("no-caps", false), true).is_empty());

        for descriptor in [
            json!({"id": "thought_level", "label": "Thinking", "type": "select", "options": []}),
            json!({"id": "thinking", "label": "Thinking", "type": "boolean"}),
            json!({"id": "custom-effort", "label": "Effort", "type": "select",
                   "role": "reasoning", "options": []}),
        ] {
            let mut reasoning = model("reasoning", false);
            reasoning.capabilities = capabilities(json!([descriptor]));
            assert!(has_reasoning_control(&reasoning));
            assert!(capability_labels(&reasoning, true).is_empty());
        }
    }

    #[test]
    fn bulk_toggle_hides_every_built_in_then_restores_only_the_previous_set() {
        let models = vec![model("a", false), model("b", false), model("custom", true)];
        let hidden = vec!["elsewhere".into()];
        let hidden = next_hidden_for_bulk(&models, &hidden);
        assert_eq!(hidden, ["elsewhere", "a", "b"]);
        assert_eq!(next_hidden_for_bulk(&models, &hidden), ["elsewhere"]);
    }

    #[test]
    fn preference_patches_apply_like_the_server_reducer() {
        let mut settings = json!({"providerModelPreferences": {"codex": {"hiddenModels": ["a"], "modelOrder": ["b"]}}});
        apply_settings_patch(
            &mut settings,
            &json!({"setModelFavorites": [{"provider": "codex", "model": "b", "favorite": true}]}),
        );
        apply_settings_patch(
            &mut settings,
            &json!({"setModelsHidden": [
                {"provider": "codex", "model": "a", "hidden": false},
                {"provider": "codex", "model": "c", "hidden": true}
            ]}),
        );
        apply_settings_patch(
            &mut settings,
            &json!({"setProviderModelOrder": {"provider": "codex", "modelOrder": ["c", "b"]}}),
        );
        assert_eq!(
            settings["favorites"],
            json!([{"provider": "codex", "model": "b"}])
        );
        assert_eq!(
            settings["providerModelPreferences"]["codex"],
            json!({"hiddenModels": ["c"], "modelOrder": ["c", "b"]})
        );
        apply_settings_patch(
            &mut settings,
            &json!({"setModelFavorites": [{"provider": "codex", "model": "b", "favorite": false}]}),
        );
        assert_eq!(settings["favorites"], json!([]));
    }
}
