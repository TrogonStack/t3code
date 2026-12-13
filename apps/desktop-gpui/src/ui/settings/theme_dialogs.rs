//! The custom theme editor and import dialog of Appearance > Themes. Both are native overlays:
//! the editor writes the same `ThemeDefinition` the web editor writes, and the import dialog
//! accepts a versioned `ThemeFile` (or a pasted stored theme) through the shared validation in
//! `settings_themes`.

use super::appearance_themes::orb_palette;
use super::devices_panel::widgets::{Variant, button, dialog_of, field, labeled, note, problem};
use super::tokens::Tokens;
use super::*;
use crate::settings_themes::{
    self, MAX_THEME_FILE_BYTES, THEME_COLOR_ROLES, ThemeAppearance, ThemeDefinition,
    derive_palette, is_reserved_theme_id, is_theme_color_role, is_theme_label, is_valid_theme_id,
    parse_css_color, parse_environment_theme_file, parse_theme_file, serialize_theme_file,
    theme_id_from_name,
};
use gpui::{ClipboardItem, Entity, Subscription};
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

const EDITOR_WIDTH: f32 = 640.;
const IMPORT_WIDTH: f32 = 640.;

pub(crate) struct ThemeEditorSeed {
    pub editing: Option<ThemeDefinition>,
    pub seed: Option<ThemeDefinition>,
    pub seed_name: Option<String>,
    pub initial_appearance: ThemeAppearance,
}

type SaveTheme =
    Rc<dyn Fn(ThemeDefinition, Option<String>, &mut Window, &mut App) -> Result<(), String>>;
type Cancel = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct ThemeEditor {
    editing: Option<ThemeDefinition>,
    editing_id: Option<String>,
    pub(crate) name: Entity<InputState>,
    pub(crate) filter: Entity<InputState>,
    pub(crate) appearance: ThemeAppearance,
    pub(crate) advanced: bool,
    pub(crate) colors: BTreeMap<ThemeAppearance, BTreeMap<String, String>>,
    pub(crate) inputs: BTreeMap<String, Entity<InputState>>,
    pub(crate) error: Option<String>,
    on_save: SaveTheme,
    on_cancel: Cancel,
    _subscriptions: Vec<Subscription>,
}

