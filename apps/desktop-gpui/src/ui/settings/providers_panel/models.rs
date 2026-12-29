//! The provider editor's Models section (`ProviderModelsSection.tsx` and
//! `CustomModelEditor.tsx`). Model preferences are environment-wide settings; custom models live
//! in the selected instance's config. Both are optimistic writes through the panel.

use super::devices_panel::widgets::warning;
use super::*;
use crate::localization::settings_text as tr;
use crate::settings_models::{self as logic, CustomModel, ProviderModel};
use gpui::Subscription;
use gpui_component::input::{InputEvent, InputState};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(super) struct Models {
    filter: Entity<InputState>,
    add: Option<Add>,
    editing: Option<Editor>,
    save: Option<Save>,
    clear_filter: bool,
    /// A row toggled on its own keeps its group until a bulk toggle or remount, as the web's
    /// `heldPlacements` does, so flipping several switches never moves rows under the cursor.
    held_placements: HashMap<Placement, bool>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Placement {
    environment: String,
    instance: String,
    slug: String,
}

struct Add {
    environment: String,
    instance_id: String,
    driver: String,
    input: Entity<InputState>,
    error: Option<String>,
    _subscription: Subscription,
}

struct Save {
    token: u64,
    kind: SaveKind,
}

#[derive(Clone)]
enum SaveKind {
    Add,
    Edit(String),
}

struct Editor {
    environment: String,
    instance_id: String,
    driver: String,
    slug: String,
    name: Entity<InputState>,
    descriptors: Vec<DescriptorEditor>,
    error: Option<String>,
    copy_open: bool,
    _subscription: Subscription,
}

struct DescriptorEditor {
    id: Entity<InputState>,
    label: Entity<InputState>,
    kind: DescriptorKind,
    choices: Vec<ChoiceEditor>,
    description: Option<String>,
    current_boolean: Option<bool>,
    _subscriptions: Vec<Subscription>,
}

struct ChoiceEditor {
    id: Entity<InputState>,
    label: Entity<InputState>,
    is_default: bool,
    description: Option<String>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DescriptorKind {
    Select,
    Boolean,
}

#[derive(Clone)]
struct DescriptorDraft {
    id: String,
    label: String,
    kind: DescriptorKind,
    choices: Vec<ChoiceDraft>,
    description: Option<String>,
    current_boolean: Option<bool>,
}

#[derive(Clone)]
struct ChoiceDraft {
    id: String,
    label: String,
    is_default: bool,
    description: Option<String>,
}

struct Preset {
    id: &'static str,
    label: &'static str,
    kind: DescriptorKind,
    choices: &'static [(&'static str, &'static str, bool)],
}

const EFFORT: &[(&str, &str, bool)] = &[
    ("low", "Low", false),
    ("medium", "Medium", true),
    ("high", "High", false),
    ("xhigh", "Extra High", false),
];

const CODEX_PRESETS: &[Preset] = &[
    Preset {
        id: "reasoningEffort",
        label: "Reasoning",
        kind: DescriptorKind::Select,
        choices: EFFORT,
    },
    Preset {
        id: "serviceTier",
        label: "Speed",
        kind: DescriptorKind::Select,
        choices: &[("default", "Standard", true), ("fast", "Fast", false)],
    },
];

const CLAUDE_PRESETS: &[Preset] = &[
    Preset {
        id: "effort",
        label: "Reasoning",
        kind: DescriptorKind::Select,
        choices: &[
            ("low", "Low", false),
            ("medium", "Medium", false),
            ("high", "High", true),
            ("xhigh", "Extra High", false),
            ("max", "Max", false),
        ],
    },
    Preset {
        id: "fastMode",
        label: "Fast Mode",
        kind: DescriptorKind::Boolean,
        choices: &[],
    },
    Preset {
        id: "thinking",
        label: "Thinking",
        kind: DescriptorKind::Boolean,
        choices: &[],
    },
];

const CURSOR_PRESETS: &[Preset] = &[
    Preset {
        id: "reasoning",
        label: "Reasoning",
        kind: DescriptorKind::Select,
        choices: EFFORT,
    },
    Preset {
        id: "fastMode",
        label: "Fast Mode",
        kind: DescriptorKind::Boolean,
        choices: &[],
    },
    Preset {
        id: "thinking",
        label: "Thinking",
        kind: DescriptorKind::Boolean,
        choices: &[],
    },
];

const PI_PRESETS: &[Preset] = &[Preset {
    id: "thinking",
    label: "Thinking",
    kind: DescriptorKind::Select,
    choices: &[
        ("off", "Off", false),
        ("minimal", "Minimal", false),
        ("low", "Low", false),
        ("medium", "Medium", true),
        ("high", "High", false),
        ("xhigh", "Extra High", false),
        ("max", "Max", false),
    ],
}];

const OPENCODE_PRESETS: &[Preset] = &[
    Preset {
        id: "variant",
        label: "Reasoning",
        kind: DescriptorKind::Select,
        choices: EFFORT,
    },
    Preset {
        id: "agent",
        label: "Agent",
        kind: DescriptorKind::Select,
        choices: &[("build", "Build", true), ("plan", "Plan", false)],
    },
];

fn presets(driver: &str) -> &'static [Preset] {
    match driver {
        "codex" => CODEX_PRESETS,
        "claudeAgent" => CLAUDE_PRESETS,
        "cursor" => CURSOR_PRESETS,
        "pi" => PI_PRESETS,
        "opencode" => OPENCODE_PRESETS,
        _ => &[],
    }
}

fn xs(
    id: impl Into<gpui::ElementId>,
    variant: Variant,
    enabled: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    button(id, variant, enabled, cx)
        .h(px(24.))
        .px(px(7.))
        .gap(px(4.))
        .text_size(px(12.))
        .line_height(px(16.))
}

impl Models {
    pub(super) fn new(window: &mut Window, cx: &mut Context<ProvidersPanel>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Filter models")));
        let subscription = cx.subscribe_in(&filter, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            filter,
            add: None,
            editing: None,
            save: None,
            clear_filter: false,
            held_placements: HashMap::new(),
            _subscriptions: vec![subscription],
        }
    }

    pub(super) fn reset(&mut self) {
        self.add = None;
        self.editing = None;
        self.save = None;
        self.clear_filter = false;
        self.held_placements.clear();
    }

    pub(super) fn close_editor(&mut self) {
        self.editing = None;
    }

    fn take_clear_filter(&mut self) -> bool {
        std::mem::take(&mut self.clear_filter)
    }

    fn hold_placement(&mut self, environment: &str, instance: &str, slug: &str, hidden: bool) {
        self.held_placements
            .entry(Placement {
                environment: environment.to_owned(),
                instance: instance.to_owned(),
                slug: slug.to_owned(),
            })
            .or_insert(hidden);
    }

    /// The slugs the section groups as hidden: the saved state, except for rows the user toggled
    /// individually, which keep the group they were in when first toggled.
    fn placed_hidden(
        &self,
        environment: &str,
        instance: &str,
        models: &[ProviderModel],
        hidden: &[String],
    ) -> Vec<String> {
        let hidden: HashSet<&str> = hidden.iter().map(String::as_str).collect();
        models
            .iter()
            .filter(|model| !model.is_custom)
            .filter(|model| {
                self.held_placements
                    .get(&Placement {
                        environment: environment.to_owned(),
                        instance: instance.to_owned(),
                        slug: model.slug.clone(),
                    })
                    .copied()
                    .unwrap_or_else(|| hidden.contains(model.slug.as_str()))
            })
            .map(|model| model.slug.clone())
            .collect()
    }

    pub(super) fn on_call(&mut self, token: u64, event: &CallEvent) {
        let Some(save) = self.save.take() else {
            return;
        };
        if save.token != token {
            self.save = Some(save);
            return;
        }
        match event {
            CallEvent::Done(_) => match save.kind {
                SaveKind::Add => {
                    self.add = None;
                    self.clear_filter = true;
                }
                SaveKind::Edit(_) => self.editing = None,
            },
            CallEvent::Failed(message) => match save.kind {
                SaveKind::Add => {
                    if let Some(add) = &mut self.add {
                        add.error = Some(message.clone());
                    }
                }
                SaveKind::Edit(slug) => {
                    if let Some(editor) = &mut self.editing
                        && editor.slug == slug
                    {
                        editor.error = Some(message.clone());
                    }
                }
            },
            CallEvent::Progress(_) => self.save = Some(save),
        }
    }
}

impl ProvidersPanel {
    fn instance_config_for(&self, environment: &str, instance_id: &str) -> Value {
        let Some(settings) = self.environment_settings(environment) else {
            return json!({});
        };
        settings
            .get("providerInstances")
            .and_then(|instances| instances.get(instance_id))
            .and_then(|instance| instance.get("config"))
            .cloned()
            .unwrap_or_else(|| json!({}))
    }

    fn custom_models_for(
        &self,
        environment: &str,
        instance_id: &str,
        driver: &str,
    ) -> Vec<CustomModel> {
        logic::custom_models_for(&self.instance_config_for(environment, instance_id), driver)
    }

    pub(super) fn model_data_for(
        &self,
        environment: &str,
        instance: &InstanceRow,
    ) -> (
        Vec<ProviderModel>,
        Vec<CustomModel>,
        logic::ModelPreferences,
        Vec<String>,
    ) {
        let custom = self.custom_models_for(environment, &instance.id, &instance.driver);
        let models = logic::merged_models(&instance.models, &custom);
        let settings = self
            .environment_settings(environment)
            .cloned()
            .unwrap_or_else(|| json!({}));
        let preferences = logic::preferences(&settings, &instance.id);
        let favorites = logic::favorites(&settings, &instance.id);
        (models, custom, preferences, favorites)
    }

    fn open_model_add_for(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.models.add.is_some() {
            self.models.add = None;
            cx.notify();
            return;
        }
        let placeholder = match instance.driver.as_str() {
            "codex" => "gpt-6.7-codex-ultra-preview",
            "claudeAgent" => "claude-sonnet-5",
            "cursor" => "claude-sonnet-4-6",
            "opencode" => "openai/gpt-5",
            "pi" => "anthropic/claude-sonnet-5",
            _ => "model-slug",
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_model_add(cx);
            }
        });
        self.models.add = Some(Add {
            environment: environment.to_owned(),
            instance_id: instance.id.clone(),
            driver: instance.driver.clone(),
            input,
            error: None,
            _subscription: subscription,
        });
        let focus = self
            .models
            .add
            .as_ref()
            .map(|add| add.input.read(cx).focus_handle(cx));
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn cancel_model_add(&mut self, cx: &mut Context<Self>) {
        self.models.add = None;
        cx.notify();
    }

    fn submit_model_add(&mut self, cx: &mut Context<Self>) {
        let Some(add) = self.models.add.as_ref() else {
            return;
        };
        if self.models.save.is_some() {
            return;
        }
        let environment = add.environment.clone();
        let instance_id = add.instance_id.clone();
        let driver = add.driver.clone();
        let typed = add.input.read(cx).value().to_string();
        let Some(slug) = logic::normalize_slug(&typed) else {
            self.set_add_error("Enter a model slug.", cx);
            return;
        };
        let Some(instance) = self
            .environment_instances(&environment)
            .and_then(|instances| instances.iter().find(|instance| instance.id == instance_id))
            .cloned()
        else {
            return;
        };
        let (models, custom, _, _) = self.model_data_for(&environment, &instance);
        if models
            .iter()
            .any(|model| !model.is_custom && model.slug == slug)
        {
            self.set_add_error("That model is already built in.", cx);
            return;
        }
        if slug.encode_utf16().count() > logic::MAX_CUSTOM_MODEL_LENGTH {
            self.set_add_error("Model slugs must be 256 characters or less.", cx);
            return;
        }
        if custom.iter().any(|model| model.slug == slug) {
            self.set_add_error("That custom model is already saved.", cx);
            return;
        }
        let mut next = custom;
        next.push(CustomModel {
            slug: slug.clone(),
            name: slug,
            capabilities: None,
        });
        let sent = self.write_custom_models_for(&environment, &instance_id, &driver, &next, cx);
        match sent {
            Some(token) => {
                self.models.save = Some(Save {
                    token,
                    kind: SaveKind::Add,
                });
                if let Some(add) = &mut self.models.add {
                    add.error = None;
                }
            }
            None => self.set_add_error("Could not reach the server.", cx),
        }
        cx.notify();
    }

    fn set_add_error(&mut self, message: &str, cx: &mut Context<Self>) {
        if let Some(add) = &mut self.models.add {
            add.error = Some(message.to_owned());
        }
        cx.notify();
    }

    #[cfg(test)]
    fn toggle_model_favorite(&mut self, instance_id: &str, slug: &str, cx: &mut Context<Self>) {
        self.toggle_model_favorite_for("primary", instance_id, slug, cx);
    }

    pub(super) fn toggle_model_favorite_for(
        &mut self,
        environment: &str,
        instance_id: &str,
        slug: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.environment_settings(environment) else {
            return;
        };
        let favorites = logic::favorites(settings, instance_id);
        let favorite = !favorites.iter().any(|model| model == slug);
        let patch = logic::set_model_favorite(instance_id, slug, favorite);
        self.write_model_patch_for(environment, patch, cx);
    }

    #[cfg(test)]
    fn set_model_hidden(
        &mut self,
        instance_id: &str,
        slug: &str,
        hidden: bool,
        cx: &mut Context<Self>,
    ) {
        self.set_model_hidden_for("primary", instance_id, slug, hidden, cx);
    }

    fn set_model_hidden_for(
        &mut self,
        environment: &str,
        instance_id: &str,
        slug: &str,
        hidden: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.environment_settings(environment) else {
            return;
        };
        let hidden_now = logic::preferences(settings, instance_id)
            .hidden_models
            .iter()
            .any(|model| model == slug);
        if hidden == hidden_now {
            return;
        }
        let patch = logic::set_models_hidden(instance_id, &[(slug, hidden)]);
        if self.write_model_patch_for(environment, patch, cx)
            && self.scope_environment(cx).as_deref() == Some(environment)
            && self
                .selected_instance_for(environment, cx)
                .is_some_and(|instance| instance.id == instance_id)
        {
            self.models
                .hold_placement(environment, instance_id, slug, hidden_now);
        }
    }

    #[cfg(test)]
    fn set_all_models_hidden(
        &mut self,
        instance: &InstanceRow,
        hidden: &[String],
        cx: &mut Context<Self>,
    ) {
        self.set_all_models_hidden_for("primary", instance, hidden, cx);
    }

    fn set_all_models_hidden_for(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        hidden: &[String],
        cx: &mut Context<Self>,
    ) {
        let next = logic::next_hidden_for_bulk(&instance.models, hidden);
        let changes: Vec<Value> = instance
            .models
            .iter()
            .filter(|model| !model.is_custom)
            .map(|model| {
                json!({
                    "provider": instance.id,
                    "model": model.slug,
                    "hidden": next.iter().any(|slug| slug == &model.slug),
                })
            })
            .collect();
        if self.write_model_patch_for(environment, json!({"setModelsHidden": changes}), cx)
            && self.scope_environment(cx).as_deref() == Some(environment)
            && self
                .selected_instance_for(environment, cx)
                .is_some_and(|selected| selected.id == instance.id)
        {
            self.models.held_placements.retain(|placement, _| {
                placement.environment != environment || placement.instance != instance.id
            });
        }
    }

    fn move_model_for(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        slug: &str,
        direction: isize,
        cx: &mut Context<Self>,
    ) {
        let (models, _, preferences, favorites) = self.model_data_for(environment, instance);
        let listed = logic::with_unreported_favorites(&models, &favorites);
        let placed_hidden = self.models.placed_hidden(
            environment,
            &instance.id,
            &listed,
            &preferences.hidden_models,
        );
        let display = logic::grouped_models(
            &listed,
            &favorites,
            &placed_hidden,
            &preferences.model_order,
        );
        let favorite_set: HashSet<&str> = favorites.iter().map(String::as_str).collect();
        let hidden_set: HashSet<&str> = placed_hidden.iter().map(String::as_str).collect();
        let group = |model: &ProviderModel| {
            if favorite_set.contains(model.slug.as_str()) {
                0
            } else if !model.is_custom && hidden_set.contains(model.slug.as_str()) {
                2
            } else {
                1
            }
        };
        let Some(index) = display.iter().position(|model| model.slug == slug) else {
            return;
        };
        let next_index = index as isize + direction;
        if next_index < 0 || next_index >= display.len() as isize {
            return;
        }
        let next_index = next_index as usize;
        if group(&display[index]) != group(&display[next_index]) {
            return;
        }
        let mut order: Vec<String> = display.iter().map(|model| model.slug.clone()).collect();
        order.swap(index, next_index);
        self.write_model_patch_for(
            environment,
            logic::set_model_order(&instance.id, &order),
            cx,
        );
    }

    pub(super) fn selected_instance_for(
        &self,
        environment: &str,
        cx: &App,
    ) -> Option<&InstanceRow> {
        let instances = self.environment_instances(environment)?;
        if let Some(target) = self.live_setup_target(cx)
            && target.environment == environment
        {
            return instances.iter().find(|row| row.id == target.instance_id);
        }
        self.selected
            .as_ref()
            .and_then(|id| instances.iter().find(|row| &row.id == id))
            .or_else(|| instances.first())
    }

    pub(super) fn write_model_patch_for(
        &mut self,
        environment: &str,
        patch: Value,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_write_model_preferences_for(environment, cx) {
            return false;
        }
        let Some(scope) = self.current_scope_key(cx) else {
            return false;
        };
        if scope.environment != environment {
            return false;
        }
        let Some(previous) = self.environment_settings(environment).cloned() else {
            return false;
        };
        let Some(sender) = self.sender_for(environment) else {
            return false;
        };
        let token = self.next_token;
        self.next_token += 1;
        let action = Action::Call {
            token,
            call: Call::UpdateSettings,
            payload: json!({"patch": patch}),
        };
        if sender.try_send(action).is_err() {
            return false;
        }
        if environment == "primary" {
            logic::apply_settings_patch(&mut self.settings, &patch);
            self.pending.insert(token, previous);
        } else if let Some(linked) = self.linked.get_mut(environment) {
            logic::apply_settings_patch(&mut linked.config.settings, &patch);
            self.linked_writes.insert(
                token,
                LinkedWrite {
                    environment: environment.to_owned(),
                    previous,
                    scope,
                    failure_title: "Could not save provider model settings",
                },
            );
        } else {
            return false;
        }
        cx.notify();
        true
    }

    pub(super) fn write_custom_models_for(
        &mut self,
        environment: &str,
        instance_id: &str,
        driver: &str,
        models: &[CustomModel],
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if environment != "primary" && !self.can_manage_custom_models_for(environment, cx) {
            return None;
        }
        let base =
            model::base_instance(self.environment_settings(environment)?, instance_id, driver);
        let config = base.get("config").cloned().unwrap_or_else(|| json!({}));
        let mut instance = base.as_object().cloned().unwrap_or_default();
        instance.insert("config".into(), logic::with_custom_models(&config, models));
        let instance = Value::Object(instance);
        if environment == "primary" {
            self.write(instance_id, instance, cx)
        } else {
            self.write_linked_instance(environment, instance_id, instance, Default::default(), cx)
        }
    }

    fn remove_custom_model_for(
        &mut self,
        environment: &str,
        instance_id: &str,
        driver: &str,
        slug: &str,
        cx: &mut Context<Self>,
    ) {
        if self.models.editing.as_ref().is_some_and(|editor| {
            editor.environment == environment
                && editor.instance_id == instance_id
                && editor.slug == slug
        }) {
            self.models.close_editor();
        }
        if !self.can_manage_custom_models_for(environment, cx) {
            return;
        }
        let Some(settings) = self.environment_settings(environment).cloned() else {
            return;
        };
        let models: Vec<CustomModel> = self
            .custom_models_for(environment, instance_id, driver)
            .into_iter()
            .filter(|model| model.slug != slug)
            .collect();
        let base = model::base_instance(&settings, instance_id, driver);
        let config = base.get("config").cloned().unwrap_or_else(|| json!({}));
        let mut instance = base.as_object().cloned().unwrap_or_default();
        instance.insert("config".into(), logic::with_custom_models(&config, &models));
        let mut patch = serde_json::Map::new();
        let preferences = logic::preferences(&settings, instance_id);
        if preferences.model_order.iter().any(|model| model == slug) {
            let order: Vec<String> = preferences
                .model_order
                .into_iter()
                .filter(|model| model != slug)
                .collect();
            patch.insert(
                "setProviderModelOrder".into(),
                json!({"provider": instance_id, "modelOrder": order}),
            );
        }
        if logic::favorites(&settings, instance_id)
            .iter()
            .any(|model| model == slug)
        {
            patch.insert(
                "setModelFavorites".into(),
                json!([{"provider": instance_id, "model": slug, "favorite": false}]),
            );
        }
        let instance = Value::Object(instance);
        if environment == "primary" {
            self.write_with_patch(instance_id, instance, patch, cx);
        } else {
            self.write_linked_instance(environment, instance_id, instance, patch, cx);
        }
        cx.notify();
    }

    pub(super) fn write_linked_instance(
        &mut self,
        environment: &str,
        instance_id: &str,
        instance: Value,
        patch: serde_json::Map<String, Value>,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if !self.can_manage_custom_models_for(environment, cx)
            || (!patch.is_empty() && !self.can_write_model_preferences_for(environment, cx))
        {
            return None;
        }
        let scope = self.current_scope_key(cx)?;
        if scope.environment != environment {
            return None;
        }
        let settings = self.environment_settings(environment)?.clone();
        let row = self
            .environment_instances(environment)?
            .iter()
            .find(|row| row.id == instance_id)?;
        if let Some(locks) = self
            .environment_policy(environment)
            .and_then(|policy| policy.instance_locks(&row.driver))
        {
            let saved = model::base_instance(&settings, instance_id, &row.driver);
            if locks
                .config_keys
                .iter()
                .any(|key| saved["config"].get(key) != instance["config"].get(key))
                || (locks.whole_environment
                    && saved.get("environment") != instance.get("environment"))
                || locks.environment_names.iter().any(|name| {
                    model::environment_entry(&saved, name)
                        != model::environment_entry(&instance, name)
                })
            {
                self.reseed = true;
                cx.notify();
                return None;
            }
        }
        let previous = settings;
        let sender = self.sender_for(environment)?;
        let token = self.next_token;
        self.next_token += 1;
        let mut payload = model::upsert_payload(instance_id, &instance);
        if !patch.is_empty() {
            payload["patch"] = Value::Object(patch.clone());
        }
        let action = Action::Call {
            token,
            call: Call::UpdateSettings,
            payload,
        };
        if sender.try_send(action).is_err() {
            return None;
        }
        let linked = self.linked.get_mut(environment)?;
        model::apply_instance(&mut linked.config.settings, instance_id, &instance);
        if !patch.is_empty() {
            logic::apply_settings_patch(&mut linked.config.settings, &Value::Object(patch));
        }
        self.linked_writes.insert(
            token,
            LinkedWrite {
                environment: environment.to_owned(),
                previous,
                scope,
                failure_title: "Could not save provider model settings",
            },
        );
        cx.notify();
        Some(token)
    }

    fn open_model_editor_for(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        model: &ProviderModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let custom = self
            .custom_models_for(environment, &instance.id, &instance.driver)
            .into_iter()
            .find(|entry| entry.slug == model.slug);
        let Some(entry) = custom else {
            return;
        };
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(entry.slug.clone())
                .default_value(if entry.name == entry.slug {
                    String::new()
                } else {
                    entry.name.clone()
                })
        });
        let subscription = cx.subscribe_in(&name, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_model_editor(cx);
            }
        });
        let drafts = descriptor_drafts(entry.capabilities.as_ref(), &instance.driver);
        let mut descriptors = Vec::new();
        for draft in drafts {
            descriptors.push(self.make_descriptor(draft, window, cx));
        }
        self.models.editing = Some(Editor {
            environment: environment.to_owned(),
            instance_id: instance.id.clone(),
            driver: instance.driver.clone(),
            slug: entry.slug,
            name,
            descriptors,
            error: None,
            copy_open: false,
            _subscription: subscription,
        });
        let focus = self
            .models
            .editing
            .as_ref()
            .map(|editor| editor.name.read(cx).focus_handle(cx));
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn make_descriptor(
        &self,
        draft: DescriptorDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DescriptorEditor {
        let id = cx.new(|cx| InputState::new(window, cx).default_value(draft.id.clone()));
        let label = cx.new(|cx| InputState::new(window, cx).default_value(draft.label.clone()));
        let mut subscriptions = Vec::new();
        for input in [&id, &label] {
            subscriptions.push(cx.subscribe_in(input, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save_model_editor(cx);
                }
            }));
        }
        let choices = draft
            .choices
            .into_iter()
            .map(|choice| self.make_choice(choice, window, cx))
            .collect();
        DescriptorEditor {
            id,
            label,
            kind: draft.kind,
            choices,
            description: draft.description,
            current_boolean: draft.current_boolean,
            _subscriptions: subscriptions,
        }
    }

    fn make_choice(
        &self,
        draft: ChoiceDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ChoiceEditor {
        let id = cx.new(|cx| InputState::new(window, cx).default_value(draft.id.clone()));
        let label = cx.new(|cx| InputState::new(window, cx).default_value(draft.label.clone()));
        let mut subscriptions = Vec::new();
        for input in [&id, &label] {
            subscriptions.push(cx.subscribe_in(input, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save_model_editor(cx);
                }
            }));
        }
        ChoiceEditor {
            id,
            label,
            is_default: draft.is_default,
            description: draft.description,
            _subscriptions: subscriptions,
        }
    }

    fn save_model_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.models.editing.as_ref() else {
            return;
        };
        if self.models.save.is_some() {
            return;
        }
        let environment = editor.environment.clone();
        let instance_id = editor.instance_id.clone();
        let driver = editor.driver.clone();
        let slug = editor.slug.clone();
        let name = editor.name.read(cx).value().trim().to_owned();
        let drafts: Vec<DescriptorDraft> = editor
            .descriptors
            .iter()
            .map(|descriptor| descriptor.draft(cx))
            .collect();
        if let Some(error) = validate_descriptors(&drafts) {
            if let Some(editor) = &mut self.models.editing {
                editor.error = Some(error);
            }
            cx.notify();
            return;
        }
        let capabilities = (!drafts.is_empty()).then(|| {
            json!({
                "optionDescriptors": drafts.iter().map(DescriptorDraft::to_value).collect::<Vec<_>>()
            })
        });
        let mut models = self.custom_models_for(&environment, &instance_id, &driver);
        let Some(entry) = models.iter_mut().find(|entry| entry.slug == slug) else {
            return;
        };
        *entry = CustomModel {
            slug: slug.clone(),
            name: if name.is_empty() { slug.clone() } else { name },
            capabilities,
        };
        let sent = self.write_custom_models_for(&environment, &instance_id, &driver, &models, cx);
        match sent {
            Some(token) => {
                self.models.save = Some(Save {
                    token,
                    kind: SaveKind::Edit(slug),
                });
                if let Some(editor) = &mut self.models.editing {
                    editor.error = None;
                }
            }
            None => {
                if let Some(editor) = &mut self.models.editing {
                    editor.error = Some(tr("Could not reach the server."));
                }
            }
        }
        cx.notify();
    }

    fn cancel_model_editor(&mut self, cx: &mut Context<Self>) {
        self.models.close_editor();
        cx.notify();
    }

    fn toggle_copy_from(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.models.editing {
            editor.copy_open = !editor.copy_open;
        }
        cx.notify();
    }

    fn copy_model_options(
        &mut self,
        instance_id: &str,
        slug: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.models.editing.as_ref() else {
            return;
        };
        let environment = editor.environment.clone();
        let driver = editor.driver.clone();
        let Some(instance) = self
            .environment_instances(&environment)
            .unwrap_or_default()
            .iter()
            .find(|instance| instance.id == instance_id)
            .cloned()
        else {
            return;
        };
        let Some(model) = instance
            .models
            .iter()
            .find(|model| !model.is_custom && model.slug == slug)
        else {
            return;
        };
        let drafts = descriptor_drafts(model.capabilities.as_ref(), &driver);
        let descriptors: Vec<DescriptorEditor> = drafts
            .into_iter()
            .map(|draft| self.make_descriptor(draft, window, cx))
            .collect();
        if let Some(editor) = &mut self.models.editing {
            editor.descriptors = descriptors;
            editor.copy_open = false;
            editor.error = None;
        }
        cx.notify();
    }

    fn add_descriptor(
        &mut self,
        draft: DescriptorDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let descriptor = self.make_descriptor(draft, window, cx);
        if let Some(editor) = &mut self.models.editing {
            editor.descriptors.push(descriptor);
            editor.error = None;
        }
        cx.notify();
    }

    fn remove_descriptor(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.models.editing
            && index < editor.descriptors.len()
        {
            editor.descriptors.remove(index);
            editor.error = None;
        }
        cx.notify();
    }

    fn set_descriptor_kind(&mut self, index: usize, kind: DescriptorKind, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.models.editing
            && let Some(descriptor) = editor.descriptors.get_mut(index)
        {
            descriptor.kind = kind;
            editor.error = None;
        }
        cx.notify();
    }

    fn add_choice(&mut self, descriptor: usize, window: &mut Window, cx: &mut Context<Self>) {
        let choice = self.make_choice(
            ChoiceDraft {
                id: String::new(),
                label: String::new(),
                is_default: false,
                description: None,
            },
            window,
            cx,
        );
        if let Some(editor) = &mut self.models.editing
            && let Some(descriptor) = editor.descriptors.get_mut(descriptor)
        {
            descriptor.choices.push(choice);
            editor.error = None;
        }
        cx.notify();
    }

    fn remove_choice(&mut self, descriptor: usize, choice: usize, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.models.editing
            && let Some(descriptor) = editor.descriptors.get_mut(descriptor)
            && choice < descriptor.choices.len()
        {
            descriptor.choices.remove(choice);
            editor.error = None;
        }
        cx.notify();
    }

    fn set_choice_default(
        &mut self,
        descriptor: usize,
        choice: usize,
        is_default: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.models.editing
            && let Some(descriptor) = editor.descriptors.get_mut(descriptor)
        {
            if is_default {
                for candidate in &mut descriptor.choices {
                    candidate.is_default = false;
                }
            }
            if let Some(choice) = descriptor.choices.get_mut(choice) {
                choice.is_default = is_default;
            }
            editor.error = None;
        }
        cx.notify();
    }

    pub(super) fn models_section(
        &mut self,
        instance: &InstanceRow,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.models_section_for("primary", instance, editable, window, cx)
    }

    pub(super) fn models_section_for(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        crate::ui::settings::sync_placeholder(&self.models.filter, "Filter models", window, cx);
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let can_write_preferences = self.can_write_model_preferences_for(environment, cx);
        if self.models.take_clear_filter() {
            self.models
                .filter
                .update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        let (models, _custom, preferences, favorites) = self.model_data_for(environment, instance);
        let listed = logic::with_unreported_favorites(&models, &favorites);
        let placed_hidden = self.models.placed_hidden(
            environment,
            &instance.id,
            &listed,
            &preferences.hidden_models,
        );
        let display = logic::grouped_models(
            &listed,
            &favorites,
            &placed_hidden,
            &preferences.model_order,
        );
        let favorite_set: HashSet<&str> = favorites.iter().map(String::as_str).collect();
        let hidden_set: HashSet<&str> = preferences
            .hidden_models
            .iter()
            .map(String::as_str)
            .collect();
        let placed_hidden_set: HashSet<&str> = placed_hidden.iter().map(String::as_str).collect();
        let favorite_count = display
            .iter()
            .filter(|model| favorite_set.contains(model.slug.as_str()))
            .count();
        let hidden_count = display
            .iter()
            .filter(|model| !model.is_custom && hidden_set.contains(model.slug.as_str()))
            .count();
        let built_ins: Vec<&ProviderModel> =
            models.iter().filter(|model| !model.is_custom).collect();
        let flag_missing_reasoning = models.iter().any(logic::has_reasoning_control);
        let all_hidden = !built_ins.is_empty()
            && built_ins
                .iter()
                .all(|model| hidden_set.contains(model.slug.as_str()));
        let show_filter = models.len() > logic::FILTER_THRESHOLD;
        let query = if show_filter {
            self.models.filter.read(cx).value().trim().to_lowercase()
        } else {
            String::new()
        };
        let filtering = !query.is_empty();
        let visible: Vec<ProviderModel> = if filtering {
            display
                .iter()
                .filter(|model| {
                    model.name.to_lowercase().contains(&query)
                        || model.slug.to_lowercase().contains(&query)
                })
                .cloned()
                .collect()
        } else {
            display.clone()
        };
        let group_of = |model: &ProviderModel| {
            if favorite_set.contains(model.slug.as_str()) {
                0
            } else if !model.is_custom && placed_hidden_set.contains(model.slug.as_str()) {
                2
            } else {
                1
            }
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if visible.is_empty() {
            rows.push(
                div()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(if filtering {
                        tr("No models match.")
                    } else {
                        tr("No models reported for this provider yet.")
                    })
                    .into_any_element(),
            );
        }
        for (index, model) in visible.iter().enumerate() {
            let group = group_of(model);
            let previous = index.checked_sub(1).and_then(|index| visible.get(index));
            let starts_group = previous.is_none_or(|previous| group_of(previous) != group);
            if starts_group {
                let label = match group {
                    0 if favorite_count > 0 => Some("Favorites"),
                    1 if favorite_count > 0 => Some("All"),
                    2 => Some("Hidden from picker"),
                    _ => None,
                };
                if let Some(label) = label {
                    rows.push(group_label(label, index == 0, cx));
                }
            }
            let display_index = display
                .iter()
                .position(|candidate| candidate.slug == model.slug)
                .unwrap_or(index);
            let next_same_group = display
                .get(display_index + 1)
                .is_some_and(|next| group_of(next) == group);
            let previous_same_group = display_index
                .checked_sub(1)
                .and_then(|index| display.get(index))
                .is_some_and(|previous| group_of(previous) == group);
            let is_hidden = !model.is_custom && hidden_set.contains(model.slug.as_str());
            let is_favorite = favorite_set.contains(model.slug.as_str());
            let capability_labels = logic::capability_labels(model, flag_missing_reasoning);
            rows.push(self.model_row(
                environment,
                instance,
                model,
                capability_labels,
                is_hidden,
                is_favorite,
                !filtering && !is_hidden && previous_same_group,
                !filtering && !is_hidden && next_same_group,
                filtering,
                can_write_preferences,
                editable,
                &view,
                window,
                cx,
            ));
            if self.models.editing.as_ref().is_some_and(|editor| {
                editor.environment == environment
                    && editor.instance_id == instance.id
                    && editor.slug == model.slug
            }) {
                rows.push(self.model_editor(instance, model, editable, window, cx));
            }
        }
        let filter = show_filter.then(|| {
            div()
                .w(px(224.))
                .child(sm_field(
                    &self.models.filter,
                    false,
                    false,
                    false,
                    window,
                    cx,
                ))
                .into_any_element()
        });
        let bulk = (!built_ins.is_empty()).then(|| {
            let hidden = preferences.hidden_models.clone();
            let view = view.clone();
            let environment = environment.to_owned();
            let instance = instance.clone();
            xs(
                "provider-models-bulk",
                Variant::GhostMuted,
                can_write_preferences,
                cx,
            )
            .child(if all_hidden {
                tr("Enable all")
            } else {
                tr("Disable all")
            })
            .on_click(move |_, _, cx| {
                if can_write_preferences {
                    view.update(cx, |this, cx| {
                        this.set_all_models_hidden_for(&environment, &instance, &hidden, cx)
                    });
                }
            })
            .into_any_element()
        });
        let count = model_count_label(models.len(), favorite_count, hidden_count);
        let add = (editable && instance.driver != "antigravity").then(|| {
            let view = view.clone();
            let environment = environment.to_owned();
            let instance = instance.clone();
            xs("provider-models-add", Variant::GhostMuted, true, cx)
                .child(Icon::new(Icons::Plus).size(px(12.)))
                .child(tr("Add custom model"))
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        this.open_model_add_for(&environment, &instance, window, cx)
                    })
                })
                .into_any_element()
        });
        let header = h_flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .children(filter)
            .children(bulk)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(count),
            )
            .child(div().flex_1())
            .children(add);
        let add_form = self.models.add.as_ref().map(|add| {
            let busy = self.models.save.is_some();
            let input = div().flex_1().min_w_0().child(sm_field(
                &add.input,
                false,
                add.error.is_some(),
                busy,
                window,
                cx,
            ));
            let view_add = view.clone();
            let view_cancel = view.clone();
            let error = add.error.clone();
            v_flex()
                .gap_2()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(input)
                        .child(
                            xs("provider-model-add-confirm", Variant::Outline, !busy, cx)
                                .child(if busy {
                                    format!("{}…", tr("Add"))
                                } else {
                                    tr("Add")
                                })
                                .on_click(move |_, _, cx| {
                                    view_add.update(cx, |this, cx| this.submit_model_add(cx))
                                }),
                        )
                        .child(
                            xs("provider-model-add-cancel", Variant::Ghost, !busy, cx)
                                .child(tr("Cancel"))
                                .on_click(move |_, _, cx| {
                                    view_cancel.update(cx, |this, cx| this.cancel_model_add(cx))
                                }),
                        ),
                )
                .children(error.map(|error| problem(error, cx)))
                .into_any_element()
        });
        let list = div()
            .id(SharedString::from(format!(
                "provider-models-{}-list",
                instance.id
            )))
            .max_h(px(256.))
            .overflow_y_scroll()
            .child(v_flex().children(rows));
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(theme.muted_foreground)
                    .child(
                        tr("Model preferences and custom models are saved on the selected environment and shared across connected devices."),
                    ),
            )
            .child(header)
            .child(list)
            .children(add_form)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn model_row(
        &self,
        environment: &str,
        instance: &InstanceRow,
        model: &ProviderModel,
        capability_labels: Vec<&'static str>,
        is_hidden: bool,
        is_favorite: bool,
        can_move_up: bool,
        can_move_down: bool,
        is_filtering: bool,
        can_write_preferences: bool,
        editable: bool,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let environment = environment.to_owned();
        let instance_id = instance.id.clone();
        let slug = model.slug.clone();
        let star_color = if is_favorite {
            warning(&theme)
        } else {
            theme.muted_foreground
        };
        let star = {
            let view = view.clone();
            let environment = environment.clone();
            let instance_id = instance_id.clone();
            let slug = slug.clone();
            icon_button(
                SharedString::from(format!("model-star-{instance_id}-{slug}")),
                Variant::GhostMuted,
                can_write_preferences,
                cx,
            )
            .size(px(20.))
            .tooltip(tooltip(if is_favorite {
                "Remove from favorites"
            } else {
                "Add to favorites"
            }))
            .child(
                Icon::new(if is_favorite {
                    Icons::StarFill
                } else {
                    Icons::Star
                })
                .size(px(12.))
                .text_color(star_color),
            )
            .on_click(move |_, _, cx| {
                if can_write_preferences {
                    view.update(cx, |this, cx| {
                        this.toggle_model_favorite_for(&environment, &instance_id, &slug, cx)
                    });
                }
            })
        };
        let name = h_flex()
            .min_w_0()
            .flex_1()
            .items_baseline()
            .gap_2()
            .child(
                div()
                    .truncate()
                    .text_xs()
                    .text_color(if is_hidden {
                        theme.muted_foreground
                    } else {
                        theme.foreground.opacity(0.9)
                    })
                    .child(model.name.clone()),
            )
            .when(model.name != model.slug, |name| {
                name.child(
                    div()
                        .truncate()
                        .font_family("monospace")
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground.opacity(0.7))
                        .child(model.slug.clone()),
                )
            })
            .when(model.is_custom, |name| {
                name.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground.opacity(0.7))
                        .child(tr("custom")),
                )
            });
        let capabilities = (!capability_labels.is_empty()).then(|| {
            div()
                .flex_shrink_0()
                .text_size(px(10.))
                .text_color(theme.muted_foreground.opacity(0.7))
                .child(capability_labels.join(" \u{b7} "))
        });
        let move_button = |up: bool, enabled: bool| {
            let view = view.clone();
            let environment = environment.clone();
            let instance = instance.clone();
            let slug = slug.clone();
            icon_button(
                SharedString::from(format!(
                    "model-move-{}-{instance_id}-{slug}",
                    if up { "up" } else { "down" }
                )),
                Variant::GhostMuted,
                can_write_preferences && enabled,
                cx,
            )
            .size(px(20.))
            .tooltip(tooltip(if up { "Move up" } else { "Move down" }))
            .child(Icon::new(if up { Icons::ArrowUp } else { Icons::ArrowDown }).size(px(12.)))
            .on_click(move |_, _, cx| {
                if can_write_preferences && enabled {
                    let direction = if up { -1 } else { 1 };
                    view.update(cx, |this, cx| {
                        this.move_model_for(&environment, &instance, &slug, direction, cx)
                    });
                }
            })
        };
        let move_controls = (!is_hidden && !is_filtering).then(|| {
            h_flex()
                .gap_0p5()
                .child(move_button(true, can_move_up))
                .child(move_button(false, can_move_down))
        });
        let custom_actions = model.is_custom.then(|| {
            let edit = {
                let view = view.clone();
                let environment = environment.clone();
                let instance = instance.clone();
                let model = model.clone();
                icon_button(
                    SharedString::from(format!("model-edit-{instance_id}-{slug}")),
                    Variant::GhostMuted,
                    editable,
                    cx,
                )
                .size(px(20.))
                .tooltip(tooltip(tr("Edit name and options")))
                .child(Icon::new(Icons::Pencil).size(px(12.)))
                .on_click(move |_, window, cx| {
                    if editable {
                        view.update(cx, |this, cx| {
                            this.open_model_editor_for(&environment, &instance, &model, window, cx)
                        });
                    }
                })
            };
            let remove = {
                let view = view.clone();
                let environment = environment.clone();
                let instance_id = instance_id.clone();
                let driver = instance.driver.clone();
                let slug = slug.clone();
                icon_button(
                    SharedString::from(format!("model-remove-{instance_id}-{slug}")),
                    Variant::GhostDestructive,
                    editable,
                    cx,
                )
                .size(px(20.))
                .tooltip(tooltip(tr("Remove custom model")))
                .child(Icon::new(Icons::X).size(px(12.)))
                .on_click(move |_, _, cx| {
                    if editable {
                        view.update(cx, |this, cx| {
                            this.remove_custom_model_for(
                                &environment,
                                &instance_id,
                                &driver,
                                &slug,
                                cx,
                            )
                        });
                    }
                })
            };
            h_flex().gap_0p5().child(edit).child(remove)
        });
        let switch_id = SharedString::from(format!("model-visible-{instance_id}-{slug}"));
        let toggle_instance = instance_id.clone();
        let toggle_slug = slug.clone();
        let toggle_view = view.clone();
        let toggle_environment = environment.clone();
        let is_custom = model.is_custom;
        let toggle = switch(
            switch_id,
            !is_hidden,
            Rc::new(move |_, cx| {
                if can_write_preferences && !is_custom {
                    toggle_view.update(cx, |this, cx| {
                        this.set_model_hidden_for(
                            &toggle_environment,
                            &toggle_instance,
                            &toggle_slug,
                            !is_hidden,
                            cx,
                        )
                    });
                }
            }),
            window,
            cx,
        );
        let toggle = div()
            .flex_shrink_0()
            .when(!can_write_preferences || is_custom, |toggle| {
                toggle.opacity(0.5)
            })
            .child(toggle);
        h_flex()
            .id(SharedString::from(format!(
                "provider-model-{instance_id}-{slug}"
            )))
            .h(px(28.))
            .items_center()
            .gap_2()
            .rounded(px(6.))
            .px_2()
            .hover(|row| row.bg(theme.muted.opacity(0.3)))
            .when(is_hidden, |row| row.opacity(0.5))
            .child(star)
            .child(name)
            .children(capabilities)
            .children(move_controls)
            .children(custom_actions)
            .child(toggle)
            .into_any_element()
    }

    fn model_editor(
        &self,
        instance: &InstanceRow,
        _model: &ProviderModel,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(editor) = self.models.editing.as_ref() else {
            return div().into_any_element();
        };
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let busy = self.models.save.is_some();
        let copy_candidates: Vec<ProviderModel> = instance
            .models
            .iter()
            .filter(|model| {
                !model.is_custom
                    && model
                        .capabilities
                        .as_ref()
                        .and_then(|capabilities| capabilities.get("optionDescriptors"))
                        .and_then(Value::as_array)
                        .is_some_and(|descriptors| !descriptors.is_empty())
            })
            .cloned()
            .collect();
        let copy_button = (!copy_candidates.is_empty()).then(|| {
            let view = view.clone();
            xs("model-copy-from", Variant::GhostMuted, editable, cx)
                .child(if editor.copy_open {
                    tr("Close")
                } else {
                    tr("Copy from…")
                })
                .on_click(move |_, _, cx| view.update(cx, |this, cx| this.toggle_copy_from(cx)))
                .into_any_element()
        });
        let copy_list = (editor.copy_open && !copy_candidates.is_empty()).then(|| {
            let rows: Vec<AnyElement> = copy_candidates
                .iter()
                .enumerate()
                .map(|(index, model)| {
                    let view = view.clone();
                    let instance_id = instance.id.clone();
                    let slug = model.slug.clone();
                    xs(
                        SharedString::from(format!("model-copy-candidate-{index}")),
                        Variant::Ghost,
                        editable,
                        cx,
                    )
                    .w_full()
                    .justify_start()
                    .child(model.name.clone())
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.copy_model_options(&instance_id, &slug, window, cx)
                        })
                    })
                    .into_any_element()
                })
                .collect();
            v_flex()
                .id("model-copy-candidates")
                .max_h(px(160.))
                .overflow_y_scroll()
                .gap_1()
                .rounded(px(6.))
                .border_1()
                .border_color(theme.border.opacity(0.6))
                .p_1()
                .children(rows)
                .into_any_element()
        });
        let mut descriptors: Vec<AnyElement> = Vec::new();
        for (index, descriptor) in editor.descriptors.iter().enumerate() {
            descriptors
                .push(self.descriptor_editor(index, descriptor, editable, &view, window, cx));
        }
        let preset_buttons = presets(&instance.driver)
            .iter()
            .filter(|preset| {
                !editor
                    .descriptors
                    .iter()
                    .any(|descriptor| descriptor.id.read(cx).value().trim() == preset.id)
            })
            .map(|preset| {
                let view = view.clone();
                let draft = DescriptorDraft {
                    id: preset.id.to_owned(),
                    label: preset.label.to_owned(),
                    kind: preset.kind,
                    choices: preset
                        .choices
                        .iter()
                        .map(|(id, label, is_default)| ChoiceDraft {
                            id: (*id).to_owned(),
                            label: (*label).to_owned(),
                            is_default: *is_default,
                            description: None,
                        })
                        .collect(),
                    description: None,
                    current_boolean: None,
                };
                xs(
                    SharedString::from(format!("model-preset-{}-{}", instance.id, preset.id)),
                    Variant::GhostMuted,
                    editable,
                    cx,
                )
                .child(Icon::new(Icons::Plus).size(px(12.)))
                .child(preset.label)
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        this.add_descriptor(draft.clone(), window, cx)
                    });
                })
                .into_any_element()
            })
            .collect::<Vec<_>>();
        let add_custom = {
            let view = view.clone();
            xs("model-add-option", Variant::GhostMuted, editable, cx)
                .child(Icon::new(Icons::Plus).size(px(12.)))
                .child(tr("Custom option"))
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        this.add_descriptor(
                            DescriptorDraft {
                                id: String::new(),
                                label: String::new(),
                                kind: DescriptorKind::Select,
                                choices: Vec::new(),
                                description: None,
                                current_boolean: None,
                            },
                            window,
                            cx,
                        )
                    });
                })
        };
        let error = editor.error.clone();
        let name = v_flex()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr("Display name")),
            )
            .child(div().w(px(288.)).child(sm_field(
                &editor.name,
                false,
                false,
                !editable || busy,
                window,
                cx,
            )));
        let save = {
            let view = view.clone();
            xs("model-edit-save", Variant::Outline, editable && !busy, cx)
                .child(if busy {
                    format!("{}…", tr("Save"))
                } else {
                    tr("Save")
                })
                .on_click(move |_, _, cx| view.update(cx, |this, cx| this.save_model_editor(cx)))
        };
        let cancel = {
            let view = view.clone();
            xs("model-edit-cancel", Variant::Ghost, !busy, cx)
                .child(tr("Cancel"))
                .on_click(move |_, _, cx| view.update(cx, |this, cx| this.cancel_model_editor(cx)))
        };
        v_flex()
            .gap_3()
            .mx_2()
            .mt_1()
            .mb_2()
            .p_3()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.2))
            .child(name)
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr("Options shown in the composer")),
                            )
                            .children(copy_button),
                    )
                    .children(copy_list)
                    .children(descriptors)
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_1()
                            .children(preset_buttons)
                            .child(add_custom),
                    ),
            )
            .children(error.map(|error| problem(error, cx)))
            .child(h_flex().gap_2().child(save).child(cancel))
            .into_any_element()
    }

    fn descriptor_editor(
        &self,
        index: usize,
        descriptor: &DescriptorEditor,
        editable: bool,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let id = descriptor.id.clone();
        let label = descriptor.label.clone();
        let kind = descriptor.kind;
        let remove = {
            let view = view.clone();
            icon_button(
                SharedString::from(format!("model-descriptor-remove-{index}")),
                Variant::GhostMuted,
                editable,
                cx,
            )
            .size(px(20.))
            .tooltip(tooltip(format!("Remove option {}", index + 1)))
            .child(Icon::new(Icons::X).size(px(12.)))
            .on_click(move |_, _, cx| view.update(cx, |this, cx| this.remove_descriptor(index, cx)))
        };
        let kind_button = |choice: DescriptorKind, text: &'static str| {
            let view = view.clone();
            xs(
                SharedString::from(format!(
                    "model-descriptor-kind-{index}-{}",
                    if choice == DescriptorKind::Select {
                        "select"
                    } else {
                        "boolean"
                    }
                )),
                if kind == choice {
                    Variant::Primary
                } else {
                    Variant::Outline
                },
                editable,
                cx,
            )
            .child(text)
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.set_descriptor_kind(index, choice, cx))
            })
        };
        let kinds = h_flex()
            .gap_2()
            .child(kind_button(DescriptorKind::Select, "Choices"))
            .child(kind_button(DescriptorKind::Boolean, "Toggle"));
        let mut choices: Vec<AnyElement> = Vec::new();
        for (choice_index, choice) in descriptor.choices.iter().enumerate() {
            choices.push(self.choice_editor(
                index,
                choice_index,
                choice,
                editable,
                view,
                window,
                cx,
            ));
        }
        let add_choice = {
            let view = view.clone();
            xs(
                SharedString::from(format!("model-choice-add-{index}")),
                Variant::GhostMuted,
                editable,
                cx,
            )
            .child(Icon::new(Icons::Plus).size(px(12.)))
            .child(tr("Add choice"))
            .on_click(move |_, window, cx| {
                view.update(cx, |this, cx| this.add_choice(index, window, cx))
            })
        };
        v_flex()
            .gap_2()
            .p_2()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.border.opacity(0.6))
            .bg(theme.background.opacity(0.4))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(56.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("Option {}", index + 1)),
                    )
                    .child(
                        div()
                            .w(px(144.))
                            .child(sm_field(&id, false, false, !editable, window, cx)),
                    )
                    .child(
                        div()
                            .w(px(160.))
                            .child(sm_field(&label, false, false, !editable, window, cx)),
                    )
                    .child(kinds)
                    .child(remove),
            )
            .when(kind == DescriptorKind::Select, |descriptor| {
                descriptor.child(
                    v_flex()
                        .gap_1()
                        .pl(px(64.))
                        .children(choices)
                        .child(add_choice),
                )
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn choice_editor(
        &self,
        descriptor: usize,
        index: usize,
        choice: &ChoiceEditor,
        editable: bool,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let remove = {
            let view = view.clone();
            icon_button(
                SharedString::from(format!("model-choice-remove-{descriptor}-{index}")),
                Variant::GhostMuted,
                editable,
                cx,
            )
            .size(px(18.))
            .tooltip(tooltip(tr("Remove choice")))
            .child(Icon::new(Icons::X).size(px(10.)))
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.remove_choice(descriptor, index, cx))
            })
        };
        let is_default = choice.is_default;
        let toggle_view = view.clone();
        h_flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(112.))
                    .child(sm_field(&choice.id, true, false, !editable, window, cx)),
            )
            .child(div().flex_1().min_w_0().child(sm_field(
                &choice.label,
                false,
                false,
                !editable,
                window,
                cx,
            )))
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(switch(
                        SharedString::from(format!("model-choice-default-{descriptor}-{index}")),
                        is_default,
                        Rc::new(move |_, cx| {
                            toggle_view.update(cx, |this, cx| {
                                this.set_choice_default(descriptor, index, !is_default, cx)
                            })
                        }),
                        window,
                        cx,
                    ))
                    .child(tr("Default")),
            )
            .child(remove)
            .into_any_element()
    }
}

