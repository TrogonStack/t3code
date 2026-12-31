//! The model rows of the Threads and Projects tabs: `ProviderModelPicker` and `TraitsPicker` behind
//! the compact `SETTINGS_PICKER_TRIGGER_CLASSNAME` pills (ProjectDefaultsSettings.tsx,
//! ProjectSettingsPanel.tsx, SettingsPanels.tsx "Text generation model"). The model pill opens the
//! composer's model popover; the effort pill lists each option of the model as radio rows. A panel
//! hosts them by implementing `ChipHost`.

use super::components::popup_shell;
use super::tokens::Tokens;
use super::*;
use crate::localization::settings_text as tr;
use crate::model_picker::{self, Focus, Origin, State, Tab};
use crate::providers::{
    Catalog, Control, Controls, Mark, Pick as Choice, PickerInstance, Traits, Trigger, with_option,
};
use crate::settings_source_control::{Field, SourceControlConfig};
use crate::ui::model_popover::{Act, Host, Panel};
use gpui::{Anchor, Keystroke, Subscription};
use gpui_component::input::InputState;
use gpui_component::popover::Popover;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;

/// The rows that pick a model.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    Default,
    Fallback,
    Text,
    ReviewGuide,
    Writer,
    Cleanup,
}

impl Slot {
    fn field(self) -> Field {
        match self {
            Self::Default => Field::DefaultModel,
            Self::Fallback => Field::FallbackModel,
            Self::Text => Field::TextModel,
            Self::ReviewGuide => Field::ReviewModel,
            Self::Writer => Field::WriterModel,
            Self::Cleanup => Field::SpeechCleanupModel,
        }
    }

    fn id(self) -> usize {
        match self {
            Self::Default => 0,
            Self::Fallback => 1,
            Self::Text => 2,
            Self::ReviewGuide => 3,
            Self::Writer => 4,
            Self::Cleanup => 5,
        }
    }
}

/// The pickers' data and open state.
pub(super) struct Chips {
    catalog: Option<Catalog>,
    text: Vec<PickerInstance>,
    open: Option<Slot>,
    traits_open: Option<Slot>,
    pick: State,
    search: Entity<InputState>,
    keys: Option<Subscription>,
    /// The stars as the user left them, until the catalog says the same.
    favorites: HashMap<Option<String>, Vec<(String, String)>>,
    stars: HashMap<u64, (Option<String>, Vec<(String, String)>)>,
}

impl Chips {
    pub(super) fn new<T: 'static>(
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> (Self, Entity<InputState>) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search models...")));
        (
            Self {
                catalog: None,
                text: Vec::new(),
                open: None,
                traits_open: None,
                pick: State::default(),
                search: search.clone(),
                keys: None,
                favorites: HashMap::new(),
                stars: HashMap::new(),
            },
            search,
        )
    }

    /// Takes the catalog; returns whether it changed.
    pub(super) fn set_catalog(&mut self, catalog: Option<Catalog>) -> bool {
        if self.catalog == catalog {
            return false;
        }
        if let Some(catalog) = &catalog {
            self.reconcile_favorites(Some("primary".to_owned()), catalog);
            self.reconcile_favorites(None, catalog);
        }
        self.catalog = catalog;
        true
    }

    /// The attached environment's catalog, when the connection has one.
    pub(super) fn catalog(&self) -> Option<&Catalog> {
        self.catalog.as_ref()
    }

    pub(super) fn reconcile_favorites(&mut self, environment: Option<String>, catalog: &Catalog) {
        if !self
            .stars
            .values()
            .any(|(pending, _)| *pending == environment)
            && self
                .favorites
                .get(&environment)
                .is_some_and(|local| *local == catalog.favorites())
        {
            self.favorites.remove(&environment);
        }
    }

    pub(super) fn set_text_targets(&mut self, targets: Vec<PickerInstance>) -> bool {
        let changed = self.text != targets;
        if changed {
            self.text = targets;
        }
        changed
    }

    /// Closes the pickers; returns whether one was open.
    pub(super) fn close(&mut self) -> bool {
        let was = self.open.is_some() || self.traits_open.is_some();
        self.open = None;
        self.traits_open = None;
        self.keys = None;
        was
    }

    /// Whether `token` was a star; a failed star puts the previous list back.
    pub(super) fn settled(&mut self, token: u64, failed: bool) -> bool {
        let Some((environment, before)) = self.stars.remove(&token) else {
            return false;
        };
        if failed {
            self.favorites.insert(environment, before);
        }
        true
    }
}