impl ThemeEditor {
    pub(crate) fn new(
        seed: ThemeEditorSeed,
        on_save: SaveTheme,
        on_cancel: Cancel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let source = seed.editing.clone().or_else(|| seed.seed.clone());
        let name = seed
            .editing
            .as_ref()
            .map(|theme| theme.label.clone())
            .or(seed.seed_name)
            .unwrap_or_default();
        let appearance = source
            .as_ref()
            .filter(|theme| theme.modes().len() == 1)
            .map(|theme| theme.appearance)
            .unwrap_or(seed.initial_appearance);
        let mut colors = BTreeMap::from([
            (
                ThemeAppearance::Light,
                settings_themes::default_colors(ThemeAppearance::Light),
            ),
            (
                ThemeAppearance::Dark,
                settings_themes::default_colors(ThemeAppearance::Dark),
            ),
        ]);
        if let Some(source) = &source {
            for mode in ThemeAppearance::ALL {
                if let Some(mode_colors) = source.colors_for(mode) {
                    colors.insert(mode, mode_colors.clone());
                }
            }
        }
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("e.g. Rosewood")
                .default_value(name)
        });
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter colors"));
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &name_input,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.error = None;
                    cx.notify();
                }
            },
        ));
        subscriptions.push(
            cx.subscribe_in(&filter, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        );
        let mut editor = Self {
            editing_id: seed.editing.as_ref().map(|theme| theme.id.clone()),
            editing: seed.editing,
            name: name_input,
            filter,
            appearance,
            advanced: source.is_some(),
            colors,
            inputs: BTreeMap::new(),
            error: None,
            on_save,
            on_cancel,
            _subscriptions: subscriptions,
        };
        editor.rebuild_inputs(window, cx);
        let focus = editor.name.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        editor
    }

    fn rebuild_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.inputs.clear();
        let values = self
            .colors
            .get(&self.appearance)
            .cloned()
            .unwrap_or_default();
        for role in THEME_COLOR_ROLES {
            let value = values.get(*role).cloned().unwrap_or_default();
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("#rrggbb")
                    .default_value(value)
            });
            let role = (*role).to_owned();
            let subscription_role = role.clone();
            let subscription_input = input.clone();
            self._subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        let value = subscription_input.read(cx).value().to_string();
                        if let Some(colors) = this.colors.get_mut(&this.appearance) {
                            colors.insert(subscription_role.clone(), value);
                        }
                        cx.notify();
                    }
                },
            ));
            self.inputs.insert(role, input);
        }
    }

    fn sync_inputs(&mut self, cx: &App) {
        let Some(colors) = self.colors.get_mut(&self.appearance) else {
            return;
        };
        for (role, input) in &self.inputs {
            colors.insert(role.clone(), input.read(cx).value().to_string());
        }
    }

    fn set_appearance(
        &mut self,
        appearance: ThemeAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.appearance == appearance {
            return;
        }
        self.sync_inputs(cx);
        self.appearance = appearance;
        self.error = None;
        let values = self.colors.get(&appearance).cloned().unwrap_or_default();
        for (role, input) in &self.inputs {
            let value = values.get(role).cloned().unwrap_or_default();
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        cx.notify();
    }

    fn set_advanced(&mut self, advanced: bool, cx: &mut Context<Self>) {
        self.sync_inputs(cx);
        self.advanced = advanced;
        self.error = None;
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_inputs(cx);
        let name = self.name.read(cx).value().trim().to_owned();
        if !is_theme_label(&name) {
            self.error = Some("Theme files need a name (48 characters or fewer).".into());
            cx.notify();
            return;
        }
        let active = self
            .colors
            .get(&self.appearance)
            .cloned()
            .unwrap_or_default();
        if self.advanced {
            for (role, color) in &active {
                if is_theme_color_role(role) && parse_css_color(color).is_none() {
                    self.error = Some(format!(
                        "The color for \"{role}\" must be a literal CSS color such as oklch(0.62 0.2 280)."
                    ));
                    cx.notify();
                    return;
                }
            }
        }
        let canvas = active.get("canvas").cloned().unwrap_or_default();
        let accent = active.get("accent").cloned().unwrap_or_default();
        let colors = if self.advanced {
            active
        } else {
            if parse_css_color(&canvas).is_none() || parse_css_color(&accent).is_none() {
                self.error = Some(
                    "Background and accent must be literal CSS colors such as #1b4ed8.".into(),
                );
                cx.notify();
                return;
            }
            derive_palette(self.appearance, &canvas, &accent)
        };
        let id = match &self.editing {
            Some(editing) if editing.label == name => editing.id.clone(),
            _ => theme_id_from_name(&name),
        };
        if !is_valid_theme_id(&id) {
            self.error =
                Some("Theme ids may only contain lowercase letters, numbers, and hyphens.".into());
            cx.notify();
            return;
        }
        if is_reserved_theme_id(&id) {
            self.error = Some(format!("The theme id \"{id}\" is reserved."));
            cx.notify();
            return;
        }
        let mut theme = self.editing.clone().unwrap_or_else(|| ThemeDefinition {
            id: id.clone(),
            label: name.clone(),
            appearance: self.appearance,
            colors: BTreeMap::new(),
            variants: BTreeMap::new(),
            syntax: None,
            collection: None,
            managed: false,
            css: None,
        });
        theme.id = id;
        theme.label = name;
        if let Some(editing) = &self.editing {
            if editing.appearance == self.appearance {
                theme.colors = colors;
            } else {
                theme.variants.insert(self.appearance, colors);
            }
            theme.appearance = editing.appearance;
        } else {
            theme.appearance = self.appearance;
            theme.colors = colors;
            theme.variants.clear();
            theme.collection = None;
        }
        match (self.on_save)(theme, self.editing_id.clone(), window, cx) {
            Ok(()) => {}
            Err(message) => {
                self.error = Some(message);
                cx.notify();
            }
        }
    }

    fn color_row(&self, role: &'static str, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let value = self
            .colors
            .get(&self.appearance)
            .and_then(|colors| colors.get(role))
            .cloned()
            .unwrap_or_default();
        let swatch = parse_css_color(&value)
            .map(|[r, g, b]| {
                let byte = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
                gpui::rgb(byte(r) << 16 | byte(g) << 8 | byte(b))
            })
            .unwrap_or_else(|| gpui::rgb(0x71717b));
        let input = self.inputs.get(role).cloned();
        h_flex()
            .w_full()
            .items_center()
            .gap_3()
            .child(
                div()
                    .w(px(168.))
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(theme.foreground)
                    .child(role_label(role)),
            )
            .child(
                div()
                    .w(px(220.))
                    .max_w_full()
                    .when_some(input, |this, input| {
                        this.child(field(&input, false, window, cx))
                    }),
            )
            .child(
                div()
                    .size(px(22.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(swatch),
            )
            .into_any_element()
    }

    fn appearance_button(&self, appearance: ThemeAppearance, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.appearance == appearance;
        let view = cx.entity();
        button(
            format!("settings-theme-editor-appearance-{}", appearance.wire()),
            if selected {
                Variant::Primary
            } else {
                Variant::Outline
            },
            true,
            cx,
        )
        .debug_selector(|| format!("settings-theme-editor-appearance-{}", appearance.wire()))
        .child(appearance.label())
        .on_click(move |_, window, cx| {
            view.update(cx, |this, cx| this.set_appearance(appearance, window, cx))
        })
        .into_any_element()
    }

    fn advanced_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let advanced = self.advanced;
        button(
            "settings-theme-editor-advanced",
            if advanced {
                Variant::Primary
            } else {
                Variant::Outline
            },
            true,
            cx,
        )
        .debug_selector(|| "settings-theme-editor-advanced".to_owned())
        .child(if advanced { "Advanced" } else { "Simple" })
        .on_click(move |_, _, cx| view.update(cx, |this, cx| this.set_advanced(!advanced, cx)))
        .into_any_element()
    }

    pub(crate) fn dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let editing = self.editing.is_some();
        let mut body = vec![
            labeled("Theme name", field(&self.name, false, window, cx)).into_any_element(),
            labeled(
                "Appearance",
                h_flex()
                    .gap_2()
                    .child(self.appearance_button(ThemeAppearance::Light, cx))
                    .child(self.appearance_button(ThemeAppearance::Dark, cx))
                    .child(div().flex_1())
                    .child(self.advanced_button(cx)),
            )
            .into_any_element(),
        ];
        if self.advanced {
            body.push(
                labeled("Filter colors", field(&self.filter, false, window, cx)).into_any_element(),
            );
        }
        let query = self.filter.read(cx).value().trim().to_lowercase();
        let roles: Vec<&'static str> = if self.advanced {
            THEME_COLOR_ROLES
                .iter()
                .copied()
                .filter(|role| {
                    query.is_empty()
                        || role.to_lowercase().contains(&query)
                        || role_label(role).to_lowercase().contains(&query)
                })
                .collect()
        } else {
            vec!["canvas", "accent"]
        };
        if roles.is_empty() {
            body.push(note("No matching colors.", cx).into_any_element());
        }
        for role in roles {
            body.push(self.color_row(role, window, cx));
        }
        if let Some(error) = &self.error {
            body.push(problem(error.clone(), cx).into_any_element());
        }
        let cancel = self.on_cancel.clone();
        let cancel_click = self.on_cancel.clone();
        let save = cx.entity();
        let footer = vec![
            button("settings-theme-editor-cancel", Variant::Outline, true, cx)
                .debug_selector(|| "settings-theme-editor-cancel".to_owned())
                .child("Cancel")
                .on_click(move |_, window, cx| cancel_click(window, cx))
                .into_any_element(),
            button("settings-theme-editor-save", Variant::Primary, true, cx)
                .debug_selector(|| "settings-theme-editor-save".to_owned())
                .child(if editing {
                    "Save theme"
                } else {
                    "Create theme"
                })
                .on_click(move |_, window, cx| save.update(cx, |this, cx| this.save(window, cx)))
                .into_any_element(),
        ];
        dialog_of(
            "settings-theme-editor",
            EDITOR_WIDTH,
            if editing {
                "Edit theme"
            } else {
                "Create theme"
            },
            if editing {
                "Change the theme's name, appearance and colors."
            } else {
                "Create a custom theme from the current palette."
            },
            body,
            footer,
            move |window, cx| cancel(window, cx),
            cx,
        )
    }
}