impl DescriptorEditor {
    fn draft(&self, cx: &App) -> DescriptorDraft {
        DescriptorDraft {
            id: self.id.read(cx).value().trim().to_owned(),
            label: self.label.read(cx).value().trim().to_owned(),
            kind: self.kind,
            choices: self
                .choices
                .iter()
                .map(|choice| ChoiceDraft {
                    id: choice.id.read(cx).value().trim().to_owned(),
                    label: choice.label.read(cx).value().trim().to_owned(),
                    is_default: choice.is_default,
                    description: choice.description.clone(),
                })
                .collect(),
            description: self.description.clone(),
            current_boolean: self.current_boolean,
        }
    }
}

impl DescriptorDraft {
    fn to_value(&self) -> Value {
        let id = self.id.trim();
        let label = self.label.trim();
        let mut descriptor = serde_json::Map::new();
        descriptor.insert("id".into(), json!(id));
        descriptor.insert("label".into(), json!(label));
        descriptor.insert(
            "type".into(),
            json!(match self.kind {
                DescriptorKind::Select => "select",
                DescriptorKind::Boolean => "boolean",
            }),
        );
        if let Some(description) = &self.description {
            descriptor.insert("description".into(), json!(description));
        }
        match self.kind {
            DescriptorKind::Boolean => {
                if let Some(current) = self.current_boolean {
                    descriptor.insert("currentValue".into(), json!(current));
                }
            }
            DescriptorKind::Select => {
                let options: Vec<Value> = self
                    .choices
                    .iter()
                    .map(|choice| {
                        let id = choice.id.trim();
                        let label = choice.label.trim();
                        let mut option = serde_json::Map::new();
                        option.insert("id".into(), json!(id));
                        option.insert(
                            "label".into(),
                            json!(if label.is_empty() { id } else { label }),
                        );
                        if let Some(description) = &choice.description {
                            option.insert("description".into(), json!(description));
                        }
                        if choice.is_default {
                            option.insert("isDefault".into(), json!(true));
                        }
                        Value::Object(option)
                    })
                    .collect();
                let current = self
                    .choices
                    .iter()
                    .find(|choice| choice.is_default)
                    .map(|choice| choice.id.trim().to_owned());
                descriptor.insert("options".into(), Value::Array(options));
                if let Some(current) = current {
                    descriptor.insert("currentValue".into(), json!(current));
                }
            }
        }
        Value::Object(descriptor)
    }
}

