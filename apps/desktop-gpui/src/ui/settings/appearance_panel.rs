//! The Appearance tab, minus typography: the color scheme tiles and theme cards of
//! `ThemeLibrary` (ThemeSettings.tsx:640-860) and the Interface section of
//! `AppearanceSettingsPanel` (AppearanceSettingsPanel.tsx:164-486). Contrast, glass and
//! animation choices are saved for their future runtime consumers.

use super::appearance_themes::{orb_palette, wireframe_with};
use super::components::{
    Change, HoverHandler, KeyHandler, Menu, PickHandler, SelectTrigger, disclosure, group,
    outline_button, popup_shell, reset_button, row, section, select_menu, slider, switch,
};
use super::devices_panel::widgets::{Variant, button as dialog_button, dialog_of};
use super::sidebar_layout_drag::{DropTarget, Geometry as SidebarGeometry, RowDrag};
use super::sidebar_row_preview::SidebarRowPreview;
use super::theme_dialogs::{
    ThemeEditor, ThemeEditorSeed, ThemeExport, ThemeImportAction, ThemeImportDialog, export_theme,
};
use super::tokens::Tokens;
use super::*;
use crate::settings_appearance::{
    AppearanceSettings, CONTRAST, ChatWidth, ColorMode, EffortDisplay, EnvironmentIdentification,
    GLASS, HtmlPreviewWidth, PANEL_MS, Slide, Stage, THREAD_ITEMS, ThemeChoice, ThemeId,
    block_for_item,
};
use crate::settings_themes::{ThemeAppearance, ThemeDefinition, ThemeLibrary};
use crate::sidebar_row_layout::{
    Form as RowForm, ItemId as RowItem, Layout as RowLayout, Line as RowLine, Token as RowToken,
};
use gpui::{
    BoxShadow, ClipboardItem, Entity, FocusHandle, KeyDownEvent, MouseButton, canvas, point,
    relative,
};
use std::cell::RefCell;
use std::rc::Rc;

fn menu_order_button(
    id: String,
    icon: gpui_kit_assets::IconName,
    label: &'static str,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = Tokens::of(cx);
    let element_id = gpui::ElementId::from(id.clone());
    div()
        .id(element_id)
        .debug_selector(move || id.clone())
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.))
        .rounded(px(4.))
        .text_color(theme.muted_foreground)
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(theme.muted).text_color(theme.foreground))
                .tooltip(tooltip(label))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    on_click(event, window, cx);
                })
        })
        .when(!enabled, |button| button.opacity(0.35))
        .child(Icon::new(icon).size(px(12.)))
}

fn row_item_icon(id: RowItem) -> gpui_kit_assets::IconName {
    use gpui_kit_assets::IconName;
    match id {
        RowItem::Title => IconName::Type,
        RowItem::ProjectIcon => IconName::SquareDashed,
        RowItem::ProjectName => IconName::Folder,
        RowItem::Environment => IconName::Laptop,
        RowItem::Branch => IconName::GitBranch,
        RowItem::Terminals => IconName::Terminal,
        RowItem::PullRequest => IconName::GitPullRequest,
        RowItem::Issues => IconName::Ticket,
        RowItem::Agents => IconName::Cpu,
        RowItem::Subagents => IconName::Bot,
        RowItem::Time => IconName::Clock,
        RowItem::Spacer => IconName::GripVertical,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Width,
    HtmlWidth,
    Details,
    Effort,
    Environment,
}

impl Choice {
    const ALL: [Self; 5] = [
        Self::Width,
        Self::HtmlWidth,
        Self::Details,
        Self::Effort,
        Self::Environment,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Width => "settings-chat-width",
            Self::HtmlWidth => "settings-html-preview-width",
            Self::Details => "settings-thread-details",
            Self::Effort => "settings-effort-display",
            Self::Environment => "settings-environment-identification",
        }
    }

    fn slot(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }

    fn labels(self) -> Vec<String> {
        match self {
            Self::Width => ChatWidth::ALL.iter().map(|v| tr(v.menu_label())).collect(),
            Self::HtmlWidth => HtmlPreviewWidth::ALL
                .iter()
                .map(|v| tr(v.menu_label()))
                .collect(),
            Self::Details => THREAD_ITEMS.iter().map(|item| tr(item.label)).collect(),
            Self::Effort => EffortDisplay::ALL
                .iter()
                .map(|v| tr(v.menu_label()))
                .collect(),
            Self::Environment => EnvironmentIdentification::options(Stage::current())
                .iter()
                .map(|(_, label)| tr(label))
                .collect(),
        }
    }

    fn selected(self, settings: &AppearanceSettings) -> usize {
        let index = match self {
            Self::Width => ChatWidth::ALL
                .iter()
                .position(|v| *v == settings.chat_width),
            Self::HtmlWidth => HtmlPreviewWidth::ALL
                .iter()
                .position(|v| *v == settings.html_preview_width),
            Self::Effort => EffortDisplay::ALL
                .iter()
                .position(|v| *v == settings.effort_display),
            Self::Environment => Some(settings.environment_identification.index(Stage::current())),
            Self::Details => None,
        };
        index.unwrap_or(0)
    }

    fn value_label(self, settings: &AppearanceSettings) -> String {
        match self {
            Self::Width => tr(settings.chat_width.label()),
            Self::HtmlWidth => tr(settings.html_preview_width.label()),
            Self::Effort => tr(settings.effort_display.label()),
            Self::Environment => tr(settings
                .environment_identification
                .label_for(Stage::current())),
            Self::Details => enabled_count(settings.items_on(), THREAD_ITEMS.len()),
        }
    }

    fn apply(self, settings: &mut AppearanceSettings, index: usize) {
        match self {
            Self::Width => settings.chat_width = ChatWidth::ALL[index],
            Self::HtmlWidth => settings.html_preview_width = HtmlPreviewWidth::ALL[index],
            Self::Effort => settings.effort_display = EffortDisplay::ALL[index],
            Self::Environment => {
                settings.environment_identification =
                    EnvironmentIdentification::options(Stage::current())[index].0
            }
            Self::Details => {}
        }
    }
}

struct SlideSpec {
    id: &'static str,
    range: Slide,
    value: u32,
    badge: String,
    badge_width: f32,
    write: fn(&mut AppearanceSettings, u32),
}

enum ThemeDialog {
    Editor(Entity<ThemeEditor>),
    Import(Entity<ThemeImportDialog>),
}

pub struct AppearancePanel {
    settings: AppearanceSettings,
    theme: ThemeChoice,
    system_mode: gpui_component::ThemeMode,
    custom_themes: ThemeLibrary,
    environment_themes: Vec<ThemeDefinition>,
    theme_dialog: Option<ThemeDialog>,
    remove_theme: Option<ThemeDefinition>,
    export_notice: Option<String>,
    menu: Option<(Choice, usize)>,
    triggers: [FocusHandle; 5],
    advanced_open: bool,
    preview_open: bool,
    customize_open: bool,
    row_preview: Entity<SidebarRowPreview>,
    sidebar_drag: Option<(String, Option<DropTarget>)>,
    sidebar_geometry: Rc<RefCell<SidebarGeometry>>,
    persist_changes: bool,
    wide: bool,
    content_width: f32,
    scale: u32,
}

