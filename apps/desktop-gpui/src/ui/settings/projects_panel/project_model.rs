use super::super::model_chips::{ChipCtx, ChipHost, Slot};
use super::*;
use crate::providers::{Catalog, Pick, PickerInstance, Trigger};
use crate::settings_devices::State;
use crate::settings_source_control as sc;
use crate::ui::settings::scope_inheritance::{Marker, marker_row_with_status};
use std::collections::HashSet;

const FIELD: Field = Field::DefaultModel;

struct ScopedModels {
    label: String,
    instances: HashMap<String, (String, HashSet<String>)>,
}

impl ScopedModels {
    fn disabled_reason(&self, instance: &str, driver: &str, slug: &str) -> Option<String> {
        let available = self
            .instances
            .get(instance)
            .is_some_and(|(candidate_driver, models)| {
                candidate_driver == driver && models.contains(slug)
            });
        (!available).then(|| format!(
            "This model is unavailable on {}. Select that environment to choose its model separately.",
            self.label
        ))
    }
}

impl ProjectsPanel {
    pub(in crate::ui::settings) fn set_linked_catalog(
        &mut self,
        environment: &str,
        catalog: Option<&Catalog>,
        cx: &mut Context<Self>,
    ) {
        if self.linked_catalogs.get(environment) == catalog {
            return;
        }
        if let Some(catalog) = catalog {
            self.chips
                .reconcile_favorites(Some(environment.to_owned()), catalog);
            self.linked_catalogs
                .insert(environment.to_owned(), catalog.clone());
        } else {
            self.linked_catalogs.remove(environment);
        }
        cx.notify();
    }

    fn model_catalog(&self, environment: &str) -> Option<&Catalog> {
        if environment == "primary" {
            self.chips.catalog()
        } else {
            self.linked_catalogs.get(environment)
        }
    }

    fn model_policy_note(&self, cx: &App) -> Option<String> {
        self.configured_targets(cx).into_iter().find_map(|target| {
            let policy = self
                .model_catalog(&target.environment_id)?
                .managed_policy
                .as_ref()?;
            policy.locks(FIELD.wire()).then(|| policy.managed_message())
        })
    }

    fn reset_project_model(&mut self, cx: &mut Context<Self>) {
        if self.chip_editable(Slot::Default, cx) {
            self.edit_scoped_settings("Failed to reset default model", cx, |config, members| {
                config.clear_project_override(FIELD, members)
            });
        }
    }

    fn scoped_models(&self, cx: &App) -> Vec<ScopedModels> {
        self.checkouts(cx)
            .iter()
            .filter_map(|checkout| {
                let environment = self.environment(&checkout.environment, cx)?;
                (environment.connected && self.config_for(&checkout.environment).is_some()).then(
                    || ScopedModels {
                        label: checkout.label.clone(),
                        instances: self
                            .model_catalog(&checkout.environment)
                            .into_iter()
                            .flat_map(|catalog| catalog.project_model_picker(&checkout.member.id))
                            .filter(|instance| instance.unavailable.is_none())
                            .map(|instance| {
                                let models = instance
                                    .models
                                    .into_iter()
                                    .filter(|model| model.disabled_reason.is_none())
                                    .map(|model| model.slug)
                                    .collect();
                                (instance.instance_id, (instance.driver, models))
                            })
                            .collect(),
                    },
                )
            })
            .collect()
    }

    fn model_selection_status(
        &self,
        ctx: &ChipCtx,
        selection: &Trigger,
        cx: &App,
    ) -> Option<String> {
        let catalog = self.chip_catalog(ctx)?;
        let project = ctx.members.first()?;
        catalog
            .project_model_provider_note(project, &selection.instance_id)
            .or_else(|| {
                self.scoped_models(cx).iter().find_map(|target| {
                    target.disabled_reason(
                        &selection.instance_id,
                        &selection.mark.driver,
                        &selection.slug,
                    )
                })
            })
    }

    fn model_scope_state(&self, cx: &App) -> (bool, bool) {
        let mut values = self.checkouts(cx).into_iter().filter_map(|checkout| {
            let environment = self.environment(&checkout.environment, cx)?;
            let config = self.config_for(&checkout.environment)?;
            if !environment.connected {
                return None;
            }
            let member = checkout.member.id;
            let stored = config.effective(FIELD, std::slice::from_ref(&member), true);
            let pick = Pick::from_setting(&stored);
            let effective = self
                .model_catalog(&checkout.environment)
                .and_then(|catalog| catalog.project_model(&member, pick.as_ref()))
                .map(|trigger| Pick {
                    instance_id: trigger.instance_id,
                    model: trigger.slug,
                    options: trigger.options,
                });
            Some((stored, effective))
        });
        let Some(first) = values.next() else {
            return (false, true);
        };
        let mut mixed = false;
        let mut automatic = first.0.is_null();
        for candidate in values {
            automatic &= candidate.0.is_null();
            mixed |= candidate != first;
        }
        (mixed, automatic)
    }