fn role_label(role: &str) -> &'static str {
    match role {
        "canvas" => "Background",
        "accent" => "Accent",
        "surface" => "Surface",
        "surfaceRaised" => "Raised surface",
        "surfaceOverlay" => "Overlay surface",
        "text" => "Text",
        "textMuted" => "Muted text",
        "border" => "Border",
        "input" => "Input",
        "focus" => "Focus",
        "accentForeground" => "Accent foreground",
        "secondary" => "Secondary",
        "secondaryForeground" => "Secondary foreground",
        "muted" => "Muted",
        "mutedForeground" => "Muted foreground",
        "placeholder" => "Placeholder",
        "secondaryLabel" => "Secondary label",
        "iconMuted" => "Muted icon",
        "accentSurface" => "Accent surface",
        "accentSurfaceForeground" => "Accent surface foreground",
        "messageSurface" => "Message surface",
        "messageForeground" => "Message foreground",
        "messageAction" => "Message action",
        "messageActionForeground" => "Message action foreground",
        "messageActionHover" => "Message action hover",
        "sidebar" => "Sidebar",
        "sidebarForeground" => "Sidebar foreground",
        "sidebarMutedForeground" => "Sidebar muted foreground",
        "sidebarControlSurface" => "Sidebar controls",
        "sidebarRowHover" => "Sidebar row hover",
        "sidebarRowActive" => "Sidebar row active",
        "sidebarRowSelected" => "Sidebar row selected",
        "sidebarBorder" => "Sidebar border",
        "codeBackground" => "Code background",
        "codeForeground" => "Code foreground",
        "terminalBackground" => "Terminal background",
        "terminalForeground" => "Terminal foreground",
        "terminalCursor" => "Terminal cursor",
        "terminalSelection" => "Terminal selection",
        "terminalScrollbar" => "Terminal scrollbar",
        "terminalScrollbarHover" => "Terminal scrollbar hover",
        "error" => "Error",
        "errorForeground" => "Error foreground",
        "errorSurface" => "Error surface",
        "warning" => "Warning",
        "warningForeground" => "Warning foreground",
        "warningSurface" => "Warning surface",
        "update" => "Update",
        "updateForeground" => "Update foreground",
        "updateSurface" => "Update surface",
        "chrome" => "Chrome",
        "toolbar" => "Toolbar",
        "toolbarForeground" => "Toolbar foreground",
        "toolbarBorder" => "Toolbar border",
        "toolbarControl" => "Toolbar control",
        "toolbarControlForeground" => "Toolbar control foreground",
        "toolbarControlHover" => "Toolbar control hover",
        "searchMatchBackground" => "Search match",
        "searchMatchForeground" => "Search match foreground",
        "searchMatchActiveBackground" => "Active search match",
        "searchMatchActiveForeground" => "Active search match foreground",
        _ => "Color",
    }
}