fn descriptor_drafts(capabilities: Option<&Value>, driver: &str) -> Vec<DescriptorDraft> {
    let Some(descriptors) = capabilities
        .and_then(|capabilities| capabilities.get("optionDescriptors"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    descriptors
        .iter()
        .filter_map(|descriptor| {
            let object = descriptor.as_object()?;
            let id = object.get("id")?.as_str()?.to_owned();
            let label = object.get("label")?.as_str()?.to_owned();
            let description = object
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let kind = match object.get("type").and_then(Value::as_str)? {
                "select" => DescriptorKind::Select,
                "boolean" => DescriptorKind::Boolean,
                _ => return None,
            };
            if driver == "claudeAgent" && id == "contextWindow" {
                return None;
            }
            let prompt_injected: HashSet<&str> = object
                .get("promptInjectedValues")
                .and_then(Value::as_array)
                .map(|values| values.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let current = object
                .get("currentValue")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let choices: Vec<ChoiceDraft> = object
                .get("options")
                .and_then(Value::as_array)
                .map(|options| {
                    options
                        .iter()
                        .filter_map(|option| {
                            let id = option.get("id")?.as_str()?;
                            if prompt_injected.contains(id) {
                                return None;
                            }
                            Some(ChoiceDraft {
                                id: id.to_owned(),
                                label: option
                                    .get("label")
                                    .and_then(Value::as_str)
                                    .unwrap_or(id)
                                    .to_owned(),
                                is_default: option.get("isDefault").and_then(Value::as_bool)
                                    == Some(true),
                                description: option
                                    .get("description")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let default_index = current
                .as_deref()
                .and_then(|current| choices.iter().position(|choice| choice.id == current))
                .or_else(|| choices.iter().position(|choice| choice.is_default));
            let choices = choices
                .into_iter()
                .enumerate()
                .map(|(index, mut choice)| {
                    choice.is_default = Some(index) == default_index;
                    choice
                })
                .collect();
            Some(DescriptorDraft {
                id,
                label,
                kind,
                choices,
                description,
                current_boolean: object.get("currentValue").and_then(Value::as_bool),
            })
        })
        .collect()
}

fn validate_descriptors(descriptors: &[DescriptorDraft]) -> Option<String> {
    let mut seen_ids = HashSet::new();
    for (index, descriptor) in descriptors.iter().enumerate() {
        let position = index + 1;
        let id = descriptor.id.trim();
        if id.is_empty() {
            return Some(format!("Option {position} needs an id."));
        }
        if !seen_ids.insert(id.to_owned()) {
            return Some(format!("Option {position}: id \"{id}\" is used twice."));
        }
        if descriptor.label.trim().is_empty() {
            return Some(format!("Option {position} needs a label."));
        }
        if descriptor.kind != DescriptorKind::Select {
            continue;
        }
        if descriptor.choices.is_empty() {
            return Some(format!("Option {position} needs at least one choice."));
        }
        let mut seen_choices = HashSet::new();
        for choice in &descriptor.choices {
            let choice_id = choice.id.trim();
            if choice_id.is_empty() {
                return Some(format!("Option {position} has a choice without a value."));
            }
            if !seen_choices.insert(choice_id.to_owned()) {
                return Some(format!(
                    "Option {position}: choice \"{choice_id}\" is used twice."
                ));
            }
        }
    }
    None
}

fn group_label(label: &'static str, first: bool, cx: &App) -> AnyElement {
    let theme = Tokens::of(cx);
    div()
        .px_2()
        .pb(px(6.))
        .when(first, |label| label.pt_1())
        .when(!first, |label| label.pt_5())
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(label)
        .into_any_element()
}

fn model_count_label(models: usize, favorites: usize, hidden: usize) -> String {
    let mut label = match models {
        1 => "1 model".to_owned(),
        count => format!("{count} models"),
    };
    if favorites > 0 {
        label.push_str(&format!(
            " \u{b7} {favorites} {}",
            if favorites == 1 {
                "favorite"
            } else {
                "favorites"
            }
        ));
    }
    if hidden > 0 {
        label.push_str(&format!(" \u{b7} {hidden} hidden"));
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capability_descriptors(value: Value) -> Vec<DescriptorDraft> {
        descriptor_drafts(Some(&value), "codex")
    }

    #[test]
    fn custom_descriptor_drafts_keep_defaults_and_validate_like_the_web() {
        let drafts = capability_descriptors(json!({"optionDescriptors": [
            {"id": "reasoningEffort", "label": "Reasoning", "type": "select",
             "currentValue": "high", "options": [
                {"id": "low", "label": "Low"},
                {"id": "high", "label": "High", "isDefault": true}
            ]},
            {"id": "fastMode", "label": "Fast Mode", "type": "boolean", "currentValue": true}
        ]}));
        assert_eq!(drafts.len(), 2);
        assert_eq!(
            drafts[0]
                .choices
                .iter()
                .find(|choice| choice.is_default)
                .map(|choice| choice.id.as_str()),
            Some("high")
        );
        assert_eq!(validate_descriptors(&drafts), None);
        let value = drafts[0].to_value();
        assert_eq!(value["currentValue"], json!("high"));
        assert_eq!(value["options"][1]["isDefault"], json!(true));

        let mut invalid = drafts;
        invalid[0].id = String::new();
        assert_eq!(
            validate_descriptors(&invalid).as_deref(),
            Some("Option 1 needs an id.")
        );
        invalid[0].id = "reasoningEffort".into();
        invalid[0].choices[0].id = String::new();
        assert_eq!(
            validate_descriptors(&invalid).as_deref(),
            Some("Option 1 has a choice without a value.")
        );
    }

    #[test]
    fn descriptor_drafts_drop_prompt_injected_and_claude_context_options() {
        let drafts = descriptor_drafts(
            Some(&json!({"optionDescriptors": [
                {"id": "contextWindow", "label": "Context", "type": "select", "options": [
                    {"id": "200k", "label": "200k"}
                ]},
                {"id": "effort", "label": "Effort", "type": "select",
                 "promptInjectedValues": ["ultrathink"], "options": [
                    {"id": "high", "label": "High"},
                    {"id": "ultrathink", "label": "Ultrathink"}
                ]}
            ]})),
            "claudeAgent",
        );
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].choices.len(), 1);
        assert_eq!(drafts[0].choices[0].id, "high");
    }

    #[test]
    fn model_count_labels_match_the_sections_pluralization() {
        assert_eq!(model_count_label(1, 0, 0), "1 model");
        assert_eq!(model_count_label(2, 1, 0), "2 models \u{b7} 1 favorite");
        assert_eq!(
            model_count_label(3, 2, 1),
            "3 models \u{b7} 2 favorites \u{b7} 1 hidden"
        );
    }

    fn model_catalog(settings: &Value) -> crate::providers::Catalog {
        crate::providers::Catalog::decode(json!({
            "providers": [{
                "instanceId": "codex", "driver": "codex", "status": "ready",
                "enabled": true, "installed": true, "models": [
                    {"slug": "a", "name": "A", "isCustom": false},
                    {"slug": "b", "name": "B", "isCustom": false},
                    {"slug": "c", "name": "C", "isCustom": false}
                ]
            }],
            "settings": settings
        }))
        .expect("provider model catalog")
    }

    fn open_panel(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<ProvidersPanel>,
        async_channel::Receiver<crate::connection::Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut scope = ScopeBar::new(window, cx);
                scope.set_data(
                    crate::settings_labs::ScopeData {
                        ready: true,
                        environments: vec![crate::settings_labs::Environment {
                            id: "primary".to_owned(),
                            label: "Primary".to_owned(),
                            address: String::new(),
                            display_url: String::new(),
                            machine: crate::projects::MachineKind::Desktop,
                            connected: true,
                            writable: true,
                            permission: crate::permissions::PermissionState::granted(
                                crate::permissions::ScopeRequirement::SettingsWrite,
                            ),
                        }],
                        projects: Vec::new(),
                    },
                    cx,
                );
                scope
            });
            let mut panel = ProvidersPanel::new(actions.clone(), scope, window, cx);
            panel.settings = json!({
                "providerModelPreferences": {
                    "codex": {"hiddenModels": ["c"], "modelOrder": []}
                }
            });
            panel.instances = model_catalog(&panel.settings).instance_rows();
            panel
        });
        (panel, calls, cx)
    }

    fn hidden_slugs(
        panel: &Entity<ProvidersPanel>,
        cx: &mut gpui::VisualTestContext,
    ) -> Vec<String> {
        cx.update(|_, cx| logic::preferences(&panel.read(cx).settings, "codex").hidden_models)
    }

    fn placed_hidden_slugs(
        panel: &Entity<ProvidersPanel>,
        cx: &mut gpui::VisualTestContext,
    ) -> Vec<String> {
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            let instance = &panel.instances[0];
            let preferences = logic::preferences(&panel.settings, &instance.id);
            let favorites = logic::favorites(&panel.settings, &instance.id);
            let listed = logic::with_unreported_favorites(&instance.models, &favorites);
            panel
                .models
                .placed_hidden("primary", &instance.id, &listed, &preferences.hidden_models)
        })
    }

    fn displayed_slugs(
        panel: &Entity<ProvidersPanel>,
        cx: &mut gpui::VisualTestContext,
    ) -> Vec<String> {
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            let instance = &panel.instances[0];
            let preferences = logic::preferences(&panel.settings, &instance.id);
            let favorites = logic::favorites(&panel.settings, &instance.id);
            let listed = logic::with_unreported_favorites(&instance.models, &favorites);
            let placed_hidden = panel.models.placed_hidden(
                "primary",
                &instance.id,
                &listed,
                &preferences.hidden_models,
            );
            logic::grouped_models(
                &listed,
                &favorites,
                &placed_hidden,
                &preferences.model_order,
            )
            .into_iter()
            .map(|model| model.slug)
            .collect()
        })
    }

    #[gpui::test]
    fn hidden_toggles_keep_their_group_until_a_bulk_toggle(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open_panel(cx);
        assert_eq!(displayed_slugs(&panel, cx), ["a", "b", "c"]);
        assert_eq!(placed_hidden_slugs(&panel, cx), ["c"]);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_model_hidden("codex", "b", true, cx)
            })
        });
        assert_eq!(hidden_slugs(&panel, cx), ["c", "b"]);
        assert_eq!(placed_hidden_slugs(&panel, cx), ["c"]);
        assert_eq!(displayed_slugs(&panel, cx), ["a", "b", "c"]);
        let Ok(crate::connection::Action::Call { call, payload, .. }) = calls.try_recv() else {
            panic!("expected model preference write");
        };
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload["patch"],
            logic::set_models_hidden("codex", &[("b", true)])
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let catalog = model_catalog(&panel.settings);
                let picker = catalog.picker(None);
                assert_eq!(
                    picker[0]
                        .models
                        .iter()
                        .map(|model| model.slug.as_str())
                        .collect::<Vec<_>>(),
                    ["a"]
                );
                panel.select("codex".to_owned(), cx);
            })
        });
        assert_eq!(placed_hidden_slugs(&panel, cx), ["c"]);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_model_hidden("codex", "c", false, cx)
            })
        });
        assert_eq!(hidden_slugs(&panel, cx), ["b"]);
        assert_eq!(placed_hidden_slugs(&panel, cx), ["c"]);
        assert_eq!(displayed_slugs(&panel, cx), ["a", "b", "c"]);

        let instance = cx.update(|_, cx| panel.read(cx).instances[0].clone());
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_all_models_hidden(&instance, &["b".to_owned()], cx)
            })
        });
        assert_eq!(hidden_slugs(&panel, cx), ["a", "b", "c"]);
        assert_eq!(placed_hidden_slugs(&panel, cx), ["a", "b", "c"]);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_all_models_hidden(&instance, &["a".into(), "b".into(), "c".into()], cx)
            })
        });
        assert!(hidden_slugs(&panel, cx).is_empty());
        assert!(placed_hidden_slugs(&panel, cx).is_empty());
        assert_eq!(displayed_slugs(&panel, cx), ["a", "b", "c"]);
    }

    #[gpui::test]
    fn favorites_lead_and_return_to_their_hidden_group(cx: &mut gpui::TestAppContext) {
        let (panel, _calls, ref mut cx) = open_panel(cx);
        assert_eq!(displayed_slugs(&panel, cx), ["a", "b", "c"]);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.toggle_model_favorite("codex", "c", cx)
            })
        });
        assert_eq!(displayed_slugs(&panel, cx), ["c", "a", "b"]);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.toggle_model_favorite("codex", "c", cx)
            })
        });
        assert_eq!(displayed_slugs(&panel, cx), ["a", "b", "c"]);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_model_hidden("codex", "b", true, cx)
            })
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.toggle_model_favorite("codex", "b", cx)
            })
        });
        assert_eq!(displayed_slugs(&panel, cx), ["b", "a", "c"]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.toggle_model_favorite("codex", "b", cx)
            })
        });
        assert_eq!(displayed_slugs(&panel, cx), ["a", "b", "c"]);
        assert_eq!(placed_hidden_slugs(&panel, cx), ["c"]);
    }

    #[gpui::test]
    fn linked_model_writes_stay_on_the_linked_settings_and_sender(cx: &mut gpui::TestAppContext) {
        let linked = "linked-model-writes";
        let full = crate::permissions::SessionGrants::from_permissions(vec![
            crate::permissions::ScopeRequirement::OrchestrationRead
                .as_str()
                .to_owned(),
            crate::permissions::ScopeRequirement::SettingsWrite
                .as_str()
                .to_owned(),
            crate::permissions::ScopeRequirement::ProvidersManage
                .as_str()
                .to_owned(),
        ]);
        let data = crate::settings_labs::ScopeData {
            ready: true,
            environments: vec![
                crate::settings_labs::Environment {
                    id: "primary".to_owned(),
                    label: "Primary".to_owned(),
                    address: String::new(),
                    display_url: String::new(),
                    machine: crate::projects::MachineKind::Desktop,
                    connected: true,
                    writable: true,
                    permission: crate::permissions::PermissionState::granted(
                        crate::permissions::ScopeRequirement::SettingsWrite,
                    ),
                },
                crate::settings_labs::Environment {
                    id: linked.to_owned(),
                    label: "Linked".to_owned(),
                    address: String::new(),
                    display_url: String::new(),
                    machine: crate::projects::MachineKind::Desktop,
                    connected: true,
                    writable: false,
                    permission: crate::permissions::PermissionState::Known(full),
                },
            ],
            projects: Vec::new(),
        };
        cx.update(gpui_component::init);
        let (actions, primary_calls) = async_channel::unbounded();
        let (panel, ref mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut scope = ScopeBar::new(window, cx);
                scope.set_data(data, cx);
                scope
            });
            let mut panel = ProvidersPanel::new(actions, scope, window, cx);
            panel.settings = json!({
                "providerModelPreferences": {
                    "codex": {"hiddenModels": ["primary-hidden"], "modelOrder": []}
                }
            });
            panel
        });
        let primary_settings = cx.update(|_, cx| panel.read(cx).settings.clone());
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let linked_settings = json!({
            "providerModelPreferences": {
                "codex": {"hiddenModels": [], "modelOrder": []}
            }
        });
        let catalog = model_catalog(&linked_settings);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_catalog(linked.to_owned(), catalog, cx);
                panel.scope.update(cx, |scope, cx| {
                    scope.set_scope(
                        crate::settings_labs::ScopeSearch {
                            project: None,
                            machine: Some(linked.to_owned()),
                        },
                        cx,
                    );
                });
                panel.scope_changed(cx);
            });
        });
        let instance =
            cx.update(|_, cx| panel.read(cx).environment_instances(linked).unwrap()[0].clone());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_model_hidden_for(linked, "codex", "b", true, cx);
            });
        });
        let Ok(Action::Call { call, payload, .. }) = linked_calls.try_recv() else {
            panic!("visibility write should use the linked sender");
        };
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(payload["patch"]["setModelsHidden"][0]["model"], "b");
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert_eq!(
                logic::preferences(panel.environment_settings(linked).unwrap(), "codex")
                    .hidden_models,
                ["b"]
            );
            assert_eq!(panel.settings, primary_settings);
        });

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.move_model_for(linked, &instance, "c", -1, cx);
            });
        });
        let Ok(Action::Call { call, payload, .. }) = linked_calls.try_recv() else {
            panic!("order write should use the linked sender");
        };
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload["patch"]["setProviderModelOrder"]["provider"],
            "codex"
        );
        assert!(primary_calls.try_recv().is_err());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(
                    panel
                        .write_custom_models_for(
                            linked,
                            "codex",
                            "codex",
                            &[CustomModel {
                                slug: "linked-custom".to_owned(),
                                name: "Linked Custom".to_owned(),
                                capabilities: None,
                            }],
                            cx,
                        )
                        .is_some()
                );
            });
        });
        let Ok(Action::Call { call, payload, .. }) = linked_calls.try_recv() else {
            panic!("custom model write should use the linked sender");
        };
        assert_eq!(call, Call::UpdateSettings);
        assert_eq!(
            payload["providerInstanceMutation"]["instance"]["config"]["customModels"][0]["slug"],
            "linked-custom"
        );
        assert!(primary_calls.try_recv().is_err());
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn held_placements_are_local_to_an_environment_and_instance(cx: &mut gpui::TestAppContext) {
        let (panel, _, ref mut cx) = open_panel(cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.models.hold_placement("env-a", "codex", "a", true);
                panel.models.hold_placement("env-b", "codex", "a", false);
                panel.models.hold_placement("env-a", "other", "a", false);
                let listed = [ProviderModel {
                    slug: "a".to_owned(),
                    name: "A".to_owned(),
                    is_custom: false,
                    capabilities: None,
                    short_name: None,
                    sub_provider: None,
                    legacy: false,
                    new: false,
                }];
                assert_eq!(
                    panel.models.placed_hidden("env-a", "codex", &listed, &[]),
                    ["a"]
                );
                assert!(
                    panel
                        .models
                        .placed_hidden("env-b", "codex", &listed, &[])
                        .is_empty()
                );
                assert!(
                    panel
                        .models
                        .placed_hidden("env-a", "other", &listed, &[])
                        .is_empty()
                );
            });
        });
    }
}