    fn model_marker(&self, ctx: &ChipCtx, mixed: bool, cx: &App) -> Option<Marker> {
        let environment = self.environment(ctx.environment.as_deref()?, cx)?;
        let config = self.config_for(&environment.id)?;
        let label = crate::settings_labs::environment_labels(
            &environment,
            &self.scope.read(cx).data().environments,
        )
        .primary;
        let project = config.project_override(FIELD, &ctx.members);
        let (state, summary) = if mixed {
            (
                State::Mixed,
                "Different defaults across checkouts".to_owned(),
            )
        } else {
            sc::inheritance(
                FIELD,
                true,
                project.is_some(),
                config.environment_set(FIELD),
                &label,
            )
        };
        Some(Marker {
            id: "settings-project-default-model-marker",
            state,
            summary,
            layers: sc::layers(FIELD, &label, true, project.as_ref(), config),
            machine: environment.machine,
            environment: label,
            groups: Vec::new(),
        })
    }

    pub(super) fn project_model_row(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ctx = self.chip_ctx(cx);
        let (mixed, automatic) = self.model_scope_state(cx);
        let model_status = if mixed {
            Some(if automatic {
                "Automatic defaults differ. Select one environment or choose a shared model to edit effort."
            } else {
                "Defaults differ. Select one environment or choose a shared model to edit effort."
            }.to_owned())
        } else {
            self.chip_trigger(&ctx, self.chip_selection(Slot::Default, &ctx).as_ref())
                .and_then(|selection| self.model_selection_status(&ctx, &selection, cx))
        };
        let targets = self.configured_targets(cx);
        let overridden = targets.iter().any(|target| {
            self.config_for(&target.environment_id)
                .and_then(|config| config.project_override(FIELD, &Self::member_ids(&target.entry)))
                .is_some()
        });
        let reset = (overridden && self.chip_editable(Slot::Default, cx)).then(|| {
            reset_button_labeled(
                "project-default-model-reset",
                "Reset to inherited value",
                cx.listener(|this, _, _, cx| this.reset_project_model(cx)),
                window,
                cx,
            )
        });
        let read_only = targets
            .iter()
            .any(|target| !self.can_write_settings(&target.environment_id, cx));
        let note = self.model_policy_note(cx).or(model_status).or_else(|| {
            read_only.then(|| crate::localization::settings_text("This connection lacks permission to change settings on the selected environment."))
        });
        let marker = self.model_marker(&ctx, mixed, cx);
        let controls = self.model_chips(Slot::Default, cx);
        marker_row_with_status(
            "project-default-model",
            "Model",
            "Model for new threads in this project.",
            marker,
            reset,
            controls,
            None,
            note.map(Into::into),
            self.wide,
            window,
            cx,
        )
        .into_any_element()
    }
}

impl ChipHost for ProjectsPanel {
    fn chips(&self) -> &Chips {
        &self.chips
    }

    fn chips_mut(&mut self) -> &mut Chips {
        &mut self.chips
    }

    fn chip_ctx(&self, cx: &App) -> ChipCtx {
        let target = self.representative_target(cx);
        ChipCtx {
            in_project: true,
            members: target
                .as_ref()
                .and_then(|target| target.entry.members.first().map(|member| member.id.clone()))
                .into_iter()
                .collect(),
            connected: target.is_some(),
            environment: target.map(|target| target.environment_id),
        }
    }

    fn chip_config(&self) -> &SourceControlConfig {
        &self.config
    }

    fn chip_value(&self, field: Field, ctx: &ChipCtx) -> Value {
        ctx.environment
            .as_deref()
            .and_then(|environment| self.config_for(environment))
            .map_or(Value::Null, |config| {
                config.effective(field, &ctx.members, true)
            })
    }

    fn chip_catalog(&self, ctx: &ChipCtx) -> Option<&Catalog> {
        self.model_catalog(ctx.environment.as_deref()?)
    }

    fn chip_trigger(&self, ctx: &ChipCtx, pick: Option<&Pick>) -> Option<Trigger> {
        self.chip_catalog(ctx)?
            .project_model(ctx.members.first()?, pick)
    }

