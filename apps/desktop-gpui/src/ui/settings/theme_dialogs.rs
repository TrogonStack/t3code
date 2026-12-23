//! The custom theme editor and import dialog of Appearance > Themes. Both are native overlays:
//! the editor writes the same `ThemeDefinition` the web editor writes, and the import dialog
//! accepts native JSON and converts VS Code JSON or VSIX packages through the same theme library.

use super::devices_panel::widgets::{Variant, button, dialog_of, field, labeled, note, problem};
use super::tokens::Tokens;
use super::*;
use crate::localization::settings_text as tr;
use crate::open_vsx_themes::{self, Extension, Sort};
use crate::settings_themes::{
    self, MAX_THEME_FILE_BYTES, THEME_COLOR_ROLES, ThemeAppearance, ThemeDefinition,
    derive_palette, is_reserved_theme_id, is_theme_color_role, is_theme_label, is_valid_theme_id,
    parse_css_color, parse_environment_theme_file, parse_theme_file, serialize_theme_file,
    theme_id_from_name,
};
use crate::vscode_theme;
use gpui::{Entity, Subscription, Task};
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;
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
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Filter colors")));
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
            self.error = Some(tr("Theme files need a name (48 characters or fewer).").into());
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
            self.error = Some(
                tr("Theme ids may only contain lowercase letters, numbers, and hyphens.").into(),
            );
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
        .child(if advanced {
            tr("Advanced")
        } else {
            tr("Simple")
        })
        .on_click(move |_, _, cx| view.update(cx, |this, cx| this.set_advanced(!advanced, cx)))
        .into_any_element()
    }

    pub(crate) fn dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        crate::ui::settings::sync_placeholder(&self.filter, "Filter colors", window, cx);
        let editing = self.editing.is_some();
        let mut body = vec![
            labeled(tr("Theme name"), field(&self.name, false, window, cx)).into_any_element(),
            labeled(
                tr("Appearance"),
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
                labeled(tr("Filter colors"), field(&self.filter, false, window, cx))
                    .into_any_element(),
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
                .child(tr("Cancel"))
                .on_click(move |_, window, cx| cancel_click(window, cx))
                .into_any_element(),
            button("settings-theme-editor-save", Variant::Primary, true, cx)
                .debug_selector(|| "settings-theme-editor-save".to_owned())
                .child(if editing {
                    tr("Save theme")
                } else {
                    tr("Create theme")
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
    ReplaceCollection(String),
}

type ImportThemes = Rc<
    dyn Fn(
        Vec<ThemeDefinition>,
        ThemeImportAction,
        bool,
        &mut Window,
        &mut App,
    ) -> Result<(), String>,
>;

pub(crate) struct ThemeImportDialog {
    pub(crate) json: Entity<TextareaState>,
    pub(crate) search: Entity<InputState>,
    search_state: CommunitySearch,
    search_task: Option<Task<()>>,
    install_task: Option<Task<()>>,
    sort: Sort,
    installed_collections: BTreeSet<String>,
    pending_update: Option<Extension>,
    installed_ids: BTreeSet<String>,
    pub(crate) file_name: Option<String>,
    pub(crate) reading: bool,
    pub(crate) error: Option<String>,
    pub(crate) conflict: Vec<ThemeDefinition>,
    on_import: ImportThemes,
    on_cancel: Cancel,
    _subscriptions: Vec<Subscription>,
}

enum CommunitySearch {
    Idle,
    Loading,
    Results(Vec<Extension>),
    Failed(String),
}

impl ThemeImportDialog {
    pub(crate) fn new(
        installed_collections: BTreeSet<String>,
        installed_ids: BTreeSet<String>,
        on_import: ImportThemes,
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
        subscriptions.push(cx.subscribe_in(
            &search,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change | InputEvent::PressEnter { .. }) {
                    this.search_community(matches!(event, InputEvent::Change), window, cx);
                }
            },
        ));
        let dialog = Self {
            json,
            search,
            search_state: CommunitySearch::Idle,
            search_task: None,
            install_task: None,
            sort: Sort::default(),
            installed_collections,
            pending_update: None,
            installed_ids,
            file_name: None,
            reading: false,
            error: None,
            conflict: Vec::new(),
            on_import,
            on_cancel,
            _subscriptions: subscriptions,
        };
        let focus = dialog.search.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        dialog
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading || self.install_task.is_some() {
            return;
        }
        let text = self.json.read(cx).value().to_string();
        let theme = match parse_import_text(&text) {
            Ok(theme) => theme,
            Err(message) => {
                self.error = Some(message);
                cx.notify();
                return;
            }
        };
        if self.installed_ids.contains(&theme.id) {
            self.conflict = vec![theme];
            self.error = None;
            cx.notify();
            return;
        }
        self.finish_import(vec![theme], ThemeImportAction::Install, true, window, cx);
    }

    fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading || self.install_task.is_some() {
            return;
        }
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Choose theme files".into()),
        });
        let executor = cx.background_executor().clone();
        self.reading = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = match picked.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => Ok(Some(
                    executor
                        .spawn(async move {
                            if paths.len() > 40 {
                                return Err("Choose at most 40 theme files at a time.".to_owned());
                            }
                            Ok(paths.iter().map(|path| read_theme_file(path)).collect())
                        })
                        .await,
                )),
                Ok(Err(error)) => Err(error),
                _ => Ok(None),
            };
            this.update_in(cx, |this, window, cx| {
                this.reading = false;
                match result {
                    Ok(Some(Ok(files))) => this.ingest_files(files, window, cx),
                    Ok(Some(Err(message))) => {
                        this.error = Some(message);
                        cx.notify();
                    }
                    Err(error) => {
                        this.error = Some(format!("Could not choose theme files: {error}"));
                        cx.notify();
                    }
                    _ => cx.notify(),
                }
            })
            .ok();
        })
        .detach();
    }

    fn ingest_files(
        &mut self,
        files: Vec<ReadThemeFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let [file] = files.as_slice()
            && let ThemeFileBody::Text(text) = &file.body
        {
            self.file_name = Some(file.name.clone());
            self.json
                .update(cx, |json, cx| json.set_value(text.clone(), window, cx));
            self.error = None;
            cx.notify();
            return;
        }

        let multiple = files.len() > 1;
        let mut failures = Vec::new();
        let mut parsed = Vec::new();
        for file in files {
            let themes = match file.body {
                ThemeFileBody::Text(text) => parse_import_text(&text).map(|theme| vec![theme]),
                ThemeFileBody::Package(result) => result,
                ThemeFileBody::Oversized { size, limit } => Err(unread_theme_message(size, limit)),
                ThemeFileBody::Unreadable => {
                    Err(tr("Could not read that file. Paste the JSON below instead.").into())
                }
            };
            match themes {
                Ok(themes) => {
                    parsed.extend(themes.into_iter().map(|theme| (file.name.clone(), theme)))
                }
                Err(message) if !multiple => failures.push(message),
                Err(message) => failures.push(format!("{}: {message}", file.name)),
            }
        }
        let mut install = Vec::new();
        let mut conflicts = Vec::new();
        let mut claimed = BTreeSet::new();
        for (name, theme) in parsed {
            if !claimed.insert(theme.id.clone()) {
                failures.push(format!(
                    "{name}: A theme named \"{}\" is already in this import.",
                    theme.label
                ));
            } else if self.installed_ids.contains(&theme.id) {
                conflicts.push(theme);
            } else {
                install.push(theme);
            }
        }
        if !install.is_empty() {
            let close = conflicts.is_empty() && failures.is_empty();
            let ids: Vec<String> = install.iter().map(|theme| theme.id.clone()).collect();
            match (self.on_import)(install, ThemeImportAction::Install, close, window, cx) {
                Ok(()) => {
                    self.installed_ids.extend(ids);
                    if close {
                        return;
                    }
                }
                Err(message) => failures.push(message),
            }
        }
        self.conflict = conflicts;
        self.error = if failures.is_empty() {
            None
        } else {
            Some(failures.join("; "))
        };
        cx.notify();
    }

    fn finish_import(
        &mut self,
        themes: Vec<ThemeDefinition>,
        action: ThemeImportAction,
        close: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (self.on_import)(themes, action, close, window, cx) {
            Ok(()) => {}
            Err(message) => {
                self.error = Some(message);
                cx.notify();
            }
        }
    }

    fn update_existing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.conflict.is_empty() {
            return;
        }
        let themes = self.conflict.clone();
        self.finish_import(themes, ThemeImportAction::Update, true, window, cx);
    }

    fn keep_copies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.conflict.is_empty() {
            return;
        }
        let mut copies = Vec::new();
        for theme in self.conflict.clone() {
            match versioned_copy(theme, &self.installed_ids, &copies) {
                Ok(copy) => copies.push(copy),
                Err(message) => {
                    self.error = Some(message);
                    cx.notify();
                    return;
                }
            }
        }
        self.finish_import(copies, ThemeImportAction::Install, true, window, cx);
    }

    fn file_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        let view = cx.entity();
        let busy = self.reading || self.install_task.is_some();
        let hint = self
            .file_name
            .clone()
            .unwrap_or_else(|| "Choose a theme JSON or VSIX file".into());
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(tokens.foreground)
                            .child(tr("Theme file")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.muted_foreground)
                            .truncate()
                            .child(hint),
                    ),
            )
            .child(
                button("settings-theme-import-files", Variant::Outline, !busy, cx)
                    .debug_selector(|| "settings-theme-import-files".to_owned())
                    .child(if self.reading {
                        tr("Reading…")
                    } else {
                        tr("Choose files")
                    })
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| this.choose_files(window, cx))
                    }),
            )
            .into_any_element()
    }

    fn search_community(&mut self, debounce: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.search_task = None;
        let query = self
            .search
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(128)
            .collect::<String>();
        if query.is_empty() {
            self.search_state = CommunitySearch::Idle;
            cx.notify();
            return;
        }
        let sort = self.sort;
        self.search_state = CommunitySearch::Loading;
        cx.notify();
        self.search_task = Some(cx.spawn_in(window, async move |this, cx| {
            if debounce {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(350))
                    .await;
            }
            let result =
                open_vsx_themes::run(async move { open_vsx_themes::search(&query, sort).await })
                    .await;
            let _ = this.update(cx, |this, cx| {
                this.search_state = match result {
                    Ok(results) => CommunitySearch::Results(results),
                    Err(error) => CommunitySearch::Failed(error),
                };
                cx.notify();
            });
        }));
    }

    fn install_community(
        &mut self,
        extension: Extension,
        confirmed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.install_task.is_some() || self.reading {
            return;
        }
        let collection = extension.collection_id();
        if self.installed_collections.contains(&collection) && !confirmed {
            self.pending_update = Some(extension);
            cx.notify();
            return;
        }
        self.pending_update = None;
        self.error = None;
        self.install_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = open_vsx_themes::run(open_vsx_themes::download(extension)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.install_task = None;
                match result {
                    Ok(themes) => this.finish_import(
                        themes,
                        ThemeImportAction::ReplaceCollection(collection),
                        true,
                        window,
                        cx,
                    ),
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn result_row(&self, index: usize, extension: Extension, cx: &mut Context<Self>) -> AnyElement {
        let tokens = Tokens::of(cx);
        let view = cx.entity();
        let disabled = self.install_task.is_some() || self.reading;
        let installed = self
            .installed_collections
            .contains(&extension.collection_id());
        h_flex()
            .w_full()
            .items_center()
            .gap_3()
            .py_1()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .text_color(tokens.foreground)
                            .truncate()
                            .child(extension.label.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.muted_foreground)
                            .truncate()
                            .child(extension.id()),
                    )
                    .when(!extension.description.is_empty(), |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(tokens.muted_foreground)
                                .truncate()
                                .child(extension.description.clone()),
                        )
                    }),
            )
            .child(
                button(
                    format!("settings-theme-search-result-{index}"),
                    Variant::Outline,
                    !disabled,
                    cx,
                )
                .debug_selector(|| format!("settings-theme-search-result-{index}"))
                .child(if installed {
                    tr("Update")
                } else {
                    tr("Import")
                })
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        this.install_community(extension.clone(), false, window, cx);
                    })
                }),
            )
            .into_any_element()
    }

    fn community_search(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut section = v_flex()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr("Search community themes")),
            )
            .child(note("Find color themes from Open VSX.", cx))
            .child(field(&self.search, false, window, cx));
        let mut sorts = h_flex().gap_1().flex_wrap();
        for sort in Sort::ALL {
            let view = cx.entity();
            sorts = sorts.child(
                button(
                    sort.label(),
                    if self.sort == sort {
                        Variant::Outline
                    } else {
                        Variant::Ghost
                    },
                    true,
                    cx,
                )
                .child(sort.label())
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        if this.sort != sort {
                            this.sort = sort;
                            this.search_community(false, window, cx);
                        }
                    })
                }),
            );
        }
        section = section.child(sorts);
        section = match &self.search_state {
            CommunitySearch::Idle => section.child(
                h_flex().gap_1().flex_wrap().children(
                    ["Dracula", "Catppuccin", "Nord", "Tokyo Night"]
                        .into_iter()
                        .map(|suggestion| {
                            let search = self.search.clone();
                            button(suggestion, Variant::Ghost, true, cx)
                                .child(suggestion)
                                .on_click(move |_, window, cx| {
                                    search.update(cx, |search, cx| {
                                        search.set_value(suggestion, window, cx)
                                    })
                                })
                        })
                        .collect::<Vec<_>>(),
                ),
            ),
            CommunitySearch::Loading => section.child(note("Searching Open VSX…", cx)),
            CommunitySearch::Failed(error) => section.child(problem(error.clone(), cx)),
            CommunitySearch::Results(results) if results.is_empty() => {
                section.child(note("No matching themes.", cx))
            }
            CommunitySearch::Results(results) => section.children(
                results
                    .iter()
                    .cloned()
                    .enumerate()
                    .map(|(index, extension)| self.result_row(index, extension, cx))
                    .collect::<Vec<_>>(),
            ),
        };
        if self.install_task.is_some() {
            section = section.child(note("Importing theme pack…", cx));
        }
        section.into_any_element()
    }

    pub(crate) fn dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        crate::ui::settings::sync_placeholder(&self.search, "Search themes", window, cx);
        let mut body = Vec::new();
        if let Some(extension) = &self.pending_update {
            let view = cx.entity();
            let extension = extension.clone();
            let summary = format!(
                "Replace the installed themes from {} with the selected version?",
                extension.label
            );
            let cancel = cx.entity();
            return dialog_of(
                "settings-theme-collection-update",
                IMPORT_WIDTH,
                "Update theme pack?",
                summary,
                Vec::new(),
                vec![
                    button("settings-theme-collection-back", Variant::Outline, true, cx)
                        .child(tr("Back"))
                        .on_click(move |_, _, cx| {
                            cancel.update(cx, |this, cx| {
                                this.pending_update = None;
                                cx.notify();
                            })
                        })
                        .into_any_element(),
                    button(
                        "settings-theme-collection-confirm",
                        Variant::Primary,
                        true,
                        cx,
                    )
                    .child(tr("Update"))
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.install_community(extension.clone(), true, window, cx);
                        })
                    })
                    .into_any_element(),
                ],
                {
                    let cancel = self.on_cancel.clone();
                    move |window, cx| cancel(window, cx)
                },
                cx,
            );
        }
        if self.conflict.is_empty() {
            body.push(self.community_search(window, cx));
            body.push(
                div()
                    .h(px(1.))
                    .w_full()
                    .bg(Tokens::of(cx).border)
                    .into_any_element(),
            );
        }
        if !self.conflict.is_empty() {
            let labels = self
                .conflict
                .iter()
                .map(|theme| theme.label.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            body.push(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr("Already installed")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(labels),
                    )
                    .into_any_element(),
            );
        } else {
            body.push(self.file_row(cx));
            body.push(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr("Theme JSON")),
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
                .child(tr("Cancel"))
                .on_click(move |_, window, cx| cancel_click(window, cx))
                .into_any_element(),
        ];
        if !self.conflict.is_empty() {
            let back = cx.entity();
            let update = cx.entity();
            let keep = cx.entity();
            footer.push(
                button("settings-theme-import-back", Variant::Ghost, true, cx)
                    .debug_selector(|| "settings-theme-import-back".to_owned())
                    .child(tr("Back"))
                    .on_click(move |_, _, cx| {
                        back.update(cx, |this, cx| {
                            this.conflict.clear();
                            cx.notify();
                        })
                    })
                    .into_any_element(),
            );
            footer.push(
                button("settings-theme-import-update", Variant::Outline, true, cx)
                    .debug_selector(|| "settings-theme-import-update".to_owned())
                    .child(tr("Update existing"))
                    .on_click(move |_, window, cx| {
                        update.update(cx, |this, cx| this.update_existing(window, cx))
                    })
                    .into_any_element(),
            );
            footer.push(
                button("settings-theme-import-copy", Variant::Primary, true, cx)
                    .debug_selector(|| "settings-theme-import-copy".to_owned())
                    .child(tr("Keep both"))
                    .on_click(move |_, window, cx| {
                        keep.update(cx, |this, cx| this.keep_copies(window, cx))
                    })
                    .into_any_element(),
            );
        } else {
            let add = cx.entity();
            let reading = self.reading || self.install_task.is_some();
            footer.push(
                button("settings-theme-import-add", Variant::Primary, !reading, cx)
                    .debug_selector(|| "settings-theme-import-add".to_owned())
                    .child(tr("Add theme"))
                    .on_click(move |_, window, cx| {
                        add.update(cx, |this, cx| this.import(window, cx))
                    })
                    .into_any_element(),
            );
        }
        dialog_of(
            "settings-theme-import",
            IMPORT_WIDTH,
            "Add a theme",
            "Search Open VSX, choose a JSON or VSIX file, or paste theme JSON.",
            body,
            footer,
            move |window, cx| cancel(window, cx),
            cx,
        )
    }
}