impl AppearancePanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            settings: AppearanceSettings::load(),
            theme: ThemeChoice::load(),
            system_mode: cx.window_appearance().into(),
            custom_themes: ThemeLibrary::load(),
            environment_themes: Vec::new(),
            theme_dialog: None,
            remove_theme: None,
            export_notice: None,
            menu: None,
            triggers: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            advanced_open: false,
            preview_open: true,
            customize_open: false,
            row_preview: cx.new(|_| SidebarRowPreview::new()),
            sidebar_drag: None,
            sidebar_geometry: Rc::new(RefCell::new(SidebarGeometry::default())),
            persist_changes: true,
            wide: true,
            content_width: 896.,
            scale: 2,
        }
    }

    pub fn new_in_window(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut panel = Self::new(cx);
        panel.system_mode = window.appearance().into();
        panel.apply_theme(cx);
        cx.observe_window_appearance(window, |panel, window, cx| {
            panel.system_mode = window.appearance().into();
            panel.apply_theme(cx);
            cx.notify();
        })
        .detach();
        panel
    }

    pub fn set_environment_themes(&mut self, themes: Vec<ThemeDefinition>, cx: &mut Context<Self>) {
        if self.environment_themes != themes {
            self.environment_themes = themes;
            self.apply_theme(cx);
            cx.notify();
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.settings = AppearanceSettings::load();
        self.theme = ThemeChoice::load();
        self.custom_themes = ThemeLibrary::load();
        self.apply_theme(cx);
        self.theme_dialog = None;
        self.remove_theme = None;
        self.export_notice = None;
        self.menu = None;
        self.customize_open = false;
        cx.notify();
    }

    pub fn set_layout(&mut self, wide: bool, content_width: f32, cx: &mut Context<Self>) {
        if self.wide != wide || self.content_width != content_width {
            self.wide = wide;
            self.content_width = content_width;
            cx.notify();
        }
    }

    pub fn open_advanced(&mut self, cx: &mut Context<Self>) {
        self.advanced_open = true;
        cx.notify();
    }

    pub fn restore_defaults(&mut self, cx: &mut Context<Self>) {
        self.update(|settings| *settings = AppearanceSettings::default(), cx);
        self.update_theme(|theme| *theme = ThemeChoice::default(), cx);
    }

    pub fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.remove_theme.take().is_some() {
            cx.notify();
            return true;
        }
        if self.theme_dialog.take().is_some() {
            cx.notify();
            return true;
        }
        if self.customize_open {
            self.customize_open = false;
            cx.notify();
            return true;
        }
        let Some((choice, _)) = self.menu.take() else {
            return false;
        };
        window.focus(&self.triggers[choice.slot()], cx);
        cx.notify();
        true
    }

    fn open_menu(&mut self, choice: Choice, cx: &mut Context<Self>) {
        self.menu = Some((choice, choice.selected(&self.settings)));
        cx.notify();
    }

    fn pick(&mut self, choice: Choice, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.update(|settings| choice.apply(settings, index), cx);
        self.close_menu(window, cx);
    }

    fn toggle_item(&mut self, index: usize, cx: &mut Context<Self>) {
        let items = self.settings.ordered_items();
        let Some(item) = items.get(index).copied() else {
            return;
        };
        self.update(
            |settings| settings.set_item(item, !settings.item_on(item)),
            cx,
        );
    }

    fn update(&mut self, change: impl FnOnce(&mut AppearanceSettings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        if self.persist_changes {
            self.settings.save();
        }
        cx.notify();
    }

    fn open_customize(&mut self, cx: &mut Context<Self>) {
        self.customize_open = true;
        self.sidebar_drag = None;
        cx.notify();
    }

    fn move_sidebar_token(
        &mut self,
        key: String,
        line: RowLine,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let layout = self
            .settings
            .sidebar_row_layout
            .move_token(&key, line, index);
        self.update(|settings| settings.sidebar_row_layout = layout, cx);
    }

    fn sidebar_drag_to(&mut self, key: &str, target: Option<DropTarget>, cx: &mut Context<Self>) {
        if self
            .sidebar_drag
            .as_ref()
            .is_some_and(|(current, current_target)| current == key && *current_target == target)
        {
            return;
        }
        self.sidebar_drag = Some((key.to_owned(), target));
        let Some(target) = target else {
            cx.notify();
            return;
        };
        self.move_sidebar_token(key.to_owned(), target.line, target.index, cx);
    }

    fn set_sidebar_form(&mut self, key: String, form: RowForm, cx: &mut Context<Self>) {
        let layout = self.settings.sidebar_row_layout.set_form(&key, form);
        self.update(|settings| settings.sidebar_row_layout = layout, cx);
    }

    fn add_sidebar_spacer(&mut self, cx: &mut Context<Self>) {
        let (layout, _) = self
            .settings
            .sidebar_row_layout
            .insert_spacer(RowLine::Bottom, usize::MAX);
        self.update(|settings| settings.sidebar_row_layout = layout, cx);
    }

    fn keep_sidebar_lines(&mut self, kept: bool, cx: &mut Context<Self>) {
        let layout = self.settings.sidebar_row_layout.set_kept(kept);
        self.update(|settings| settings.sidebar_row_layout = layout, cx);
    }

    fn update_theme(&mut self, change: impl FnOnce(&mut ThemeChoice), cx: &mut Context<Self>) {
        change(&mut self.theme);
        if self.persist_changes {
            self.theme.save();
        }
        self.apply_theme(cx);
        cx.notify();
    }

    fn apply_theme(&self, cx: &mut Context<Self>) {
        use gpui_component::ThemeMode;
        let mode = match self.theme.mode {
            ColorMode::System => self.system_mode,
            ColorMode::Light => ThemeMode::Light,
            ColorMode::Dark => ThemeMode::Dark,
        };
        let (appearance, id) = if mode.is_dark() {
            (ThemeAppearance::Dark, self.theme.dark_id())
        } else {
            (ThemeAppearance::Light, self.theme.light_id())
        };
        let theme = (id != ThemeId::Default.wire())
            .then(|| self.resolve_theme(id))
            .flatten();
        crate::theme_runtime::Palette::apply(
            mode,
            theme
                .as_ref()
                .and_then(|theme| theme.colors_for(appearance)),
            cx,
        );
    }

    fn close_theme_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.theme_dialog = None;
        cx.notify();
    }

    fn resolve_theme(&self, id: &str) -> Option<ThemeDefinition> {
        if let Some(builtin) = ThemeId::from_wire(id) {
            return Some(ThemeDefinition::builtin(builtin));
        }
        self.custom_themes.find(id).cloned().or_else(|| {
            self.environment_themes
                .iter()
                .find(|theme| theme.id == id)
                .cloned()
        })
    }

    fn open_theme_editor(
        &mut self,
        seed: ThemeEditorSeed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let save = cx.entity();
        let cancel = cx.entity();
        let on_save = Rc::new(
            move |theme, editing_id, window: &mut Window, cx: &mut App| {
                save.update(cx, |this, cx| {
                    this.save_custom_theme(theme, editing_id, window, cx)
                })
            },
        );
        let on_cancel = Rc::new(move |window: &mut Window, cx: &mut App| {
            cancel.update(cx, |this, cx| this.close_theme_dialog(window, cx))
        });
        let editor = cx.new(|cx| ThemeEditor::new(seed, on_save, on_cancel, window, cx));
        self.theme_dialog = Some(ThemeDialog::Editor(editor));
        self.export_notice = None;
        cx.notify();
    }

    fn open_create_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let appearance = if Tokens::of(cx).dark {
            ThemeAppearance::Dark
        } else {
            ThemeAppearance::Light
        };
        let active = match appearance {
            ThemeAppearance::Light => self.theme.light_id(),
            ThemeAppearance::Dark => self.theme.dark_id(),
        };
        let seed = self.resolve_theme(active);
        self.open_theme_editor(
            ThemeEditorSeed {
                editing: None,
                seed,
                seed_name: None,
                initial_appearance: appearance,
            },
            window,
            cx,
        );
    }

    fn open_duplicate_theme(
        &mut self,
        theme: ThemeDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let seed_name = self.custom_themes.unique_copy_label(&theme.label);
        let appearance = theme.appearance;
        self.open_theme_editor(
            ThemeEditorSeed {
                editing: None,
                seed: Some(theme),
                seed_name: Some(seed_name),
                initial_appearance: appearance,
            },
            window,
            cx,
        );
    }

    fn open_edit_theme(
        &mut self,
        theme: ThemeDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let appearance = theme.appearance;
        self.open_theme_editor(
            ThemeEditorSeed {
                editing: Some(theme),
                seed: None,
                seed_name: None,
                initial_appearance: appearance,
            },
            window,
            cx,
        );
    }

    fn open_import_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let installed_collections = self
            .custom_themes
            .themes
            .iter()
            .filter_map(|theme| {
                theme
                    .collection
                    .as_ref()
                    .map(|collection| collection.id.clone())
            })
            .collect();
        let installed_ids = self
            .custom_themes
            .themes
            .iter()
            .map(|theme| theme.id.clone())
            .collect();
        let import = cx.entity();
        let cancel = cx.entity();
        let on_import = Rc::new(
            move |themes: Vec<ThemeDefinition>,
                  action,
                  close: bool,
                  window: &mut Window,
                  cx: &mut App| {
                import.update(cx, |this, cx| {
                    this.import_themes(themes, action, close, window, cx)
                })
            },
        );
        let on_cancel = Rc::new(move |window: &mut Window, cx: &mut App| {
            cancel.update(cx, |this, cx| this.close_theme_dialog(window, cx))
        });
        let dialog = cx.new(|cx| {
            ThemeImportDialog::new(
                installed_collections,
                installed_ids,
                on_import,
                on_cancel,
                window,
                cx,
            )
        });
        self.theme_dialog = Some(ThemeDialog::Import(dialog));
        self.export_notice = None;
        cx.notify();
    }

    fn save_custom_theme(
        &mut self,
        theme: ThemeDefinition,
        editing_id: Option<String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let saved = match editing_id {
            Some(old_id) => self.custom_themes.replace(&old_id, theme)?,
            None => self.custom_themes.install(theme)?,
        };
        if self.persist_changes {
            self.custom_themes.save();
        }
        self.select_custom_theme(&saved, cx);
        self.theme_dialog = None;
        self.export_notice = Some(format!("{} saved.", saved.label));
        cx.notify();
        Ok(())
    }

    fn import_themes(
        &mut self,
        themes: Vec<ThemeDefinition>,
        action: ThemeImportAction,
        close: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if themes.is_empty() {
            return Ok(());
        }
        let mut library = self.custom_themes.clone();
        let mut removed = Vec::new();
        if let ThemeImportAction::ReplaceCollection(id) = &action {
            removed = library
                .themes
                .iter()
                .filter(|theme| {
                    theme
                        .collection
                        .as_ref()
                        .is_some_and(|collection| &collection.id == id)
                })
                .map(|theme| theme.id.clone())
                .collect::<Vec<_>>();
            library.remove(&removed);
        }
        let updating = matches!(&action, ThemeImportAction::Update) || !removed.is_empty();
        let mut saved = Vec::with_capacity(themes.len());
        for theme in themes {
            saved.push(match action {
                ThemeImportAction::Install | ThemeImportAction::ReplaceCollection(_) => {
                    library.install(theme)?
                }
                ThemeImportAction::Update => library.update(theme)?,
            });
        }
        removed.retain(|id| !library.contains(id));
        self.custom_themes = library;
        if self.persist_changes {
            self.custom_themes.save();
        }
        let verb = if updating { "updated" } else { "added" };
        let notice = if saved.len() == 1 {
            format!("{} {verb}.", saved[0].label)
        } else {
            format!("{} themes {verb}.", saved.len())
        };
        if matches!(&action, ThemeImportAction::ReplaceCollection(_)) {
            self.update_theme(
                |choice| {
                    if removed.iter().any(|id| id == choice.light_id()) {
                        choice.pick_half(ThemeId::Default, false);
                    }
                    if removed.iter().any(|id| id == choice.dark_id()) {
                        choice.pick_half(ThemeId::Default, true);
                    }
                },
                cx,
            );
        } else if let Some(theme) = saved.last() {
            self.select_custom_theme(theme, cx);
        }
        self.export_notice = Some(notice);
        if close {
            self.theme_dialog = None;
        }
        cx.notify();
        Ok(())
    }

    fn select_custom_theme(&mut self, theme: &ThemeDefinition, cx: &mut Context<Self>) {
        let modes = theme.modes();
        let id = theme.id.clone();
        self.update_theme(
            |choice| match modes.as_slice() {
                [ThemeAppearance::Light] => choice.pick_id(&id, Some(false)),
                [ThemeAppearance::Dark] => choice.pick_id(&id, Some(true)),
                _ => choice.pick_id(&id, None),
            },
            cx,
        );
    }

    fn request_remove_theme(&mut self, theme: ThemeDefinition, cx: &mut Context<Self>) {
        self.remove_theme = Some(theme);
        self.export_notice = None;
        cx.notify();
    }

    fn confirm_remove_theme(&mut self, cx: &mut Context<Self>) {
        let Some(theme) = self.remove_theme.take() else {
            return;
        };
        if !self.custom_themes.writable {
            self.export_notice =
                Some("The theme library could not be read; nothing was removed.".into());
            cx.notify();
            return;
        }
        let id = theme.id.clone();
        self.custom_themes.remove(&[id.clone()]);
        if self.persist_changes {
            self.custom_themes.save();
        }
        self.update_theme(
            |choice| {
                if choice.light_id() == id {
                    choice.light = ThemeId::Default;
                    choice.light_custom = None;
                }
                if choice.dark_id() == id {
                    choice.dark = ThemeId::Default;
                    choice.dark_custom = None;
                }
            },
            cx,
        );
        self.export_notice = Some(format!("{} removed.", theme.label));
        cx.notify();
    }

    fn export_custom_theme(
        &mut self,
        theme: ThemeDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = theme.id.clone();
        let pending = export_theme(&theme, cx);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = pending.await;
            this.update(cx, |this, cx| {
                this.export_notice = match outcome {
                    ThemeExport::Saved(name) => Some(format!("{name} saved.")),
                    ThemeExport::Copied(contents) => {
                        cx.write_clipboard(
                            gpui::ClipboardKind::Standard,
                            ClipboardItem::new_string(contents),
                        );
                        Some(format!("{id}.json copied to the clipboard."))
                    }
                    ThemeExport::Failed(message) => {
                        Some(format!("Could not save the theme file: {message}"))
                    }
                    ThemeExport::Cancelled => return,
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((choice, highlighted)) = self.menu else {
            return;
        };
        let count = match choice {
            Choice::Details => self.settings.ordered_items().len(),
            _ => choice.labels().len(),
        };
        match event.keystroke.key.as_str() {
            "down" => self.menu = Some((choice, (highlighted + 1) % count)),
            "up" => self.menu = Some((choice, (highlighted + count - 1) % count)),
            "home" => self.menu = Some((choice, 0)),
            "end" => self.menu = Some((choice, count - 1)),
            "enter" | "space" if choice == Choice::Details => self.toggle_item(highlighted, cx),
            "enter" | "space" => self.pick(choice, highlighted, window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn reset(
        &self,
        id: &'static str,
        changed: bool,
        restore: fn(&mut AppearanceSettings, &AppearanceSettings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = cx.entity();
        changed.then(|| {
            reset_button(
                id,
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.update(|s| restore(s, &AppearanceSettings::default()), cx)
                    })
                },
                window,
                cx,
            )
        })
    }

    fn flag(
        &self,
        id: &'static str,
        checked: bool,
        toggle: fn(&mut AppearanceSettings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        switch(
            id,
            checked,
            Rc::new(move |_, cx| view.update(cx, |this, cx| this.update(toggle, cx))),
            window,
            cx,
        )
    }

    /// `min-w-12 rounded-md bg-muted px-2 py-1` mono value readout beside a slider.
    fn badge(text: String, min_width: f32, cx: &App) -> gpui::Div {
        let theme = Tokens::of(cx);
        div()
            .min_w(px(min_width))
            .flex_shrink_0()
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(theme.muted)
            .text_center()
            .font_family(cx.theme().mono_font_family.clone())
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.foreground)
            .child(text)
    }

    fn slide(&self, spec: SlideSpec, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let SlideSpec {
            id,
            range,
            value,
            badge,
            badge_width,
            write,
        } = spec;
        let view = cx.entity();
        let change: Change = Rc::new(move |value, _, cx| {
            view.update(cx, |this, cx| this.update(|s| write(s, value), cx))
        });
        h_flex()
            .w_full()
            .items_center()
            .gap(px(12.))
            .child(Self::badge(badge, badge_width, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(slider(id, range, value, change, window, cx)),
            )
    }

    fn trigger(&self, choice: Choice, cx: &mut Context<Self>) -> SelectTrigger {
        let view = cx.entity();
        let on_key: KeyHandler = Rc::new(move |event, _, cx| {
            if matches!(
                event.keystroke.key.as_str(),
                "enter" | "space" | "down" | "up"
            ) {
                cx.stop_propagation();
                view.update(cx, |this, cx| this.open_menu(choice, cx));
            }
        });
        SelectTrigger::new(
            choice.id(),
            choice.value_label(&self.settings),
            160.,
            self.triggers[choice.slot()].clone(),
            on_key,
        )
        .debug_id(choice.id())
    }

    fn popover(&self, choice: Choice, cx: &mut Context<Self>) -> Popover {
        let view = cx.entity();
        let open = matches!(self.menu, Some((open, _)) if open == choice);
        Popover::new(("settings-appearance-select", choice.slot()))
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change(move |opened, window, cx| {
                view.update(cx, |this, cx| {
                    if *opened {
                        this.open_menu(choice, cx);
                    } else if this.menu.is_some_and(|(current, _)| current == choice) {
                        this.close_menu(window, cx);
                    }
                })
            })
    }

    fn select(&self, choice: Choice, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let labels = choice.labels();
        let selected = choice.selected(&self.settings);
        let highlighted = match self.menu {
            Some((open, index)) if open == choice => index,
            _ => usize::MAX,
        };
        let on_pick: PickHandler = {
            let view = view.clone();
            Rc::new(move |index, window, cx| {
                view.update(cx, |this, cx| this.pick(choice, index, window, cx))
            })
        };
        let on_hover: HoverHandler = Rc::new(move |index, cx| {
            view.update(cx, |this, cx| {
                if this.menu.is_some_and(|(_, current)| current != index) {
                    this.menu = Some((choice, index));
                    cx.notify();
                }
            })
        });
        self.popover(choice, cx)
            .trigger(self.trigger(choice, cx))
            .content(move |_, _, cx| {
                select_menu(
                    &Menu {
                        icons: Vec::new(),
                        headings: Vec::new(),
                        descriptions: Vec::new(),
                        id: choice.id(),
                        labels: labels.iter().map(|l| l.to_string().into()).collect(),
                        selected,
                        highlighted,
                        width: 160.,
                        on_pick: on_pick.clone(),
                        on_hover: on_hover.clone(),
                    },
                    cx,
                )
            })
            .into_any_element()
    }

    /// `ThreadDetailsItemsMenu`: one checkbox row per card item; the menu stays open while
    /// items are toggled.
    fn details(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let highlighted = match self.menu {
            Some((Choice::Details, index)) => index,
            _ => usize::MAX,
        };
        let items = self.settings.ordered_items();
        let on: Vec<bool> = items
            .iter()
            .map(|item| self.settings.item_on(item))
            .collect();
        let order = self.settings.thread_order.clone();
        self.popover(Choice::Details, cx)
            .trigger(self.trigger(Choice::Details, cx))
            .content(move |_, _, cx| {
                let theme = Tokens::of(cx);
                let mut menu = popup_shell(264., cx).child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr("Show in thread details")),
                );
                for (index, item) in items.iter().copied().enumerate() {
                    let block = block_for_item(item.key);
                    let block_index = order.iter().position(|id| id == block).unwrap_or(0);
                    let first_in_block = items
                        .iter()
                        .position(|candidate| block_for_item(candidate.key) == block)
                        == Some(index);
                    let (toggle, hover) = (view.clone(), view.clone());
                    menu = menu.child(
                        h_flex()
                            .id(("settings-thread-item", index))
                            .debug_selector(|| format!("settings-thread-item-{index}"))
                            .min_h(px(28.))
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded(px(4.))
                            .text_sm()
                            .text_color(theme.foreground)
                            .cursor_pointer()
                            .when(highlighted == index, |row| row.bg(theme.accent))
                            .on_hover(move |entered, _, cx| {
                                if *entered {
                                    hover.update(cx, |this, cx| {
                                        if this.menu.is_some_and(|(_, current)| current != index) {
                                            this.menu = Some((Choice::Details, index));
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                            .on_click(move |_, _, cx| {
                                toggle.update(cx, |this, cx| this.toggle_item(index, cx))
                            })
                            .child(div().size(px(14.)).flex_shrink_0().when(on[index], |slot| {
                                slot.child(Icon::new(Icons::Check).size(px(14.)))
                            }))
                            .child(div().flex_1().min_w_0().child(item.label))
                            .when(first_in_block, |row| {
                                let up = view.clone();
                                let down = view.clone();
                                row.child(menu_order_button(
                                    format!("settings-thread-item-up-{index}"),
                                    Icons::ArrowUp,
                                    "Move section up",
                                    block_index > 0,
                                    move |_, _, cx| {
                                        up.update(cx, |this, cx| {
                                            this.update(|settings| settings.move_item(item, -1), cx)
                                        })
                                    },
                                    cx,
                                ))
                                .child(menu_order_button(
                                    format!("settings-thread-item-down-{index}"),
                                    Icons::ArrowDown,
                                    "Move section down",
                                    block_index + 1 < order.len(),
                                    move |_, _, cx| {
                                        down.update(cx, |this, cx| {
                                            this.update(|settings| settings.move_item(item, 1), cx)
                                        })
                                    },
                                    cx,
                                ))
                            }),
                    );
                }
                let reset = view.clone();
                menu.child(div().h(px(1.)).mx_2().my_1().bg(theme.border))
                    .child(
                        h_flex()
                            .id("settings-thread-details-reset")
                            .debug_selector(|| "settings-thread-details-reset".to_owned())
                            .min_h(px(28.))
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded(px(4.))
                            .text_sm()
                            .text_color(theme.foreground)
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.accent))
                            .on_click(move |_, _, cx| {
                                reset.update(cx, |this, cx| {
                                    this.update(|settings| settings.reset_items(), cx)
                                })
                            })
                            .child(Icon::new(Icons::RotateCcw).size(px(14.)))
                            .child(tr("Reset to default")),
                    )
            })
            .into_any_element()
    }

    fn customize_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        outline_button("settings-sidebar-row-customize", cx)
            .debug_selector(|| "settings-sidebar-row-customize".to_owned())
            .child(tr("Customize"))
            .on_click(move |_, _, cx| view.update(cx, |this, cx| this.open_customize(cx)))
            .into_any_element()
    }

    fn sidebar_token_row(
        &self,
        line: RowLine,
        index: usize,
        token: &RowToken,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let key = token.key.clone();
        let view = cx.entity();
        let forms = token.id.forms();
        let form = (!forms.is_empty()).then(|| {
            let current = token.form.unwrap_or(forms[0]);
            let next = forms
                [(forms.iter().position(|form| *form == current).unwrap_or(0) + 1) % forms.len()];
            let view = view.clone();
            let key = key.clone();
            let debug_key = key.clone();
            dialog_button(
                format!("sidebar-row-form-{key}"),
                Variant::Outline,
                true,
                cx,
            )
            .debug_selector(move || format!("sidebar-row-form-{debug_key}"))
            .child(tr(current.label()))
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.set_sidebar_form(key.clone(), next, cx))
            })
        });
        let move_button = |id: String,
                           icon: gpui_kit_assets::IconName,
                           tip: String,
                           target: Option<(RowLine, usize)>,
                           cx: &App| {
            let enabled = target.is_some();
            let view = view.clone();
            let key = key.clone();
            dialog_button(id.clone(), Variant::Ghost, enabled, cx)
                .debug_selector(move || id.clone())
                .tooltip(tooltip(tip))
                .child(Icon::new(icon).size(px(12.)))
                .when(enabled, |button| {
                    button.on_click(move |_, _, cx| {
                        if let Some((line, index)) = target {
                            view.update(cx, |this, cx| {
                                this.move_sidebar_token(key.clone(), line, index, cx)
                            });
                        }
                    })
                })
        };
        let previous = line.previous().map(|line| (line, usize::MAX));
        let next = line
            .next()
            .filter(|next| !(*next == RowLine::Hidden && token.id == RowItem::Title));
        let drag = RowDrag {
            key: key.clone(),
            item: token.id,
            label: tr(token.id.label()),
        };
        let drag_payload = drag.clone();
        let drag_key = key.clone();
        let drag_view = view.clone();
        let grip = div()
            .id(format!("sidebar-row-drag-{key}"))
            .debug_selector({
                let id = format!("sidebar-row-drag-{key}");
                move || id.clone()
            })
            .flex_shrink_0()
            .cursor_pointer()
            .text_color(theme.muted_foreground.opacity(0.5))
            .child(Icon::new(Icons::GripVertical).size(px(12.)))
            .on_drag(drag, move |_, _, _, cx| {
                let payload = drag_payload.clone();
                let key = drag_key.clone();
                drag_view.update(cx, |this, cx| {
                    this.sidebar_drag = Some((key, None));
                    cx.notify();
                });
                cx.new(|_| payload)
            });
        let geometry = self.sidebar_geometry.clone();
        let geometry_key = token.key.clone();
        let dragging = self
            .sidebar_drag
            .as_ref()
            .is_some_and(|(key, _)| key == &token.key);
        h_flex()
            .relative()
            .w_full()
            .items_center()
            .gap_2()
            .min_h(px(28.))
            .px_2()
            .rounded(px(6.))
            .bg(theme.muted.opacity(0.45))
            .when(dragging, |row| row.opacity(0.45))
            .child(grip)
            .child(
                Icon::new(row_item_icon(token.id))
                    .size(px(14.))
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(theme.foreground)
                    .truncate()
                    .child(tr(token.id.label())),
            )
            .children(form)
            .child(move_button(
                format!("sidebar-row-earlier-{}", token.key),
                Icons::ChevronUp,
                tr("Move earlier in line"),
                if index > 0 {
                    Some((line, index - 1))
                } else {
                    None
                },
                cx,
            ))
            .child(move_button(
                format!("sidebar-row-later-{}", token.key),
                Icons::ChevronDown,
                tr("Move later in line"),
                (index + 1 < self.settings.sidebar_row_layout.line(line).len())
                    .then_some((line, index + 1)),
                cx,
            ))
            .child(move_button(
                format!("sidebar-row-up-{}", token.key),
                Icons::ArrowUp,
                tr("Move to previous line"),
                previous,
                cx,
            ))
            .child(move_button(
                format!("sidebar-row-down-{}", token.key),
                Icons::ArrowDown,
                tr("Move to next line"),
                next.map(|line| (line, usize::MAX)),
                cx,
            ))
            .child(
                canvas(
                    move |bounds, _, _| {
                        geometry
                            .borrow_mut()
                            .token(geometry_key.clone(), line, bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }

    fn sidebar_lane(&self, line: RowLine, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let tokens = self.settings.sidebar_row_layout.line(line);
        let geometry = self.sidebar_geometry.clone();
        let drag_geometry = self.sidebar_geometry.clone();
        let drag_view = cx.entity();
        let drop_target = self
            .sidebar_drag
            .as_ref()
            .and_then(|(_, target)| *target)
            .filter(|target| target.line == line);
        let rows = tokens
            .iter()
            .enumerate()
            .map(|(index, token)| self.sidebar_token_row(line, index, token, cx))
            .collect::<Vec<_>>();
        v_flex()
            .relative()
            .gap_1()
            .when(drop_target.is_some(), |lane| {
                lane.bg(theme.accent.opacity(0.22))
            })
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr(line.label())),
            )
            .children(rows)
            .when(tokens.is_empty(), |lane| {
                lane.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(if line == RowLine::Hidden {
                            tr("Move an item here to hide it.")
                        } else {
                            tr("Empty line")
                        }),
                )
            })
            .child(
                canvas(
                    move |bounds, _, _| geometry.borrow_mut().lane(line, bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .on_drag_move(move |event: &gpui::DragMoveEvent<RowDrag>, _, cx| {
                let drag = event.drag(cx);
                let key = drag.key.clone();
                let item = drag.item;
                let target =
                    drag_geometry
                        .borrow()
                        .target_at(&key, Some(item), event.event.position);
                drag_view.update(cx, |this, cx| this.sidebar_drag_to(&key, target, cx));
            })
            .into_any_element()
    }

    fn sidebar_height_choice(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let fixed = self.settings.sidebar_row_layout.keep_middle;
        let fit = {
            let view = cx.entity();
            dialog_button("sidebar-row-height-fit", Variant::Outline, true, cx)
                .debug_selector(|| "sidebar-row-height-fit".to_owned())
                .child(tr("Fit each thread"))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.keep_sidebar_lines(false, cx))
                })
        };
        let same = {
            let view = cx.entity();
            dialog_button("sidebar-row-height-same", Variant::Outline, true, cx)
                .debug_selector(|| "sidebar-row-height-same".to_owned())
                .child(tr("Same height"))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.keep_sidebar_lines(true, cx))
                })
        };
        v_flex()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr("Row height")),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(fit.when(!fixed, |button| button.border_color(theme.ring)))
                    .child(same.when(fixed, |button| button.border_color(theme.ring))),
            )
            .into_any_element()
    }

    /// The theme, import, remove and Customize dialogs, mounted above the Settings route by
    /// `SettingsDialog`.
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(theme) = self.remove_theme.clone() {
            let confirm = cx.entity();
            let cancel = cx.entity();
            let spec = ConfirmSpec::titled(
                "settings-theme-remove-dialog",
                format!("Remove \"{}\"?", theme.label),
                "You can bring it back anytime by importing its JSON file.",
            )
            .destructive()
            .confirm_label(tr("Remove theme"));
            return Some(confirm_dialog(
                spec,
                move |_, cx| confirm.update(cx, |this, cx| this.confirm_remove_theme(cx)),
                move |_, cx| {
                    cancel.update(cx, |this, cx| {
                        this.remove_theme = None;
                        cx.notify();
                    })
                },
                window,
                cx,
            ));
        }
        if let Some(dialog) = &self.theme_dialog {
            return Some(match dialog {
                ThemeDialog::Editor(editor) => {
                    editor.update(cx, |editor, cx| editor.dialog(window, cx))
                }
                ThemeDialog::Import(import) => {
                    import.update(cx, |import, cx| import.dialog(window, cx))
                }
            });
        }
        if !self.customize_open {
            return None;
        }
        let reset = cx.entity();
        let done = cx.entity();
        let dismiss = cx.entity();
        let reset_button = dialog_button(
            "sidebar-row-reset",
            Variant::Outline,
            !self.settings.sidebar_row_layout.is_default(),
            cx,
        )
        .debug_selector(|| "sidebar-row-reset".to_owned())
        .child(tr("Reset"))
        .on_click(move |_, _, cx| {
            reset.update(cx, |this, cx| {
                this.update(
                    |settings| settings.sidebar_row_layout = RowLayout::default(),
                    cx,
                )
            })
        });
        let done_button = dialog_button("sidebar-row-done", Variant::Primary, true, cx)
            .debug_selector(|| "sidebar-row-done".to_owned())
            .child(tr("Done"))
            .on_click(move |_, _, cx| {
                done.update(cx, |this, cx| {
                    this.customize_open = false;
                    cx.notify();
                })
            });
        let add_spacer = {
            let view = cx.entity();
            dialog_button("sidebar-row-add-spacer", Variant::Outline, true, cx)
                .debug_selector(|| "sidebar-row-add-spacer".to_owned())
                .child(Icon::new(Icons::Plus).size(px(12.)))
                .child(tr("Spacer"))
                .on_click(move |_, _, cx| view.update(cx, |this, cx| this.add_sidebar_spacer(cx)))
        };
        self.sidebar_geometry.borrow_mut().clear();
        let lanes = v_flex()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(tr("Layout · drag items to move them")),
                    )
                    .child(add_spacer),
            )
            .child(self.sidebar_lane(RowLine::Top, cx))
            .child(self.sidebar_lane(RowLine::Middle, cx))
            .child(self.sidebar_lane(RowLine::Bottom, cx))
            .child(self.sidebar_lane(RowLine::Hidden, cx));
        let layout = self.settings.sidebar_row_layout.clone();
        let preview = self
            .row_preview
            .update(cx, |preview, cx| preview.element(&layout, cx));
        let drop_view = cx.entity();
        let body = v_flex()
            .w_full()
            .gap_4()
            .on_drop(move |_: &RowDrag, _, cx| {
                drop_view.update(cx, |this, cx| {
                    this.sidebar_drag = None;
                    cx.notify();
                });
            })
            .child(preview)
            .child(lanes)
            .child(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(tr("A thread's status, such as Working or Done, shows in place of its time. With the time hidden, the status stays at the end of the top line.")),
            )
            .child(self.sidebar_height_choice(cx))
            .into_any_element();
        Some(dialog_of(
            "sidebar-row-layout-dialog",
            760.,
            tr("Sidebar thread rows"),
            tr("Choose what each thread row shows, and where."),
            vec![body],
            vec![
                reset_button.into_any_element(),
                done_button.into_any_element(),
            ],
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.customize_open = false;
                    cx.notify();
                })
            },
            cx,
        ))
    }

    /// `PanelAnimationsPreview`: replay by click; the panels snap, as nothing animates here yet.
    fn preview(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let _ = window;
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let open = self.preview_open;
        let line = |width: f32, alpha: f32| {
            div()
                .h(px(2.))
                .w(relative(width))
                .rounded_full()
                .bg(theme.muted_foreground.opacity(alpha))
        };
        h_flex()
            .id("settings-panel-animations-preview")
            .h(px(40.))
            .w_full()
            .overflow_hidden()
            .p_1()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.preview_open = !this.preview_open;
                    cx.notify();
                })
            })
            .child(
                div()
                    .h_full()
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .bg(theme.sidebar)
                    .w(px(if open { 16. } else { 0. })),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .px_1()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .pt_1()
                            .child(line(1., 0.25))
                            .child(line(0.8, 0.2))
                            .child(line(0.6, 0.15)),
                    )
                    .when(open, |column| {
                        column.child(
                            h_flex()
                                .h(px(8.))
                                .flex_shrink_0()
                                .items_center()
                                .px_2()
                                .border_t_1()
                                .border_color(theme.border.opacity(0.7))
                                .bg(theme.foreground.opacity(0.05))
                                .child(
                                    div()
                                        .h(px(1.))
                                        .w(relative(0.67))
                                        .bg(theme.muted_foreground.opacity(0.25)),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .h_full()
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .bg(theme.muted)
                    .w(px(if open { 20. } else { 0. })),
            )
            .into_any_element()
    }

    fn mode_tiles(&self, cx: &mut Context<Self>) -> gpui::Div {
        let theme = Tokens::of(cx);
        h_flex()
            .w_full()
            .gap_3()
            .children(ColorMode::ALL.iter().enumerate().map(|(index, &mode)| {
                let active = self.theme.mode == mode;
                let view = cx.entity();
                let tile = v_flex()
                    .id(("settings-color-mode", index))
                    .debug_selector(move || format!("settings-color-mode-{}", mode.wire()))
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .p_2()
                    .rounded(px(12.))
                    .border_1()
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.update_theme(|t| t.mode = mode, cx))
                    });
                let tile = if active {
                    let ring = BoxShadow {
                        color: theme.ring,
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: px(2.),
                        inset: true,
                    };
                    tile.border_color(gpui::transparent_black())
                        .bg(theme.accent.opacity(0.3))
                        .shadow(vec![ring])
                } else {
                    let hover = theme.accent.opacity(0.1);
                    tile.border_color(theme.border.opacity(0.7))
                        .bg(theme.card.opacity(0.6))
                        .hover(move |style| style.bg(hover))
                };
                tile.child(wireframe_with(
                    mode,
                    &self.theme,
                    |id| self.resolve_theme(id),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if active {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        })
                        .child(mode.label()),
                )
            }))
    }

    fn orb_button(
        &self,
        index: usize,
        theme_definition: &ThemeDefinition,
        dark: bool,
        picked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let id = theme_definition.id.clone();
        let tip = if dark {
            "Use for dark mode only"
        } else {
            "Use for light mode only"
        };
        div()
            .id(("settings-theme-orb", index * 2 + dark as usize))
            .relative()
            .size(px(68.))
            .flex_shrink_0()
            .p(px(6.))
            .rounded_full()
            .cursor_pointer()
            .tooltip(tooltip(tip))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                view.update(cx, |this, cx| {
                    this.update_theme(|t| t.pick_id(&id, Some(dark)), cx)
                })
            })
            .child(orb_palette(
                theme_definition.orb(if dark {
                    ThemeAppearance::Dark
                } else {
                    ThemeAppearance::Light
                }),
                dark,
                self.scale,
                cx,
            ))
            .when(picked, |button| {
                button
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded_full()
                            .border_2()
                            .border_color(theme.ring),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom(px(2.))
                            .right(px(2.))
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(theme.border.opacity(0.7))
                            .bg(theme.background)
                            .text_color(theme.foreground)
                            .child(
                                Icon::new(if dark { Icons::Moon } else { Icons::Sun })
                                    .size(px(12.)),
                            ),
                    )
            })
            .into_any_element()
    }

    fn theme_action(
        &self,
        id: String,
        icon: Icons,
        label: &'static str,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = Tokens::of(cx);
        let hover = theme.accent.opacity(0.3);
        div()
            .id(id.clone())
            .debug_selector(move || id.clone())
            .size(px(24.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .text_color(theme.muted_foreground)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .tooltip(tooltip(label))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                on_click(window, cx);
            })
            .child(Icon::new(icon).size(px(14.)))
    }

    fn theme_card(
        &self,
        index: usize,
        definition: ThemeDefinition,
        custom: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let (light, dark) = self.theme.picked_id(&definition.id);
        let active = light || dark;
        let modes = definition.modes();
        let hover = theme.accent.opacity(0.1);
        let ring = BoxShadow {
            color: theme.ring,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: true,
        };
        let card_id = definition.id.clone();
        let click_id = definition.id.clone();
        let click_modes = modes.clone();
        let card_view = view.clone();
        let card = v_flex()
            .id(format!("settings-theme-card-{card_id}"))
            .debug_selector(move || format!("settings-theme-card-{card_id}"))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .rounded(px(12.))
            .border_1()
            .border_color(theme.border.opacity(0.7))
            .cursor_pointer()
            .tooltip(tooltip(match modes.as_slice() {
                [ThemeAppearance::Light] => "Use for light mode only",
                [ThemeAppearance::Dark] => "Use for dark mode only",
                _ => "Use for both light and dark",
            }))
            .on_click(move |_, _, cx| {
                card_view.update(cx, |this, cx| {
                    let half = match click_modes.as_slice() {
                        [ThemeAppearance::Light] => Some(false),
                        [ThemeAppearance::Dark] => Some(true),
                        _ => None,
                    };
                    this.update_theme(|t| t.pick_id(&click_id, half), cx)
                })
            });
        let card = if active {
            card.bg(theme.accent.opacity(0.3)).shadow(vec![ring])
        } else {
            card.bg(theme.card.opacity(0.6))
                .hover(move |style| style.bg(hover))
        };
        let mut orbs = h_flex()
            .min_h(px(64.))
            .items_center()
            .justify_center()
            .gap(px(10.))
            .px_3()
            .pt_3();
        if modes.contains(&ThemeAppearance::Light) {
            orbs = orbs.child(self.orb_button(index, &definition, false, light, cx));
        }
        if modes.contains(&ThemeAppearance::Dark) {
            orbs = orbs.child(self.orb_button(index, &definition, true, dark, cx));
        }
        let mut actions = h_flex().items_center().gap_1();
        let duplicate = definition.clone();
        let duplicate_view = view.clone();
        actions = actions.child(self.theme_action(
            format!("settings-theme-duplicate-{}", definition.id),
            Icons::Copy,
            "Duplicate theme",
            move |window, cx| {
                duplicate_view.update(cx, |this, cx| {
                    this.open_duplicate_theme(duplicate.clone(), window, cx)
                })
            },
            cx,
        ));
        if custom {
            let edit = definition.clone();
            let export = definition.clone();
            let remove = definition.clone();
            let edit_view = view.clone();
            let export_view = view.clone();
            let remove_view = view;
            actions = actions
                .child(self.theme_action(
                    format!("settings-theme-edit-{}", definition.id),
                    Icons::PenLine,
                    "Edit theme",
                    move |window, cx| {
                        edit_view.update(cx, |this, cx| {
                            this.open_edit_theme(edit.clone(), window, cx)
                        })
                    },
                    cx,
                ))
                .child(self.theme_action(
                    format!("settings-theme-export-{}", definition.id),
                    Icons::Upload,
                    "Export theme file",
                    move |window, cx| {
                        export_view.update(cx, |this, cx| {
                            this.export_custom_theme(export.clone(), window, cx)
                        })
                    },
                    cx,
                ))
                .child(self.theme_action(
                    format!("settings-theme-remove-{}", definition.id),
                    Icons::Trash,
                    "Remove theme",
                    move |_, cx| {
                        remove_view
                            .update(cx, |this, cx| this.request_remove_theme(remove.clone(), cx))
                    },
                    cx,
                ));
        }
        card.child(orbs).child(
            h_flex()
                .items_center()
                .gap_2()
                .px_3()
                .pb_3()
                .pt_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(definition.label.clone()),
                )
                .child(actions),
        )
    }

    /// `repeat(auto-fit, minmax(min(100%, 16rem), 1fr))` with `gap-2`.
    fn theme_grid(&self, cards: Vec<(ThemeDefinition, bool)>, cx: &mut Context<Self>) -> gpui::Div {
        let inner = self.content_width.min(896.) - 48.;
        let columns = (((inner + 8.) / 264.).floor() as usize).max(1);
        let mut grid = v_flex().w_full().gap_2();
        for (chunk, cards) in cards.chunks(columns).enumerate() {
            let mut line = h_flex().w_full().items_start().gap_2();
            for (offset, (definition, custom)) in cards.iter().enumerate() {
                line = line.child(self.theme_card(
                    chunk * columns + offset,
                    definition.clone(),
                    *custom,
                    cx,
                ));
            }
            for _ in cards.len()..columns {
                line = line.child(div().flex_1().min_w_0());
            }
            grid = grid.child(line);
        }
        grid
    }

    fn theme_group(
        &self,
        title: &'static str,
        cards: Vec<(ThemeDefinition, bool)>,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if cards.is_empty() {
            return None;
        }
        let theme = Tokens::of(cx);
        Some(
            v_flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .px_4()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(title),
                )
                .child(self.theme_grid(cards, cx)),
        )
    }

    fn themes(&self, cx: &mut Context<Self>) -> gpui::Div {
        let theme = Tokens::of(cx);
        let heading = |text: &'static str| {
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(text)
        };
        let create_view = cx.entity();
        let create = outline_button("settings-create-theme", cx)
            .debug_selector(|| "settings-create-theme".to_owned())
            .child(
                Icon::new(Icons::Paintbrush)
                    .size(px(14.))
                    .text_color(theme.muted_foreground),
            )
            .child(tr("Create theme"))
            .on_click(move |_, window, cx| {
                create_view.update(cx, |this, cx| this.open_create_theme(window, cx))
            });
        let add_view = cx.entity();
        let add = outline_button("settings-add-theme", cx)
            .debug_selector(|| "settings-add-theme".to_owned())
            .child(
                Icon::new(Icons::Plus)
                    .size(px(14.))
                    .text_color(theme.muted_foreground),
            )
            .child(tr("Add theme"))
            .on_click(move |_, window, cx| {
                add_view.update(cx, |this, cx| this.open_import_themes(window, cx))
            });
        let builtins = ThemeId::ALL
            .iter()
            .take(1)
            .map(|id| (ThemeDefinition::builtin(*id), false))
            .collect();
        let maintainers = ThemeId::ALL
            .iter()
            .skip(1)
            .map(|id| (ThemeDefinition::builtin(*id), false))
            .collect();
        let environment = self
            .environment_themes
            .iter()
            .filter(|theme| !self.custom_themes.contains(&theme.id))
            .cloned()
            .map(|theme| (theme, false))
            .collect();
        let custom = self
            .custom_themes
            .themes
            .iter()
            .cloned()
            .map(|theme| (theme, true))
            .collect();
        let mut groups = v_flex().w_full().gap_4();
        if let Some(group) = self.theme_group("Built-in", builtins, cx) {
            groups = groups.child(group);
        }
        if let Some(group) = self.theme_group("Maintainer", maintainers, cx) {
            groups = groups.child(group);
        }
        if let Some(group) = self.theme_group("Environment", environment, cx) {
            groups = groups.child(group);
        }
        if let Some(group) = self.theme_group("Custom", custom, cx) {
            groups = groups.child(group);
        }
        v_flex()
            .w_full()
            .gap_3()
            .child(
                h_flex()
                    .min_h(px(28.))
                    .items_center()
                    .px_4()
                    .child(heading("Color scheme")),
            )
            .child(self.mode_tiles(cx))
            .child(
                h_flex()
                    .min_h(px(32.))
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_4()
                    .pt_5()
                    .child(heading("Themes"))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(create)
                            .child(add),
                    ),
            )
            .when_some(self.export_notice.clone(), |this, notice| {
                this.child(
                    div()
                        .px_4()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(notice),
                )
            })
            .child(groups)
    }
}