    fn chip_choice(&self, _slot: Slot, ctx: &ChipCtx) -> Option<Pick> {
        let pick = Pick::from_setting(&self.chip_value(FIELD, ctx))?;
        let trigger = self.chip_trigger(ctx, Some(&pick))?;
        Some(Pick {
            instance_id: trigger.instance_id,
            model: trigger.slug,
            options: trigger.options,
        })
    }

    fn chip_model_instances(&self, ctx: &ChipCtx, catalog: &Catalog) -> Vec<PickerInstance> {
        ctx.members
            .first()
            .map_or_else(Vec::new, |project| catalog.project_model_picker(project))
    }

    fn filter_chip_instances(&self, _slot: Slot, instances: &mut Vec<PickerInstance>, cx: &App) {
        let targets = self.scoped_models(cx);
        for instance in instances.iter_mut() {
            for model in &mut instance.models {
                if model.disabled_reason.is_none() {
                    model.disabled_reason = targets.iter().find_map(|target| {
                        target.disabled_reason(&instance.instance_id, &instance.driver, &model.slug)
                    });
                }
            }
        }
    }

    fn chip_label(&self, _slot: Slot, _ctx: &ChipCtx, cx: &App) -> Option<SharedString> {
        let (mixed, automatic) = self.model_scope_state(cx);
        mixed.then(|| {
            if automatic {
                "Automatic (mixed)"
            } else {
                "Mixed"
            }
            .into()
        })
    }

    fn chip_shows_traits(&self, slot: Slot, ctx: &ChipCtx, cx: &App) -> bool {
        !self.model_scope_state(cx).0
            && self
                .chip_trigger(ctx, self.chip_selection(slot, ctx).as_ref())
                .is_some_and(|active| self.model_selection_status(ctx, &active, cx).is_none())
    }

    fn chip_pick_value(
        &self,
        slot: Slot,
        ctx: &ChipCtx,
        instance: &str,
        slug: &str,
        cx: &App,
    ) -> Option<Value> {
        let mut value = json!({"instanceId": instance, "model": slug});
        if !self.model_scope_state(cx).0
            && let Some(current) = self.chip_selection(slot, ctx)
            && current.instance_id == instance
            && current.model == slug
        {
            let explicitly_set = self.configured_targets(cx).iter().all(|target| {
                let Some(config) = self.config_for(&target.environment_id) else {
                    return false;
                };
                target.entry.members.iter().all(|member| {
                    config
                        .project_override(FIELD, std::slice::from_ref(&member.id))
                        .and_then(|value| Pick::from_setting(&value))
                        .as_ref()
                        == Some(&current)
                })
            });
            if explicitly_set {
                return None;
            }
            if !current.options.is_empty() {
                value["options"] = Value::Array(current.options);
            }
        }
        Some(value)
    }

    fn chip_editable(&self, _slot: Slot, cx: &App) -> bool {
        self.scoped_settings_writable(cx) && self.model_policy_note(cx).is_none()
    }

    fn chip_write(&mut self, changes: Vec<(Field, Option<Value>)>, cx: &mut Context<Self>) {
        let ctx = self.chip_ctx(cx);
        let Some(pick) = changes
            .first()
            .and_then(|(_, value)| Pick::from_setting(value.as_ref()?))
        else {
            return;
        };
        let Some(catalog) = self.chip_catalog(&ctx) else {
            return;
        };
        let Some(project) = ctx.members.first() else {
            return;
        };
        let chosen = catalog
            .project_model_picker(project)
            .into_iter()
            .find(|instance| instance.instance_id == pick.instance_id);
        let driver = chosen
            .as_ref()
            .map_or("", |instance| instance.driver.as_str());
        let reason = self
            .scoped_models(cx)
            .iter()
            .find_map(|target| target.disabled_reason(&pick.instance_id, driver, &pick.model));
        if let Some(reason) = reason {
            self.error = Some(format!("Default model not saved: {reason}"));
            cx.notify();
            return;
        }
        self.write_scoped_settings(&changes, "Failed to save default model", cx);
    }

    fn chip_call(&mut self, payload: Value, cx: &App) -> Option<u64> {
        let environment = self.representative_target(cx)?.environment_id;
        if !self.can_write_settings(&environment, cx) {
            return None;
        }
        let token = model::next_token();
        let action = Action::Call {
            token,
            call: Call::UpdateSettings,
            payload,
        };
        self.sender_for(&environment)?
            .try_send(action)
            .ok()
            .map(|()| token)
    }

    fn chip_opened(&mut self) {
        self.menu = None;
    }
}