/// What a pill shows for the chosen model.
pub(super) struct Active {
    mark: Mark,
    label: SharedString,
    instance: String,
    slug: String,
    traits: Traits,
    options: Vec<serde_json::Value>,
    /// No selection is saved: the row shows what a new thread resolves to.
    unset: bool,
}

/// What the chips need of the scope they sit in.
pub(super) struct ChipCtx {
    pub in_project: bool,
    pub members: Vec<String>,
    pub connected: bool,
    /// The environment the representative value and picker come from.
    pub environment: Option<String>,
}

impl ChipCtx {
    fn project(&self) -> Option<String> {
        self.in_project
            .then(|| self.members.first().cloned())
            .flatten()
    }
}

/// A panel that shows the model chips: it owns their state and the settings they write.
pub(super) trait ChipHost: Render + Sized + 'static {
    fn chips(&self) -> &Chips;
    fn chips_mut(&mut self) -> &mut Chips;
    fn chip_ctx(&self, cx: &App) -> ChipCtx;
    fn chip_config(&self) -> &SourceControlConfig;
    /// Saves `changes` in the current scope (optimistic, put back when the call fails).
    fn chip_write(&mut self, changes: Vec<(Field, Option<Value>)>, cx: &mut Context<Self>);
    /// Sends a settings patch that is not a field write; returns its token.
    fn chip_call(&mut self, payload: Value, cx: &App) -> Option<u64>;
    /// A chip popover opened: the panel closes its own menus.
    fn chip_opened(&mut self) {}
    /// The catalog and text targets of the environment the picker belongs to.
    fn chip_catalog(&self, _ctx: &ChipCtx) -> Option<&Catalog> {
        self.chips().catalog()
    }
    fn chip_text_targets(&self, _ctx: &ChipCtx) -> Vec<PickerInstance> {
        self.chips().text.clone()
    }
    /// Gives a panel a chance to load the environment's picker data before it opens.
    fn chip_prepare(&mut self, _slot: Slot, _ctx: &ChipCtx, _cx: &mut Context<Self>) {}
    /// A selection resolved the way the row's web helper resolves it, when a panel needs that.
    fn chip_choice(&self, _slot: Slot, _ctx: &ChipCtx) -> Option<Choice> {
        None
    }
    fn chip_trigger(&self, ctx: &ChipCtx, pick: Option<&Choice>) -> Option<Trigger> {
        self.chip_catalog(ctx)?
            .trigger_for(ctx.project().as_deref(), pick)
    }
    /// `triggerLabel`, which scoped rows use for their Mixed value.
    fn chip_label(&self, _slot: Slot, _ctx: &ChipCtx, _cx: &App) -> Option<SharedString> {
        None
    }
    fn chip_shows_traits(&self, _slot: Slot, _ctx: &ChipCtx, _cx: &App) -> bool {
        true
    }
    fn chip_preserves_current(&self, _slot: Slot, _ctx: &ChipCtx) -> bool {
        true
    }
    fn chip_pick_value(
        &self,
        slot: Slot,
        ctx: &ChipCtx,
        instance: &str,
        slug: &str,
        _cx: &App,
    ) -> Option<Value> {
        let same = self.chip_preserves_current(slot, ctx)
            && self
                .chip_selection(slot, ctx)
                .is_some_and(|current| current.instance_id == instance && current.model == slug);
        (!same).then(|| json!({"instanceId": instance, "model": slug}))
    }
    fn chip_editable(&self, _slot: Slot, _cx: &App) -> bool {
        true
    }

    fn chip_value(&self, field: Field, ctx: &ChipCtx) -> Value {
        self.chip_config()
            .effective(field, &ctx.members, ctx.in_project)
    }

    fn favorites(&self, ctx: &ChipCtx) -> Vec<(String, String)> {
        self.chips()
            .favorites
            .get(&ctx.environment)
            .cloned()
            .unwrap_or_else(|| {
                self.chip_catalog(ctx)
                    .map(Catalog::favorites)
                    .unwrap_or_default()
            })
    }

    fn filter_chip_instances(&self, _slot: Slot, _instances: &mut Vec<PickerInstance>, _cx: &App) {}

    fn chip_model_instances(&self, ctx: &ChipCtx, catalog: &Catalog) -> Vec<PickerInstance> {
        catalog.picker(ctx.project().as_deref())
    }

    fn chip_instances(&self, slot: Slot, ctx: &ChipCtx, cx: &App) -> Vec<PickerInstance> {
        let mut instances = match (slot, self.chip_catalog(ctx)) {
            (Slot::Text | Slot::Writer | Slot::Cleanup, _) => self.chip_text_targets(ctx),
            (Slot::ReviewGuide, Some(catalog)) => catalog.agent_picker(ctx.project().as_deref()),
            (_, Some(catalog)) => self.chip_model_instances(ctx, catalog),
            (_, None) => Vec::new(),
        };
        self.filter_chip_instances(slot, &mut instances, cx);
        let favorites = self.favorites(ctx);
        for instance in &mut instances {
            for model in &mut instance.models {
                model.favorite = favorites
                    .iter()
                    .any(|(i, m)| *i == instance.instance_id && *m == model.slug);
            }
        }
        instances
    }

    fn chip_selection(&self, slot: Slot, ctx: &ChipCtx) -> Option<Choice> {
        if let Some(choice) = self.chip_choice(slot, ctx) {
            return Some(choice);
        }
        Choice::from_setting(&self.chip_value(slot.field(), ctx))
    }

    fn chip_active(
        &self,
        slot: Slot,
        ctx: &ChipCtx,
        instances: &[PickerInstance],
    ) -> Option<Active> {
        let picked = self.chip_selection(slot, ctx);
        let catalog = self.chip_catalog(ctx);
        let writer_generator = slot == Slot::Writer
            && picked.as_ref().is_some_and(|picked| {
                instances
                    .iter()
                    .find(|instance| instance.instance_id == picked.instance_id)
                    .is_some_and(|instance| instance.text_only)
                    || !catalog.is_some_and(|catalog| catalog.has_provider(&picked.instance_id))
            });
        if matches!(slot, Slot::Text | Slot::Cleanup) || writer_generator {
            let picked = picked?;
            let found = instances
                .iter()
                .find(|instance| instance.instance_id == picked.instance_id);
            let (traits, options) = if slot == Slot::Writer {
                (Default::default(), Vec::new())
            } else {
                catalog
                    .and_then(|catalog| catalog.trigger_for(None, Some(&picked)))
                    .filter(|trigger| trigger.instance_id == picked.instance_id)
                    .map(|trigger| (trigger.controls.traits, trigger.options))
                    .unwrap_or_default()
            };
            return Some(Active {
                mark: found.map_or_else(
                    || Mark {
                        driver: String::new(),
                        display_name: picked.instance_id.clone(),
                        badge: None,
                    },
                    |instance| instance.mark.clone(),
                ),
                label: found
                    .and_then(|instance| {
                        instance
                            .models
                            .iter()
                            .find(|model| model.slug == picked.model)
                    })
                    .map_or(picked.model.as_str(), |model| model.label.as_str())
                    .to_owned()
                    .into(),
                instance: picked.instance_id,
                slug: picked.model,
                traits,
                options,
                unset: false,
            });
        }
        let trigger = self.chip_trigger(ctx, picked.as_ref())?;
        let unset = picked.is_none();
        Some(Active {
            label: if unset && slot == Slot::Fallback {
                "None".into()
            } else {
                trigger.model.into()
            },
            mark: trigger.mark,
            instance: trigger.instance_id,
            slug: trigger.slug,
            traits: trigger.controls.traits,
            options: trigger.options,
            unset,
        })
    }

    fn chip_tab(&self, slot: Slot, ctx: &ChipCtx, instances: &[PickerInstance]) -> Tab {
        self.chips().pick.tab.clone().unwrap_or_else(|| {
            Tab::Instance(
                self.chip_active(slot, ctx, instances)
                    .map(|active| active.instance)
                    .unwrap_or_default(),
            )
        })
    }

    fn set_chips(&mut self, open: Option<Slot>, traits: Option<Slot>, cx: &mut Context<Self>) {
        if open.is_some() || traits.is_some() {
            self.chip_opened();
        }
        if open.is_none() {
            self.chips_mut().keys = None;
        }
        self.chips_mut().open = open;
        self.chips_mut().traits_open = traits;
        cx.notify();
    }

    /// Opens on the active model's rail entry, or on Favorites (`initialModelPickerProvider`).
    fn open_chip(&mut self, slot: Slot, window: &mut Window, cx: &mut Context<Self>) {
        if !self.chip_editable(slot, cx) {
            return;
        }
        let ctx = self.chip_ctx(cx);
        self.chip_prepare(slot, &ctx, cx);
        let instances = self.chip_instances(slot, &ctx, cx);
        let (instance, model) = self
            .chip_active(slot, &ctx, &instances)
            .map(|active| (active.instance, active.slug))
            .unwrap_or_default();
        let visible = instances
            .iter()
            .any(|i| i.instance_id == instance && i.unavailable.is_none());
        let origin = self.chips_mut().pick.origin;
        let has_favorites = !self.favorites(&ctx).is_empty();
        let tab = model_picker::initial_tab(&instance, visible, has_favorites, origin);
        let expanded = model_picker::starts_expanded(&instances, &instance, &model);
        let highlight = model_picker::listing(&instances, &tab, "", expanded)
            .rows
            .iter()
            .position(|row| row.instance.instance_id == instance && row.model.slug == model)
            .unwrap_or(0);
        self.chips_mut().pick = State {
            tab: Some(tab),
            expanded,
            highlight,
            origin,
            ..State::default()
        };
        self.set_chips(Some(slot), None, cx);
        let view = cx.weak_entity();
        self.chips_mut().keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
            let handled = view
                .update(cx, |this, cx| this.chip_key(&event.keystroke, window, cx))
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        }));
        crate::ui::settings::sync_placeholder(&self.chips().search, "Search models...", window, cx);
        let search = self.chips_mut().search.clone();
        search.update(cx, |state, cx| state.set_value("", window, cx));
        window.focus(&search.focus_handle(cx), cx);
    }

    fn chip_switch_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.chips()
            .search
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.chips_mut().pick.tab = Some(tab);
        self.chips_mut().pick.expanded = false;
        self.chips_mut().pick.highlight = 0;
        self.chips_mut().pick.focus = Focus::List;
        cx.notify();
    }

    fn chip_older(&mut self, slot: Slot, cx: &mut Context<Self>) {
        self.chips_mut().pick.expanded = !self.chips_mut().pick.expanded;
        let ctx = self.chip_ctx(cx);
        let instances = self.chip_instances(slot, &ctx, cx);
        let tab = self.chip_tab(slot, &ctx, &instances);
        let query = self.chips_mut().search.read(cx).value();
        self.chips_mut().pick.highlight =
            model_picker::listing(&instances, &tab, &query, self.chips_mut().pick.expanded)
                .rows
                .len();
        cx.notify();
    }

    /// Stars or unstars a model: the local list now, the server's `setModelFavorites` behind it.
    fn chip_favorite(&mut self, instance: &str, slug: &str, cx: &mut Context<Self>) {
        let ctx = self.chip_ctx(cx);
        let key = (instance.to_owned(), slug.to_owned());
        let before = self.favorites(&ctx);
        let favorite = !before.contains(&key);
        let mut next = before.clone();
        if favorite {
            next.push(key);
        } else {
            next.retain(|k| *k != key);
        }
        let sent = self.chip_call(crate::send::favorite_payload(instance, slug, favorite), cx);
        if let Some(token) = sent {
            self.chips_mut()
                .stars
                .insert(token, (ctx.environment.clone(), before));
            self.chips_mut().favorites.insert(ctx.environment, next);
        }
        cx.notify();
    }

    fn chip_pick(&mut self, slot: Slot, instance: &str, slug: &str, cx: &mut Context<Self>) {
        if !self.chip_editable(slot, cx) {
            return;
        }
        let ctx = self.chip_ctx(cx);
        self.chips_mut().pick.origin = Some(if self.chips_mut().pick.tab == Some(Tab::Favorites) {
            Origin::Favorites
        } else {
            Origin::Instance
        });
        if let Some(value) = self.chip_pick_value(slot, &ctx, instance, slug, cx) {
            self.chip_write(vec![(slot.field(), Some(value))], cx);
        }
        self.set_chips(None, None, cx);
    }

    /// An effort pill row: the model's options with `id` set to `value`.
    fn chip_option(
        &mut self,
        slot: Slot,
        id: &str,
        value: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.chip_ctx(cx);
        if !self.chip_editable(slot, cx) || !self.chip_shows_traits(slot, &ctx, cx) {
            return;
        }
        let instances = self.chip_instances(slot, &ctx, cx);
        if let Some(active) = self.chip_active(slot, &ctx, &instances)
            && active.traits.groups.iter().any(|group| {
                group.id == id && group.levels.iter().any(|level| level.value == value)
            })
        {
            let options = with_option(&active.options, id, value);
            let selection = json!({
                "instanceId": active.instance,
                "model": active.slug,
                "options": options,
            });
            self.chip_write(vec![(slot.field(), Some(selection))], cx);
        }
        self.set_chips(None, None, cx);
    }

    /// Cmd+1..9 jump, arrows move within the focused column, Left and Right cross columns at the
    /// search's edges. Returns whether the key was taken.
    fn chip_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(slot) = self.chips_mut().open else {
            return false;
        };
        let ctx = self.chip_ctx(cx);
        let instances = self.chip_instances(slot, &ctx, cx);
        let tab = self.chip_tab(slot, &ctx, &instances);
        let search = self.chips_mut().search.read(cx);
        let (query, cursor) = (search.value(), search.cursor());
        let listing =
            model_picker::listing(&instances, &tab, &query, self.chips_mut().pick.expanded);
        let key = keystroke.key.as_str();
        let modifiers = keystroke.modifiers;
        if modifiers.platform && !modifiers.alt && !modifiers.control {
            let Some(number) = key.parse::<usize>().ok().filter(|n| (1..=9).contains(n)) else {
                return false;
            };
            if let Some(&at) = listing.jump_rows().get(number - 1) {
                let row = listing.rows[at];
                let (instance, model) = (row.instance.instance_id.clone(), row.model.slug.clone());
                self.chip_pick(slot, &instance, &model, cx);
            }
            return true;
        }
        if modifiers.platform || modifiers.control || modifiers.alt || modifiers.shift {
            return false;
        }
        let delta = match key {
            "down" => 1,
            "up" => -1,
            _ => 0,
        };
        match (self.chips_mut().pick.focus, key) {
            (Focus::List, "down" | "up") => {
                self.chips_mut().pick.highlight =
                    model_picker::step(self.chips_mut().pick.highlight, listing.items(), delta);
            }
            (Focus::List, "enter") => {
                let at = self.chips_mut().pick.highlight;
                if let Some(row) = listing.rows.get(at) {
                    if row.usable() {
                        let (instance, model) =
                            (row.instance.instance_id.clone(), row.model.slug.clone());
                        self.chip_pick(slot, &instance, &model, cx);
                    }
                } else if listing.older.is_some() {
                    self.chip_older(slot, cx);
                }
            }
            (Focus::List, "left") if cursor == 0 => self.chips_mut().pick.focus = Focus::Sidebar,
            (Focus::Sidebar, "down" | "up") => {
                let next = model_picker::adjacent_tab(&instances, &tab, delta);
                self.chip_switch_tab(next, window, cx);
                self.chips_mut().pick.focus = Focus::Sidebar;
            }
            (Focus::Sidebar, "right" | "enter") => self.chips_mut().pick.focus = Focus::List,
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The model pill and, when the model has options, the effort pill beside it.
    fn model_chips(&mut self, slot: Slot, cx: &mut Context<Self>) -> AnyElement {
        let ctx = &self.chip_ctx(cx);
        let editable = self.chip_editable(slot, cx);
        if !editable {
            self.chips_mut().close();
        }
        let open = self.chips().open == Some(slot);
        let instances = if open || matches!(slot, Slot::Text | Slot::Writer | Slot::Cleanup) {
            self.chip_instances(slot, ctx, cx)
        } else {
            Vec::new()
        };
        let theme = Tokens::of(cx);
        let muted = |text: SharedString| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        };
        if matches!(slot, Slot::Text | Slot::Cleanup) {
            if !ctx.connected {
                return muted(
                    tr("Connect an environment to choose its text generation model.").into(),
                );
            }
            if instances.is_empty() {
                return muted(tr("No text generation providers available.").into());
            }
        }
        let Some(active) = self.chip_active(slot, ctx, &instances) else {
            return muted(
                self.chip_label(slot, ctx, cx)
                    .unwrap_or_else(|| tr("No providers available").into()),
            );
        };
        let view = cx.entity();
        let search = self.chips_mut().search.clone();
        let label = self
            .chip_label(slot, ctx, cx)
            .unwrap_or_else(|| active.label.clone());
        let trigger = Pill {
            id: ("settings-model-pill", slot.id()),
            mark: Some(active.mark.clone()),
            label,
            chevron: true,
            open,
            editable,
        };
        let shows_traits = !active.traits.groups.is_empty()
            && !(slot == Slot::Fallback && active.unset)
            && self.chip_shows_traits(slot, ctx, cx);
        if !trigger.editable {
            return h_flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .child(trigger)
                .children(shows_traits.then(|| Pill {
                    id: ("settings-traits-pill", slot.id()),
                    mark: None,
                    label: active.traits.label.into(),
                    chevron: false,
                    open: false,
                    editable: false,
                }))
                .into_any_element();
        }
        let panel = open.then(|| {
            let host: Host = {
                let view = view.clone();
                Rc::new(move |act, window, cx| {
                    view.update(cx, |this, cx| match act {
                        Act::Tab(tab) => this.chip_switch_tab(tab, window, cx),
                        Act::Older => this.chip_older(slot, cx),
                        Act::Favorite(id, model) => this.chip_favorite(&id, &model, cx),
                        Act::Pick(id, model) => this.chip_pick(slot, &id, &model, cx),
                        Act::Option(..) => {}
                    });
                })
            };
            Panel {
                host,
                search: search.clone(),
                tab: self.chip_tab(slot, ctx, &instances),
                expanded: self.chips_mut().pick.expanded,
                highlight: self.chips_mut().pick.highlight,
                focus: self.chips_mut().pick.focus,
                effort: 0,
                footer: None,
                trigger: Trigger {
                    instance_id: active.instance.clone(),
                    slug: active.slug.clone(),
                    mark: active.mark.clone(),
                    model: active.label.to_string(),
                    effort: None,
                    fast: false,
                    controls: Controls::default(),
                    options: Vec::new(),
                    title: active.label.to_string(),
                },
                instances: instances.clone(),
            }
        });
        let popup = theme.popover;
        let picker = Popover::new(("settings-model-picker", slot.id()))
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .track_focus(&search.focus_handle(cx))
            .p_0()
            .bg(popup)
            .border_1()
            .border_color(crate::ui::dropdown_glass_edge(cx))
            .on_open_change({
                let view = view.clone();
                move |next, window, cx| {
                    view.update(cx, |this, cx| {
                        if *next {
                            this.open_chip(slot, window, cx);
                        } else if this.chips().open == Some(slot) {
                            this.set_chips(None, None, cx);
                        }
                    })
                }
            })
            .trigger(trigger)
            .content(move |_, window, cx| match &panel {
                Some(panel) => panel.render(window, cx),
                None => div().into_any_element(),
            });
        let traits = shows_traits.then(|| {
            let open = self.chips_mut().traits_open == Some(slot);
            let groups = active.traits.groups.clone();
            let menu_view = view.clone();
            Popover::new(("settings-traits-picker", slot.id()))
                .anchor(Anchor::TopLeft)
                .offset(px(4.))
                .open(open)
                .p_0()
                .bg(popup)
                .border_0()
                .on_open_change({
                    let view = view.clone();
                    move |next, _, cx| {
                        view.update(cx, |this, cx| {
                            let next = next.then_some(slot);
                            if next.is_some() || this.chips().traits_open == Some(slot) {
                                this.set_chips(None, next, cx);
                            }
                        })
                    }
                })
                .trigger(Pill {
                    id: ("settings-traits-pill", slot.id()),
                    mark: None,
                    label: active.traits.label.clone().into(),
                    chevron: false,
                    open,
                    editable: true,
                })
                .content(move |_, _, cx| traits_menu(&menu_view, slot, &groups, cx))
        });
        h_flex()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .child(picker)
            .children(traits)
            .into_any_element()
    }
}