enum ThemeFileBody {
    Text(String),
    Oversized { size: u64, limit: usize },
    Package(Result<Vec<ThemeDefinition>, String>),
    Unreadable,
}

struct ReadThemeFile {
    name: String,
    body: ThemeFileBody,
}

/// Stat before open. A file over the limit is never read, and a file that grows past the
/// limit between the stat and the read is discarded.
fn read_theme_file(path: &Path) -> ReadThemeFile {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "theme.json".to_owned());
    let unread = |name: String| ReadThemeFile {
        name,
        body: ThemeFileBody::Unreadable,
    };
    let Ok(metadata) = std::fs::metadata(path) else {
        return unread(name);
    };
    if !metadata.is_file() {
        return unread(name);
    }
    let is_package = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("vsix"));
    let limit = if is_package {
        open_vsx_themes::MAX_PACKAGE_BYTES
    } else {
        MAX_THEME_FILE_BYTES
    };
    let size = metadata.len();
    if size > limit as u64 {
        return ReadThemeFile {
            name,
            body: ThemeFileBody::Oversized { size, limit },
        };
    }
    let Ok(file) = std::fs::File::open(path) else {
        return unread(name);
    };
    let mut buffer = Vec::new();
    if file
        .take(limit as u64 + 1)
        .read_to_end(&mut buffer)
        .is_err()
    {
        return unread(name);
    }
    if buffer.len() > limit {
        return ReadThemeFile {
            name,
            body: ThemeFileBody::Oversized {
                size: buffer.len() as u64,
                limit,
            },
        };
    }
    if is_package {
        return ReadThemeFile {
            name,
            body: ThemeFileBody::Package(open_vsx_themes::convert_local_package(buffer)),
        };
    }
    match String::from_utf8(buffer) {
        Ok(text) => ReadThemeFile {
            name,
            body: ThemeFileBody::Text(text),
        },
        Err(_) => unread(name),
    }
}