pub(crate) enum ThemeImportAction {
    Install,
    Update,
}

pub(crate) struct ThemeImportDialog {
    pub(crate) json: Entity<TextareaState>,
    pub(crate) search: Entity<InputState>,
    themes: Vec<ThemeDefinition>,
    installed_ids: BTreeSet<String>,
    pub(crate) error: Option<String>,
    pub(crate) conflict: Option<ThemeDefinition>,
    on_import:
        Rc<dyn Fn(ThemeDefinition, ThemeImportAction, &mut Window, &mut App) -> Result<(), String>>,
    on_duplicate: Rc<dyn Fn(ThemeDefinition, &mut Window, &mut App)>,
    on_cancel: Cancel,
    _subscriptions: Vec<Subscription>,
}

impl ThemeImportDialog {
    pub(crate) fn new(
        themes: Vec<ThemeDefinition>,
        installed_ids: BTreeSet<String>,
        on_import: Rc<
            dyn Fn(ThemeDefinition, ThemeImportAction, &mut Window, &mut App) -> Result<(), String>,
        >,
        on_duplicate: Rc<dyn Fn(ThemeDefinition, &mut Window, &mut App)>,
        on_cancel: Cancel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let json = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Paste a theme JSON file")
                .auto_grow(5, 12)
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search themes"));
        let mut subscriptions = Vec::new();
        subscriptions.push(
            cx.subscribe_in(&json, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.error = None;
                    cx.notify();
                }
            }),
        );
        subscriptions.push(
            cx.subscribe_in(&search, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        );
        let dialog = Self {
            json,
            search,
            themes,
            installed_ids,
            error: None,
            conflict: None,
            on_import,
            on_duplicate,
            on_cancel,
            _subscriptions: subscriptions,
        };
        let focus = dialog.search.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        dialog
    }

    fn import(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.json.read(cx).value().to_string();
        if text.len() > MAX_THEME_FILE_BYTES {
            self.error = Some(format!(
                "That theme file is too large. Theme files are limited to {} KB.",
                MAX_THEME_FILE_BYTES / 1024
            ));
            cx.notify();
            return;
        }
        let value: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(_) => {
                self.error = Some("That theme file is invalid.".into());
                cx.notify();
                return;
            }
        };
        let theme = match parse_theme_file(&value) {
            Ok(theme) => theme,
            Err(theme_error) => match parse_environment_theme_file(&value) {
                Ok(theme) => theme,
                Err(_) => {
                    self.error = Some(theme_error);
                    cx.notify();
                    return;
                }
            },
        };
        if !replace && self.installed_ids.contains(&theme.id) {
            self.conflict = Some(theme);
            self.error = None;
            cx.notify();
            return;
        }
        let action = if replace {
            ThemeImportAction::Update
        } else {
            ThemeImportAction::Install
        };
        match (self.on_import)(theme, action, window, cx) {
            Ok(()) => {}
            Err(message) => {
                self.error = Some(message);
                cx.notify();
            }
        }
    }

    fn keep_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut theme) = self.conflict.take() else {
            return;
        };
        let mut copy = 1;
        let base = theme.label.clone();
        loop {
            let label = if copy == 1 {
                format!("{base} copy")
            } else {
                format!("{base} copy {copy}")
            };
            let id = theme_id_from_name(&label);
            if !self.installed_ids.contains(&id) {
                theme.label = label;
                theme.id = id;
                break;
            }
            copy += 1;
        }
        match (self.on_import)(theme, ThemeImportAction::Install, window, cx) {
            Ok(()) => {}
            Err(message) => {
                self.error = Some(message);
                cx.notify();
            }
        }
    }

    fn search_results(&self, cx: &App) -> Vec<ThemeDefinition> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        self.themes
            .iter()
            .filter(|theme| query.is_empty() || theme.label.to_lowercase().contains(&query))
            .take(8)
            .cloned()
            .collect()
    }

    fn result_row(
        &self,
        index: usize,
        theme: &ThemeDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = Tokens::of(cx);
        let duplicate = cx.entity();
        let theme_for_click = theme.clone();
        let scale = window.scale_factor().ceil().clamp(1., 4.) as u32;
        let preview = theme.modes().first().copied().unwrap_or(theme.appearance);
        h_flex()
            .w_full()
            .items_center()
            .gap_3()
            .py_1()
            .child(orb_palette(
                theme.orb(preview),
                preview == ThemeAppearance::Dark,
                scale,
                cx,
            ))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .text_color(tokens.foreground)
                            .truncate()
                            .child(theme.label.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.muted_foreground)
                            .child(theme.id.clone()),
                    ),
            )
            .child(
                button(
                    format!("settings-theme-search-result-{index}"),
                    Variant::Outline,
                    true,
                    cx,
                )
                .debug_selector(|| format!("settings-theme-search-result-{index}"))
                .child("Duplicate")
                .on_click(move |_, window, cx| {
                    duplicate.update(cx, |this, cx| {
                        (this.on_duplicate)(theme_for_click.clone(), window, cx)
                    })
                }),
            )
            .into_any_element()
    }

    pub(crate) fn dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut body = Vec::new();
        body.push(
            v_flex()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child("Search themes"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child("Find a built-in, maintainer or custom theme to duplicate."),
                )
                .child(field(&self.search, false, window, cx))
                .children(
                    self.search_results(cx)
                        .into_iter()
                        .enumerate()
                        .map(|(index, theme)| self.result_row(index, &theme, window, cx))
                        .collect::<Vec<_>>(),
                )
                .into_any_element(),
        );
        body.push(
            div()
                .h(px(1.))
                .w_full()
                .bg(Tokens::of(cx).border)
                .into_any_element(),
        );
        if let Some(conflict) = &self.conflict {
            body.push(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Already installed"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(conflict.label.clone()),
                    )
                    .into_any_element(),
            );
        } else {
            body.push(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Theme JSON"),
                    )
                    .child(
                        div()
                            .id("settings-theme-import-json")
                            .debug_selector(|| "settings-theme-import-json".to_owned())
                            .min_h(px(140.))
                            .max_h(px(320.))
                            .overflow_hidden()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(Tokens::of(cx).input)
                            .bg(Tokens::of(cx).background)
                            .p_2()
                            .child(Textarea::new(&self.json)),
                    )
                    .into_any_element(),
            );
        }
        if let Some(error) = &self.error {
            body.push(problem(error.clone(), cx).into_any_element());
        }
        let cancel = self.on_cancel.clone();
        let cancel_click = self.on_cancel.clone();
        let mut footer = vec![
            button("settings-theme-import-cancel", Variant::Outline, true, cx)
                .debug_selector(|| "settings-theme-import-cancel".to_owned())
                .child("Cancel")
                .on_click(move |_, window, cx| cancel_click(window, cx))
                .into_any_element(),
        ];
        if self.conflict.is_some() {
            let back = cx.entity();
            let update = cx.entity();
            let keep = cx.entity();
            footer.push(
                button("settings-theme-import-back", Variant::Ghost, true, cx)
                    .debug_selector(|| "settings-theme-import-back".to_owned())
                    .child("Back")
                    .on_click(move |_, _, cx| {
                        back.update(cx, |this, cx| {
                            this.conflict = None;
                            cx.notify();
                        })
                    })
                    .into_any_element(),
            );
            footer.push(
                button("settings-theme-import-update", Variant::Outline, true, cx)
                    .debug_selector(|| "settings-theme-import-update".to_owned())
                    .child("Update existing")
                    .on_click(move |_, window, cx| {
                        update.update(cx, |this, cx| this.import(true, window, cx))
                    })
                    .into_any_element(),
            );
            footer.push(
                button("settings-theme-import-copy", Variant::Primary, true, cx)
                    .debug_selector(|| "settings-theme-import-copy".to_owned())
                    .child("Keep both")
                    .on_click(move |_, window, cx| {
                        keep.update(cx, |this, cx| this.keep_copy(window, cx))
                    })
                    .into_any_element(),
            );
        } else {
            let add = cx.entity();
            footer.push(
                button("settings-theme-import-add", Variant::Primary, true, cx)
                    .debug_selector(|| "settings-theme-import-add".to_owned())
                    .child("Add theme")
                    .on_click(move |_, window, cx| {
                        add.update(cx, |this, cx| this.import(false, window, cx))
                    })
                    .into_any_element(),
            );
        }
        dialog_of(
            "settings-theme-import",
            IMPORT_WIDTH,
            "Add a theme",
            "Search the themes you already have, or paste a theme JSON file.",
            body,
            footer,
            move |window, cx| cancel(window, cx),
            cx,
        )
    }
}

/// The export action: native has no browser download, so the file lands on the clipboard and the
/// panel says so. The JSON is exactly `serializeThemeFile` output.
pub(crate) fn export_theme(theme: &ThemeDefinition, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(serialize_theme_file(theme)));
}