/// `TraitsMenuContent`: a header per option, then its choices (a flag as On and Off).
fn traits_menu<T: ChipHost>(
    view: &Entity<T>,
    slot: Slot,
    groups: &[Control],
    cx: &App,
) -> AnyElement {
    let theme = Tokens::of(cx);
    let muted = theme.muted_foreground;
    let mut shell = popup_shell(160., cx);
    for (group_at, group) in groups.iter().enumerate() {
        if group_at > 0 {
            shell = shell.child(
                div()
                    .h(px(1.))
                    .mx(px(-4.))
                    .my(px(4.))
                    .bg(theme.foreground.opacity(0.1)),
            );
        }
        shell = shell.child(
            div()
                .px_2()
                .pt(px(6.))
                .pb_1()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .child(group.label.clone()),
        );
        for (at, level) in group.levels.iter().enumerate() {
            let (view, id, value) = (view.clone(), group.id.clone(), level.value.clone());
            let accent = theme.accent;
            shell = shell.child(
                v_flex()
                    .id(("settings-traits-item", group_at * 64 + at))
                    .debug_selector(|| format!("settings-traits-item-{group_at}-{at}"))
                    .min_h(px(28.))
                    .justify_center()
                    .px_2()
                    .py_1()
                    .rounded(px(4.))
                    .text_sm()
                    .cursor_pointer()
                    .when(level.selected, |item| {
                        item.bg(theme.foreground.opacity(0.08))
                    })
                    .hover(move |item| item.bg(accent))
                    .on_click(move |_, _, cx| {
                        let (id, value) = (id.clone(), value.clone());
                        view.update(cx, |this, cx| this.chip_option(slot, &id, value, cx))
                    })
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(div().min_w_0().truncate().child(level.label.clone()))
                            .when(level.is_default, |row| {
                                row.child(
                                    div()
                                        .px_1()
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(theme.input)
                                        .text_xs()
                                        .text_color(theme.foreground)
                                        .child(tr("Default")),
                                )
                            }),
                    )
                    .children(level.description.clone().map(|text| {
                        div()
                            .max_w(px(224.))
                            .text_xs()
                            .text_color(muted.opacity(0.8))
                            .child(text)
                    })),
            );
        }
    }
    shell.into_any_element()
}