fn parse_import_text(text: &str) -> Result<ThemeDefinition, String> {
    if text.len() > MAX_THEME_FILE_BYTES {
        return Err(format!(
            "That theme file is too large. Theme files are limited to {} KB.",
            MAX_THEME_FILE_BYTES / 1024
        ));
    }
    let value = vscode_theme::parse_jsonc(text)?;
    if vscode_theme::is_vscode_theme(&value) {
        return vscode_theme::convert(&value);
    }
    match parse_theme_file(&value) {
        Ok(theme) => Ok(theme),
        Err(theme_error) => parse_environment_theme_file(&value).map_err(|_| theme_error),
    }
}

fn unread_theme_message(size: u64, limit: usize) -> String {
    format!(
        "That file is {} and was not read. The import limit is {}.",
        format_bytes(size),
        format_bytes(limit as u64)
    )
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1_024 {
        return format!("{bytes} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut value = bytes as f64 / 1_024.0;
    let mut unit = 0usize;
    loop {
        let (rounded, digits) = round_scaled(value);
        if rounded < 1_024.0 || unit + 1 == units.len() {
            return format!("{} {}", format_fixed(rounded, digits), units[unit]);
        }
        value /= 1_024.0;
        unit += 1;
    }
}

fn round_scaled(value: f64) -> (f64, usize) {
    let two = round_places(value, 2);
    if two < 10.0 {
        return (two, 2);
    }
    let one = round_places(value, 1);
    if one < 100.0 {
        return (one, 1);
    }
    (round_places(value, 0), 0)
}

fn round_places(value: f64, digits: i32) -> f64 {
    let factor = 10_f64.powi(digits);
    (value * factor).round() / factor
}

fn format_fixed(value: f64, digits: usize) -> String {
    format!("{value:.digits$}")
}

fn versioned_copy(
    mut theme: ThemeDefinition,
    installed_ids: &BTreeSet<String>,
    pending: &[ThemeDefinition],
) -> Result<ThemeDefinition, String> {
    let base = theme.label.clone();
    for copy in 1..100 {
        let label = if copy == 1 {
            format!("{base} copy")
        } else {
            format!("{base} copy {copy}")
        };
        let id = theme_id_from_name(&label);
        let taken = installed_ids.contains(&id) || pending.iter().any(|theme| theme.id == id);
        if !taken {
            theme.label = label;
            theme.id = id;
            return Ok(theme);
        }
    }
    Err(format!("Too many copies of \"{base}\"."))
}

pub(crate) enum ThemeExport {
    Saved(String),
    Copied(String),
    Failed(String),
    Cancelled,
}

/// Opens the native save panel for the versioned theme file. Platforms that cannot open one
/// report [`ThemeExport::Copied`] so the caller can keep the clipboard export.
pub(crate) fn export_theme(
    theme: &ThemeDefinition,
    cx: &mut App,
) -> impl std::future::Future<Output = ThemeExport> + use<> {
    // `use<>` stops Rust 2024 from capturing `theme` on this future, which has to be `'static`.
    let contents = serialize_theme_file(theme);
    let filename = format!("{}.json", theme.id);
    let directory = theme_export_directory();
    let picked = cx.prompt_for_new_path(&directory, Some(&filename));
    let executor = cx.background_executor().clone();
    async move {
        match picked.await {
            Ok(Ok(Some(path))) => {
                executor
                    .spawn(async move {
                        match std::fs::write(&path, &contents) {
                            Ok(()) => ThemeExport::Saved(exported_file_name(&path, &filename)),
                            Err(error) => ThemeExport::Failed(error.to_string()),
                        }
                    })
                    .await
            }
            Ok(Err(_)) => ThemeExport::Copied(contents),
            Ok(Ok(None)) | Err(_) => ThemeExport::Cancelled,
        }
    }
}

fn theme_export_directory() -> std::path::PathBuf {
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .ok()
        .filter(|home| !home.is_empty())
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_dir());
    if let Some(home) = home {
        let downloads = home.join("Downloads");
        if downloads.is_dir() {
            return downloads;
        }
        return home;
    }
    std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir())
}

fn exported_file_name(path: &std::path::Path, fallback: &str) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}