impl Render for AppearancePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scale = window.scale_factor().ceil().clamp(1., 4.) as u32;
        let s = self.settings.clone();
        let d = AppearanceSettings::default();
        let stage = Stage::current();
        let wide = self.wide;
        let view = cx.entity();
        let rows = |items: Vec<gpui::Div>| -> Vec<AnyElement> {
            items
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        };

        let contrast = self.slide(
            SlideSpec {
                id: "settings-appearance-contrast",
                range: CONTRAST,
                value: s.contrast,
                badge: format!("{}%", s.contrast),
                badge_width: 48.,
                write: |s, v| s.contrast = v,
            },
            window,
            cx,
        );
        let glass = self.slide(
            SlideSpec {
                id: "settings-appearance-glass",
                range: GLASS,
                value: s.glass_opacity,
                badge: format!("{}%", s.glass_opacity),
                badge_width: 48.,
                write: |s, v| s.glass_opacity = v,
            },
            window,
            cx,
        );
        let animation = self.slide(
            SlideSpec {
                id: "settings-panel-animation-duration",
                range: PANEL_MS,
                value: s.panel_animation_ms,
                badge: format!("{} ms", s.panel_animation_ms),
                badge_width: 64.,
                write: |s, v| s.panel_animation_ms = v,
            },
            window,
            cx,
        );
        let animation_control = if wide {
            h_flex()
                .items_center()
                .gap(px(16.))
                .child(div().w(px(112.)).child(self.preview(window, cx)))
                .child(div().w(px(208.)).child(animation))
        } else {
            h_flex()
                .w_full()
                .items_center()
                .gap_3()
                .child(div().w(px(80.)).child(self.preview(window, cx)))
                .child(div().flex_1().min_w_0().child(animation))
        };

        let advanced = vec![
            row(
                tr("Panel animations"),
                tr("Set how fast panels open and close."),
                self.reset(
                    "settings-reset-panel-animations",
                    s.panel_animation_ms != d.panel_animation_ms,
                    |s, d| s.panel_animation_ms = d.panel_animation_ms,
                    window,
                    cx,
                ),
                animation_control.into_any_element(),
                wide,
                cx,
            ),
            row(
                tr("Environment identification"),
                tr(EnvironmentIdentification::description(stage)),
                self.reset(
                    "settings-reset-environment-identification",
                    s.environment_identification != d.environment_identification,
                    |s, d| s.environment_identification = d.environment_identification,
                    window,
                    cx,
                ),
                self.select(Choice::Environment, cx),
                wide,
                cx,
            ),
            row(
                tr("Composer context"),
                tr("Keep branch and worktree controls below the composer after a thread starts."),
                self.reset(
                    "settings-reset-composer-context",
                    s.composer_context != d.composer_context,
                    |s, d| s.composer_context = d.composer_context,
                    window,
                    cx,
                ),
                self.flag(
                    "settings-composer-context",
                    s.composer_context,
                    |s| s.composer_context = !s.composer_context,
                    window,
                    cx,
                ),
                wide,
                cx,
            ),
        ];
        let toggle_advanced = Rc::new(move |_: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| {
                this.advanced_open = !this.advanced_open;
                cx.notify();
            })
        });
        let advanced = disclosure(
            "settings-appearance-advanced",
            self.advanced_open,
            toggle_advanced,
            advanced
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect(),
            window,
            cx,
        );

        let slider_width = |control: gpui::Div| control.w(px(208.)).into_any_element();
        let interface = group(
            {
                let mut items = rows(vec![
                    row(
                        tr("Contrast"),
                        tr("Adjust the contrast of colors and borders across the interface."),
                        self.reset(
                            "settings-reset-contrast",
                            s.contrast != d.contrast,
                            |s, d| s.contrast = d.contrast,
                            window,
                            cx,
                        ),
                        if wide {
                            slider_width(contrast)
                        } else {
                            contrast.into_any_element()
                        },
                        wide,
                        cx,
                    ),
                    row(
                        tr("Glass opacity"),
                        tr("Higher values make menus, dialogs, and the composer more solid."),
                        self.reset(
                            "settings-reset-glass-opacity",
                            s.glass_opacity != d.glass_opacity,
                            |s, d| s.glass_opacity = d.glass_opacity,
                            window,
                            cx,
                        ),
                        if wide {
                            slider_width(glass)
                        } else {
                            glass.into_any_element()
                        },
                        wide,
                        cx,
                    ),
                    row(
                        tr("Chat width"),
                        tr("Set how wide messages and the composer can grow on large screens."),
                        self.reset(
                            "settings-reset-chat-width",
                            s.chat_width != d.chat_width,
                            |s, d| s.chat_width = d.chat_width,
                            window,
                            cx,
                        ),
                        self.select(Choice::Width, cx),
                        wide,
                        cx,
                    ),
                    row(
                        tr("HTML preview width"),
                        tr(
                            "Let HTML previews in a chat grow wider than its messages, which stay centered.",
                        ),
                        self.reset(
                            "settings-reset-html-preview-width",
                            s.html_preview_width != d.html_preview_width,
                            |s, d| s.html_preview_width = d.html_preview_width,
                            window,
                            cx,
                        ),
                        self.select(Choice::HtmlWidth, cx),
                        wide,
                        cx,
                    ),
                    row(
                        tr("Thread details"),
                        tr(
                            "Choose what the thread details card shows. You can also right-click the card.",
                        ),
                        self.reset(
                            "settings-reset-thread-details",
                            s.items_changed(),
                            |s, _| s.reset_items(),
                            window,
                            cx,
                        ),
                        self.details(cx),
                        wide,
                        cx,
                    ),
                    row(
                        tr("Sidebar thread rows"),
                        tr("Choose what sidebar thread cards show, and where."),
                        self.reset(
                            "settings-reset-sidebar-row-layout",
                            !s.sidebar_row_layout.is_default(),
                            |s, _| s.sidebar_row_layout = RowLayout::default(),
                            window,
                            cx,
                        ),
                        self.customize_control(cx),
                        wide,
                        cx,
                    ),
                    row(
                        tr("Effort display"),
                        tr(
                            "Show reasoning effort in the composer as its name, such as High, or as bars.",
                        ),
                        self.reset(
                            "settings-reset-effort-display",
                            s.effort_display != d.effort_display,
                            |s, d| s.effort_display = d.effort_display,
                            window,
                            cx,
                        ),
                        self.select(Choice::Effort, cx),
                        wide,
                        cx,
                    ),
                    row(
                        tr("Render math"),
                        tr(
                            "Typeset LaTeX math, such as $x^2$ or \\[x^2\\], in messages and Markdown previews. The composer keeps TeX source editable.",
                        ),
                        self.reset(
                            "settings-reset-math-rendering",
                            s.math_rendering != d.math_rendering,
                            |s, d| s.math_rendering = d.math_rendering,
                            window,
                            cx,
                        ),
                        self.flag(
                            "settings-math-rendering",
                            s.math_rendering,
                            |s| s.math_rendering = !s.math_rendering,
                            window,
                            cx,
                        ),
                        wide,
                        cx,
                    ),
                ]);
                items.push(advanced);
                items
            },
            cx,
        );
        v_flex()
            .w_full()
            .gap_8()
            .on_key_down(cx.listener(|this, event, window, cx| this.key_down(event, window, cx)))
            .child(self.themes(cx))
            .child(section(tr("Interface"), interface))
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{click, draw};
    use super::*;

    struct Host {
        panel: Entity<AppearancePanel>,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div()
                .relative()
                .size_full()
                .child(self.panel.clone())
                .children(overlay)
        }
    }

    fn host(cx: &mut gpui::TestAppContext) -> (Entity<AppearancePanel>, gpui::VisualTestContext) {
        cx.update(gpui_component::init);
        let (host, mut cx) = cx.add_window_view(|_, cx| fixture(cx));
        cx.update(|window, _| {
            window.resize(gpui::size(px(1200.), px(1600.)));
        });
        let panel = cx.update(|_, cx| host.read(cx).panel.clone());
        (panel, cx)
    }

    fn fixture(cx: &mut App) -> Host {
        use gpui::AppContext as _;

        let panel = cx.new(|cx| {
            let mut panel = AppearancePanel::new(cx);
            panel.settings = AppearanceSettings::default();
            panel.theme = ThemeChoice::default();
            panel.custom_themes = ThemeLibrary::default();
            panel.environment_themes.clear();
            panel.theme_dialog = None;
            panel.remove_theme = None;
            panel.persist_changes = false;
            panel
        });
        Host { panel }
    }

    fn synthetic_theme(id: &str, label: &str) -> ThemeDefinition {
        let mut colors = crate::settings_themes::default_colors(ThemeAppearance::Light);
        colors.insert("canvas".into(), "#faf7f5".into());
        colors.insert("accent".into(), "#8b2c5a".into());
        let mut dark = crate::settings_themes::default_colors(ThemeAppearance::Dark);
        dark.insert("canvas".into(), "#161016".into());
        dark.insert("accent".into(), "#e78fb3".into());
        ThemeDefinition {
            id: id.into(),
            label: label.into(),
            appearance: ThemeAppearance::Light,
            colors,
            variants: std::collections::BTreeMap::from([(ThemeAppearance::Dark, dark)]),
            syntax: None,
            collection: None,
            managed: false,
            css: None,
        }
    }

    fn synthetic_library() -> ThemeLibrary {
        let mut library = ThemeLibrary::default();
        library
            .install(synthetic_theme("rosewood", "Rosewood"))
            .unwrap();
        library
    }

    fn editor_entity(panel: &Entity<AppearancePanel>, cx: &gpui::App) -> Entity<ThemeEditor> {
        match panel.read(cx).theme_dialog.as_ref() {
            Some(ThemeDialog::Editor(editor)) => editor.clone(),
            _ => panic!("theme editor is open"),
        }
    }

    fn import_dialog(panel: &Entity<AppearancePanel>, cx: &gpui::App) -> Entity<ThemeImportDialog> {
        match panel.read(cx).theme_dialog.as_ref() {
            Some(ThemeDialog::Import(dialog)) => dialog.clone(),
            _ => panic!("theme import dialog is open"),
        }
    }

    #[gpui::test]
    fn custom_theme_cards_duplicate_and_save_a_copy(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) = host(cx);
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.custom_themes = synthetic_library()));
        click(cx, "settings-theme-duplicate-rosewood");
        let editor = cx.update(|_, cx| editor_entity(&panel, cx));
        assert_eq!(
            cx.update(|_, cx| editor.read(cx).name.read(cx).value().to_string()),
            "Rosewood copy"
        );
        click(cx, "settings-theme-editor-save");
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert!(panel.custom_themes.contains("rosewood"));
            assert!(panel.custom_themes.contains("rosewood-copy"));
            assert!(panel.theme_dialog.is_none());
        });
    }

    #[gpui::test]
    fn custom_theme_editor_renames_and_recolors_the_native_theme(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) = host(cx);
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.custom_themes = synthetic_library()));
        click(cx, "settings-theme-edit-rosewood");
        let editor = cx.update(|_, cx| editor_entity(&panel, cx));
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor
                    .name
                    .update(cx, |name, cx| name.set_value("Rosewood Night", window, cx));
                let canvas = editor.inputs["canvas"].clone();
                canvas.update(cx, |canvas, cx| canvas.set_value("#101014", window, cx));
            });
        });
        click(cx, "settings-theme-editor-save");
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert!(!panel.custom_themes.contains("rosewood"));
            let theme = panel.custom_themes.find("rosewood-night").unwrap();
            assert_eq!(theme.label, "Rosewood Night");
            assert_eq!(
                theme.colors["canvas"],
                crate::settings_themes::canonical_theme_color("#101014").unwrap()
            );
            assert_eq!(panel.theme.light_id(), "rosewood-night");
            assert_eq!(panel.theme.dark_id(), "rosewood-night");
        });
    }

    #[gpui::test]
    fn import_dialog_installs_valid_json_and_reports_invalid_input(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) = host(cx);
        for (id, contents) in [
            (
                "imported",
                r##"{"version":1,"name":"Imported","appearance":"light","colors":{"canvas":"#fafafa"}}"##,
            ),
            (
                "cedar-night",
                r##"{"name":"cedar-night","type":"dark","colors":{"editor.background":"#172838",},}"##,
            ),
        ] {
            click(cx, "settings-add-theme");
            let dialog = cx.update(|_, cx| import_dialog(&panel, cx));
            cx.update(|window, cx| {
                dialog.update(cx, |dialog, cx| {
                    dialog
                        .json
                        .update(cx, |json, cx| json.set_value(contents, window, cx));
                });
            });
            click(cx, "settings-theme-import-add");
            cx.update(|_, cx| {
                let panel = panel.read(cx);
                assert!(panel.custom_themes.contains(id));
                assert!(panel.theme_dialog.is_none());
            });
        }

        click(cx, "settings-add-theme");
        let dialog = cx.update(|_, cx| import_dialog(&panel, cx));
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog
                    .json
                    .update(cx, |json, cx| json.set_value("{ not json", window, cx));
            });
        });
        click(cx, "settings-theme-import-add");
        cx.update(|_, cx| {
            let dialog = import_dialog(&panel, cx);
            assert!(dialog.read(cx).error.is_some());
        });
    }

    struct ThemeFiles {
        dir: std::path::PathBuf,
    }

    impl ThemeFiles {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "t3-theme-import-{label}-{}",
                crate::settings_voice::uuid()
            ));
            std::fs::create_dir(&dir).expect("theme import temp dir");
            Self { dir }
        }

        fn write(&self, name: &str, bytes: &[u8]) -> std::path::PathBuf {
            let path = self.dir.join(name);
            std::fs::write(&path, bytes).expect("write theme file");
            path
        }

        fn sparse(&self, name: &str, len: u64) -> std::path::PathBuf {
            let path = self.dir.join(name);
            let file = std::fs::File::create(&path).expect("create theme file");
            file.set_len(len).expect("size theme file");
            path
        }
    }

    impl Drop for ThemeFiles {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn choose_theme_files(cx: &mut gpui::VisualTestContext, paths: Vec<std::path::PathBuf>) {
        click(cx, "settings-theme-import-files");
        assert!(cx.platform().did_prompt_for_paths());
        cx.platform().simulate_path_prompt_response(move |options| {
            assert!(options.files);
            assert!(options.multiple);
            assert!(!options.directories);
            Some(paths)
        });
        cx.run_until_parked();
    }

    fn theme_json(name: &str) -> String {
        format!(
            r##"{{"version":1,"name":"{name}","appearance":"light","colors":{{"canvas":"#fafafa"}}}}"##
        )
    }

    #[gpui::test]
    fn import_dialog_loads_a_chosen_theme_file_and_installs_it(cx: &mut gpui::TestAppContext) {
        let files = ThemeFiles::new("chosen");
        let path = files.write("cedar.json", theme_json("Cedar").as_bytes());
        let (panel, ref mut cx) = host(cx);
        click(cx, "settings-add-theme");
        click(cx, "settings-theme-import-files");
        cx.platform().simulate_path_prompt_response(|_| None);
        cx.run_until_parked();
        cx.update(|_, cx| {
            let dialog = import_dialog(&panel, cx);
            assert!(dialog.read(cx).error.is_none());
            assert!(!dialog.read(cx).reading);
            assert!(panel.read(cx).theme_dialog.is_some());
        });

        choose_theme_files(cx, vec![path]);
        cx.update(|_, cx| {
            let dialog = import_dialog(&panel, cx);
            let dialog = dialog.read(cx);
            assert_eq!(dialog.file_name.as_deref(), Some("cedar.json"));
            assert_eq!(
                dialog.json.read(cx).value().to_string(),
                theme_json("Cedar")
            );
            assert!(dialog.error.is_none());
            assert!(!dialog.reading);
        });
        click(cx, "settings-theme-import-add");
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert!(panel.custom_themes.contains("cedar"));
            assert!(panel.theme_dialog.is_none());
        });
    }

    #[gpui::test]
    fn import_dialog_installs_a_vscode_package_via_file_picker(cx: &mut gpui::TestAppContext) {
        let files = ThemeFiles::new("vsix");
        let path = files.write(
            "cedar.vsix",
            &crate::open_vsx_themes::tests::synthetic_package(),
        );
        let (panel, ref mut cx) = host(cx);
        click(cx, "settings-add-theme");
        choose_theme_files(cx, vec![path]);
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            let [theme] = panel.custom_themes.themes.as_slice() else {
                panic!("expected one paired theme from the local VSIX");
            };
            assert_eq!(theme.label, "Cedar");
            assert_eq!(theme.modes(), ThemeAppearance::ALL);
            assert_eq!(
                (panel.theme.light_id(), panel.theme.dark_id()),
                (theme.id.as_str(), theme.id.as_str())
            );
            assert!(panel.theme_dialog.is_none());
        });
    }

    #[gpui::test]
    fn import_dialog_installs_every_chosen_theme_file(cx: &mut gpui::TestAppContext) {
        let files = ThemeFiles::new("batch");
        let cedar = files.write("cedar.json", theme_json("Cedar").as_bytes());
        let birch = files.write("birch.json", theme_json("Birch").as_bytes());
        let (panel, ref mut cx) = host(cx);
        click(cx, "settings-add-theme");
        choose_theme_files(cx, vec![cedar, birch]);
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert!(panel.custom_themes.contains("cedar"));
            assert!(panel.custom_themes.contains("birch"));
            assert!(panel.theme_dialog.is_none());
            assert_eq!(panel.export_notice.as_deref(), Some("2 themes added."));
        });
    }

    #[gpui::test]
    fn import_dialog_refuses_an_oversized_theme_file_without_loading_it(
        cx: &mut gpui::TestAppContext,
    ) {
        let files = ThemeFiles::new("oversized");
        let path = files.sparse(
            "huge.json",
            crate::settings_themes::MAX_THEME_FILE_BYTES as u64 + 1,
        );
        let (panel, ref mut cx) = host(cx);
        click(cx, "settings-add-theme");
        choose_theme_files(cx, vec![path]);
        cx.update(|_, cx| {
            let dialog = import_dialog(&panel, cx);
            let dialog = dialog.read(cx);
            assert!(dialog.json.read(cx).value().is_empty());
            assert!(dialog.file_name.is_none());
            let error = dialog.error.as_deref().expect("oversized theme file");
            assert!(error.contains("was not read"), "{error}");
            assert!(error.contains("256 KB"), "{error}");
            assert!(panel.read(cx).theme_dialog.is_some());
            assert!(!panel.read(cx).custom_themes.contains("huge"));
        });
    }

    #[gpui::test]
    fn import_dialog_reports_an_unreadable_theme_pick(cx: &mut gpui::TestAppContext) {
        let files = ThemeFiles::new("unreadable");
        let (panel, ref mut cx) = host(cx);
        click(cx, "settings-add-theme");
        choose_theme_files(cx, vec![files.dir.clone()]);
        cx.update(|_, cx| {
            let dialog = import_dialog(&panel, cx);
            let dialog = dialog.read(cx);
            assert!(dialog.json.read(cx).value().is_empty());
            assert_eq!(
                dialog.error.as_deref(),
                Some("Could not read that file. Paste the JSON below instead.")
            );
        });
    }

    #[gpui::test]
    fn theme_cards_cover_builtin_maintainer_environment_and_custom_groups(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, ref mut cx) = host(cx);
        let published = crate::settings_themes::parse_environment_theme(&serde_json::json!({
            "id": "environment-synth",
            "name": "Environment Synth",
            "appearance": "light",
            "colors": {"canvas": "#24364a", "surfaceOverlay": "#374d64", "focus": "#f4a334"},
            "variants": {"dark": {"canvas": "#182532", "terminalForeground": "#b5eeeb"}}
        }))
        .unwrap();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.custom_themes = synthetic_library();
                panel.set_environment_themes(vec![published.clone()], cx);
            })
        });
        draw(cx);
        for selector in [
            "settings-theme-card-default",
            "settings-theme-card-t3-chat",
            "settings-theme-card-environment-synth",
            "settings-theme-card-rosewood",
        ] {
            assert!(cx.debug_bounds(selector).is_some(), "{selector} is painted");
        }

        click(cx, "settings-theme-card-environment-synth");
        click(cx, "settings-color-mode-light");
        let color = |cx: &mut gpui::VisualTestContext, role| {
            cx.update(|_, cx| {
                crate::theme_runtime::Palette::current(cx)
                    .unwrap()
                    .color(role)
            })
        };
        let near = |actual: gpui::Hsla, expected: u32| {
            let actual = actual.to_rgb();
            let expected = gpui::rgb(expected);
            assert!(
                (actual.r - expected.r).abs() < 0.005,
                "{actual:?} != {expected:?}"
            );
            assert!(
                (actual.g - expected.g).abs() < 0.005,
                "{actual:?} != {expected:?}"
            );
            assert!(
                (actual.b - expected.b).abs() < 0.005,
                "{actual:?} != {expected:?}"
            );
        };
        near(color(cx, "canvas"), 0x24364a);
        near(color(cx, "surfaceOverlay"), 0x374d64);
        click(cx, "settings-color-mode-dark");
        near(color(cx, "terminalForeground"), 0xb5eeeb);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_themes(Vec::new(), cx);
            })
        });
        let stock = color(cx, "canvas");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_environment_themes(vec![published], cx);
            })
        });
        assert_ne!(stock, color(cx, "canvas"));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.restore_defaults(cx);
                assert_eq!(panel.theme, ThemeChoice::default());
            })
        });
        draw(cx);
        let stock_appearance = cx.update(|_, cx| {
            if Tokens::of(cx).dark {
                ThemeAppearance::Dark
            } else {
                ThemeAppearance::Light
            }
        });
        let stock_canvas = crate::settings_themes::default_colors(stock_appearance);
        let [r, g, b] = crate::settings_themes::parse_css_color(&stock_canvas["canvas"]).unwrap();
        assert_eq!(color(cx, "canvas"), gpui::Rgba { r, g, b, a: 1. }.into());
    }

    #[gpui::test]
    fn custom_theme_editor_rejects_an_invalid_color(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) = host(cx);
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.custom_themes = synthetic_library()));
        click(cx, "settings-theme-edit-rosewood");
        let editor = cx.update(|_, cx| editor_entity(&panel, cx));
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                let canvas = editor.inputs["canvas"].clone();
                canvas.update(cx, |canvas, cx| canvas.set_value("not-a-color", window, cx));
            });
        });
        click(cx, "settings-theme-editor-save");
        cx.update(|_, cx| {
            let editor = editor_entity(&panel, cx);
            assert!(editor.read(cx).error.is_some());
            assert!(panel.read(cx).theme_dialog.is_some());
        });
    }

    #[gpui::test]
    fn custom_theme_export_saves_the_versioned_file(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) = host(cx);
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.custom_themes = synthetic_library()));
        let expected = cx.update(|_, cx| {
            let theme = panel
                .read(cx)
                .custom_themes
                .find("rosewood")
                .expect("rosewood")
                .clone();
            crate::settings_themes::serialize_theme_file(&theme)
        });

        click(cx, "settings-theme-export-rosewood");
        choose_export(cx, None);
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert!(panel.export_notice.is_none());
        });
        assert!(clipboard_text(cx).is_none());

        click(cx, "settings-theme-export-rosewood");
        let files = ThemeFiles::new("export");
        let saved = files.dir.join("rosewood.json");
        choose_export(cx, Some(saved.clone()));
        assert_eq!(
            std::fs::read_to_string(&saved).expect("saved theme"),
            expected
        );
        cx.update(|_, cx| {
            assert_eq!(
                panel.read(cx).export_notice.as_deref(),
                Some("rosewood.json saved.")
            );
        });
        assert!(clipboard_text(cx).is_none());

        click(cx, "settings-theme-export-rosewood");
        let missing = files.dir.join("missing").join("rosewood.json");
        choose_export(cx, Some(missing.clone()));
        assert!(!missing.exists());
        cx.update(|_, cx| {
            let notice = panel.read(cx).export_notice.clone().expect("write error");
            assert!(
                notice.starts_with("Could not save the theme file:"),
                "{notice}"
            );
        });
        assert!(clipboard_text(cx).is_none());
    }

    fn clipboard_text(cx: &mut gpui::VisualTestContext) -> Option<String> {
        cx.update(|_, cx| {
            cx.read_clipboard(gpui::ClipboardKind::Standard)
                .and_then(|item| item.text())
        })
    }

    fn choose_export(cx: &mut gpui::VisualTestContext, path: Option<std::path::PathBuf>) {
        assert!(
            cx.platform().did_prompt_for_new_path(),
            "export opens a save panel"
        );
        cx.platform().simulate_new_path_selection(move |directory| {
            assert!(
                directory.is_dir(),
                "save panel starts in an existing directory"
            );
            path
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn remove_confirmation_deletes_the_theme_and_clears_its_halves(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) = host(cx);
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.custom_themes = synthetic_library();
                panel.theme.pick_id("rosewood", None);
            })
        });
        click(cx, "settings-theme-remove-rosewood");
        click(cx, "settings-theme-remove-dialog-confirm");
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert!(!panel.custom_themes.contains("rosewood"));
            assert_eq!(panel.theme.light_id(), "default");
            assert_eq!(panel.theme.dark_id(), "default");
            assert!(panel.remove_theme.is_none());
        });
    }

    #[test]
    fn environment_options_follow_the_channel() {
        assert_eq!(
            EnvironmentIdentification::options(Stage::Dev)
                .iter()
                .map(|(_, label)| *label)
                .collect::<Vec<_>>(),
            ["Dev artwork", "Nightly artwork", "Version pill", "None"]
        );
        assert_eq!(
            EnvironmentIdentification::options(Stage::Nightly)
                .iter()
                .map(|(value, _)| *value)
                .collect::<Vec<_>>(),
            [
                EnvironmentIdentification::Artwork,
                EnvironmentIdentification::DevArtwork,
                EnvironmentIdentification::Pill,
                EnvironmentIdentification::None,
            ]
        );
        assert_eq!(
            EnvironmentIdentification::options(Stage::Latest)
                .iter()
                .map(|(value, label)| (*value, *label))
                .collect::<Vec<_>>(),
            [
                (EnvironmentIdentification::Artwork, "None"),
                (EnvironmentIdentification::NightlyArtwork, "Nightly artwork"),
                (EnvironmentIdentification::DevArtwork, "Dev artwork"),
            ]
        );
        assert_eq!(
            EnvironmentIdentification::NightlyArtwork.artwork(Stage::Latest),
            Some(crate::settings_appearance::StageArtwork::Nightly)
        );
        assert_eq!(EnvironmentIdentification::Pill.artwork(Stage::Dev), None);
        assert_eq!(
            EnvironmentIdentification::description(Stage::Dev),
            "Choose how Dev and Nightly environments are identified."
        );
        assert_eq!(
            EnvironmentIdentification::description(Stage::Latest),
            "Show Dev or Nightly artwork in the sidebar header."
        );
        let mut settings = AppearanceSettings::default();
        Choice::Environment.apply(&mut settings, 1);
        assert_eq!(
            settings.environment_identification,
            EnvironmentIdentification::options(Stage::current())[1].0
        );
    }

    #[gpui::test]
    fn html_preview_width_selects_and_resets(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) = host(cx);
        click(cx, "settings-html-preview-width");
        click(cx, "settings-html-preview-width-2");
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).settings.html_preview_width),
            HtmlPreviewWidth::Full
        );
        click(cx, "settings-reset-html-preview-width");
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).settings.html_preview_width),
            HtmlPreviewWidth::Chat
        );
        assert!(
            cx.debug_bounds("settings-reset-html-preview-width")
                .is_none()
        );
    }

    #[gpui::test]
    fn thread_details_emits_native_toggle_and_order_events(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) = host(cx);
        click(cx, "settings-thread-details");
        click(cx, "settings-thread-item-0");
        assert!(!cx.update(|_, cx| panel.read(cx).settings.item_on(&THREAD_ITEMS[0])));
        click(cx, "settings-thread-item-down-0");
        let order = cx.update(|_, cx| panel.read(cx).settings.thread_order.clone());
        assert_eq!(order[0], "openIn");
        assert_eq!(order[1], "environment");
    }

    #[gpui::test]
    fn sidebar_customize_dialog_edits_the_native_layout(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) = host(cx);
        exercise_sidebar_customize(&panel, cx, || {});
    }

    #[gpui::test]
    fn customize_preview_and_drag_edit_the_native_layout(cx: &mut gpui::TestAppContext) {
        let (panel, ref mut cx) = host(cx);
        click(cx, "settings-sidebar-row-customize");
        assert!(cx.debug_bounds("sidebar-preview-row-0").is_some());
        assert!(cx.debug_bounds("sidebar-preview-width").is_some());

        click(cx, "sidebar-preview-multiple-environments");
        assert!(cx.update(|_, cx| panel.read(cx).row_preview.read(cx).multiple_environments()));
        click(cx, "sidebar-preview-randomize");
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).row_preview.read(cx).seed()),
            1
        );

        let button = MouseButton::Left;
        let modifiers = gpui::Modifiers::default();
        let mut previous_growth: Option<f32> = None;
        for _ in 0..2 {
            let width_before = cx.update(|_, cx| panel.read(cx).row_preview.read(cx).width());
            let handle = cx
                .debug_bounds("sidebar-preview-width")
                .expect("preview resize handle")
                .center();
            cx.simulate_mouse_down(handle, button, modifiers);
            for delta in [8., 16., 24.] {
                cx.simulate_mouse_move(handle + gpui::point(px(delta), px(0.)), button, modifiers);
                draw(cx);
            }
            cx.simulate_mouse_up(handle + gpui::point(px(24.), px(0.)), button, modifiers);
            draw(cx);
            let growth =
                cx.update(|_, cx| panel.read(cx).row_preview.read(cx).width()) - width_before;
            assert!(growth > 0.);
            if let Some(previous) = previous_growth {
                assert!(
                    (growth - previous).abs() < 1.,
                    "resize must start at the current width"
                );
            }
            previous_growth = Some(growth);
        }

        let grip = cx
            .debug_bounds("sidebar-row-drag-time")
            .expect("time drag handle")
            .center();
        let target = cx
            .debug_bounds("sidebar-row-drag-agents")
            .expect("provider drag handle")
            .center();
        cx.simulate_mouse_down(grip, button, modifiers);
        for point in [grip + gpui::point(px(0.), px(8.)), target] {
            cx.simulate_mouse_move(point, button, modifiers);
            draw(cx);
        }
        cx.simulate_mouse_up(target, button, modifiers);
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).sidebar_drag.is_none()));
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .settings
                .sidebar_row_layout
                .find("time")
                .map(|(line, _, _)| line)),
            Some(RowLine::Bottom)
        );
    }

    fn exercise_sidebar_customize(
        panel: &Entity<AppearancePanel>,
        cx: &mut gpui::VisualTestContext,
        capture: impl FnOnce(),
    ) {
        click(cx, "settings-sidebar-row-customize");
        click(cx, "sidebar-row-form-environment");
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .settings
                .sidebar_row_layout
                .find("environment")
                .map(|(_, _, token)| token.form)),
            Some(Some(RowForm::Compact))
        );
        click(cx, "sidebar-row-down-time");
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .settings
                .sidebar_row_layout
                .find("time")
                .map(|(line, _, _)| line)),
            Some(RowLine::Middle)
        );
        capture();
        click(cx, "sidebar-row-reset");
        assert!(cx.update(|_, cx| panel.read(cx).settings.sidebar_row_layout.is_default()));
        click(cx, "sidebar-row-done");
        assert!(!cx.update(|_, cx| panel.read(cx).customize_open));
    }

    #[cfg(feature = "headless-screenshots")]
    #[test]
    fn captures_sidebar_customize_dialog() {
        use gpui::AppContext as _;

        let Some(output_dir) = crate::headless_screenshots::output_dir() else {
            return;
        };
        let mut harness = crate::headless_screenshots::HeadlessHarness::new(
            output_dir,
            gpui::size(gpui::px(1200.), gpui::px(1200.)),
            |_, cx| {
                let fixture = fixture(cx);
                fixture.panel.update(cx, |panel, _| {
                    panel.customize_open = true;
                });
                cx.new(|_| fixture)
            },
        );
        let (mut cx, mut capture) = harness.visual_and_capture();
        draw(&mut cx);
        assert!(cx.debug_bounds("sidebar-preview-row-0").is_some());
        assert!(cx.debug_bounds("sidebar-row-done").is_some());
        let path = capture.capture("appearance-sidebar-customize");
        println!("HEADLESS_SCREENSHOT={}", path.display());
    }

    #[cfg(feature = "headless-screenshots")]
    #[test]
    fn captures_theme_library_and_editor_with_synthetic_themes() {
        use gpui::AppContext as _;

        let Some(output_dir) = crate::headless_screenshots::output_dir() else {
            return;
        };
        let host = Rc::new(std::cell::RefCell::new(None));
        let host_in_window = host.clone();
        let mut harness = crate::headless_screenshots::HeadlessHarness::new(
            output_dir,
            gpui::size(gpui::px(1200.), gpui::px(1400.)),
            move |_, cx| {
                let fixture = fixture(cx);
                fixture.panel.update(cx, |panel, _| {
                    panel.custom_themes = synthetic_library();
                    panel.environment_themes = vec![ThemeDefinition {
                        id: "environment-synth".into(),
                        label: "Environment Synth".into(),
                        ..synthetic_theme("environment-synth", "Environment Synth")
                    }];
                });
                *host_in_window.borrow_mut() = Some(fixture.panel.clone());
                cx.new(|_| fixture)
            },
        );
        let panel = host.borrow_mut().take().expect("headless Appearance panel");
        let (mut cx, mut capture) = harness.visual_and_capture();
        let path = capture.capture("appearance-themes");
        println!("HEADLESS_SCREENSHOT={}", path.display());
        click(&mut cx, "settings-create-theme");
        let path = capture.capture("appearance-theme-editor");
        println!("HEADLESS_SCREENSHOT={}", path.display());
        let _ = panel;
    }
}