/// `SETTINGS_PICKER_TRIGGER_CLASSNAME`: an outlined pill, with the provider mark and a chevron on
/// the model's, or the gauge on the effort's.
#[derive(IntoElement)]
struct Pill {
    id: (&'static str, usize),
    mark: Option<Mark>,
    label: SharedString,
    chevron: bool,
    open: bool,
    editable: bool,
}

impl Selectable for Pill {
    fn selected(self, _: bool) -> Self {
        self
    }

    fn is_selected(&self) -> bool {
        false
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl RenderOnce for Pill {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Tokens::of(cx);
        let background = if theme.dark {
            theme.input.opacity(0.32)
        } else {
            theme.background
        };
        let hover = theme.accent.opacity(0.5);
        h_flex()
            .id(self.id)
            .debug_selector(|| format!("{}-{}", self.id.0, self.id.1))
            .h(px(28.))
            .px_2()
            .gap(px(6.))
            .flex_shrink_0()
            .items_center()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.input)
            .bg(background)
            .text_sm()
            .text_color(theme.foreground)
            .when(self.editable, |chip| {
                chip.cursor_pointer().hover(move |style| style.bg(hover))
            })
            .when(!self.editable, |chip| chip.opacity(0.55))
            .when(self.open, move |chip| chip.bg(hover))
            .child(match &self.mark {
                Some(mark) => crate::ui::provider_mark(mark, 1., cx).into_any_element(),
                None => Icon::new(Icons::Gauge)
                    .size(px(14.))
                    .text_color(theme.muted_foreground)
                    .into_any_element(),
            })
            .child(
                div()
                    .max_w(px(224.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(self.label),
            )
            .when(self.chevron, |chip| {
                chip.child(
                    Icon::new(IconName::ChevronDown)
                        .size(px(14.))
                        .opacity(0.7)
                        .text_color(theme.muted_foreground),
                )
            })
    }
}
