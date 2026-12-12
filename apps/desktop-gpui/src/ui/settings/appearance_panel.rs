//! The Appearance tab, minus typography: the color scheme tiles and theme cards of
//! `ThemeLibrary` (ThemeSettings.tsx:640-860) and the Interface section of
//! `AppearanceSettingsPanel` (AppearanceSettingsPanel.tsx:164-486). Theme, contrast, glass and
//! animation choices are saved but not yet applied to the running app.

use super::appearance_themes::{orb, wireframe};
use super::components::{
    Change, HoverHandler, KeyHandler, Menu, PickHandler, SelectTrigger, disclosure, group,
    outline_button, popup_shell, reset_button, row, section, select_menu, slider, switch,
};
use super::devices_panel::widgets::{Variant, button as dialog_button, dialog_of};
use super::tokens::Tokens;
use super::*;
use crate::settings_appearance::{
    AppearanceSettings, CONTRAST, ChatWidth, ColorMode, EffortDisplay, EnvironmentIdentification,
    GLASS, PANEL_MS, Slide, Stage, THREAD_ITEMS, ThemeChoice, ThemeId, block_for_item,
};
use crate::sidebar_row_layout::{
    Form as RowForm, ItemId as RowItem, Layout as RowLayout, Line as RowLine, Token as RowToken,
};
use gpui::{BoxShadow, FocusHandle, KeyDownEvent, MouseButton, point, relative};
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
    Details,
    Effort,
    Environment,
}

impl Choice {
    const ALL: [Self; 4] = [Self::Width, Self::Details, Self::Effort, Self::Environment];

    fn id(self) -> &'static str {
        match self {
            Self::Width => "settings-chat-width",
            Self::Details => "settings-thread-details",
            Self::Effort => "settings-effort-display",
            Self::Environment => "settings-environment-identification",
        }
    }

    fn slot(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }

    fn labels(self) -> Vec<&'static str> {
        match self {
            Self::Width => ChatWidth::ALL.iter().map(|v| v.menu_label()).collect(),
            Self::Details => THREAD_ITEMS.iter().map(|item| item.label).collect(),
            Self::Effort => EffortDisplay::ALL.iter().map(|v| v.menu_label()).collect(),
            Self::Environment => EnvironmentIdentification::options(Stage::current())
                .iter()
                .map(|(_, label)| *label)
                .collect(),
        }
    }

    fn selected(self, settings: &AppearanceSettings) -> usize {
        let index = match self {
            Self::Width => ChatWidth::ALL
                .iter()
                .position(|v| *v == settings.chat_width),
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
            Self::Width => settings.chat_width.label().into(),
            Self::Effort => settings.effort_display.label().into(),
            Self::Environment => settings
                .environment_identification
                .label_for(Stage::current())
                .into(),
            Self::Details => format!("{} of {} on", settings.items_on(), THREAD_ITEMS.len()),
        }
    }

    fn apply(self, settings: &mut AppearanceSettings, index: usize) {
        match self {
            Self::Width => settings.chat_width = ChatWidth::ALL[index],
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

pub struct AppearancePanel {
    settings: AppearanceSettings,
    theme: ThemeChoice,
    menu: Option<(Choice, usize)>,
    triggers: [FocusHandle; 4],
    advanced_open: bool,
    preview_open: bool,
    customize_open: bool,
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
            menu: None,
            triggers: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            advanced_open: false,
            preview_open: true,
            customize_open: false,
            persist_changes: true,
            wide: true,
            content_width: 896.,
            scale: 2,
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.settings = AppearanceSettings::load();
        self.theme = ThemeChoice::load();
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
    }

    pub fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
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
        self.theme.save();
        cx.notify();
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
                        .child("Show in thread details"),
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
                            .child("Reset to default"),
                    )
            })
            .into_any_element()
    }

    fn customize_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        outline_button("settings-sidebar-row-customize", cx)
            .debug_selector(|| "settings-sidebar-row-customize".to_owned())
            .child("Customize")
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
            .child(current.label())
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.set_sidebar_form(key.clone(), next, cx))
            })
        });
        let move_button = |id: String,
                           icon: gpui_kit_assets::IconName,
                           tip: &'static str,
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
        h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .min_h(px(28.))
            .px_2()
            .rounded(px(6.))
            .bg(theme.muted.opacity(0.45))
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
                    .child(token.id.label()),
            )
            .children(form)
            .child(move_button(
                format!("sidebar-row-earlier-{}", token.key),
                Icons::ChevronUp,
                "Move earlier in line",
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
                "Move later in line",
                (index + 1 < self.settings.sidebar_row_layout.line(line).len())
                    .then_some((line, index + 1)),
                cx,
            ))
            .child(move_button(
                format!("sidebar-row-up-{}", token.key),
                Icons::ArrowUp,
                "Move to previous line",
                previous,
                cx,
            ))
            .child(move_button(
                format!("sidebar-row-down-{}", token.key),
                Icons::ArrowDown,
                "Move to next line",
                next.map(|line| (line, usize::MAX)),
                cx,
            ))
            .into_any_element()
    }

    fn sidebar_lane(&self, line: RowLine, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let tokens = self.settings.sidebar_row_layout.line(line);
        let rows = tokens
            .iter()
            .enumerate()
            .map(|(index, token)| self.sidebar_token_row(line, index, token, cx))
            .collect::<Vec<_>>();
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(line.label()),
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
                            "Move an item here to hide it."
                        } else {
                            "Empty line"
                        }),
                )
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
                .child("Fit each thread")
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.keep_sidebar_lines(false, cx))
                })
        };
        let same = {
            let view = cx.entity();
            dialog_button("sidebar-row-height-same", Variant::Outline, true, cx)
                .debug_selector(|| "sidebar-row-height-same".to_owned())
                .child("Same height")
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
                    .child("Row height"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(fit.when(!fixed, |button| button.border_color(theme.ring)))
                    .child(same.when(fixed, |button| button.border_color(theme.ring))),
            )
            .into_any_element()
    }

    /// The Customize dialog, mounted above the Settings route by `SettingsDialog`.
    pub fn overlay(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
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
        .child("Reset")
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
            .child("Done")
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
                .child("Spacer")
                .on_click(move |_, _, cx| view.update(cx, |this, cx| this.add_sidebar_spacer(cx)))
        };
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
                            .child("Layout · move items with the arrows"),
                    )
                    .child(add_spacer),
            )
            .child(self.sidebar_lane(RowLine::Top, cx))
            .child(self.sidebar_lane(RowLine::Middle, cx))
            .child(self.sidebar_lane(RowLine::Bottom, cx))
            .child(self.sidebar_lane(RowLine::Hidden, cx));
        let body = vec![
            lanes.into_any_element(),
            div()
                .text_xs()
                .text_color(Tokens::of(cx).muted_foreground)
                .child("A thread's status, such as Working or Done, shows in place of its time. With the time hidden, the status stays at the end of the top line.")
                .into_any_element(),
            self.sidebar_height_choice(cx),
        ];
        Some(dialog_of(
            "sidebar-row-layout-dialog",
            760.,
            "Sidebar thread rows",
            "Choose what each thread row shows, and where.",
            body,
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
                tile.child(wireframe(mode, self.theme, cx)).child(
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
        id: ThemeId,
        dark: bool,
        picked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let tip = if dark {
            "Use for dark mode only"
        } else {
            "Use for light mode only"
        };
        let ring_slot =
            (ThemeId::ALL.iter().position(|t| *t == id).unwrap_or(0) * 2) + dark as usize;
        div()
            .id(("settings-theme-orb", ring_slot))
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
                    this.update_theme(|t| t.pick_half(id, dark), cx)
                })
            })
            .child(orb(id, dark, self.scale, cx))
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

    fn theme_card(
        &self,
        index: usize,
        id: ThemeId,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let (light, dark) = self.theme.picked(id);
        let active = light || dark;
        let hover = theme.accent.opacity(0.1);
        let ring = BoxShadow {
            color: theme.ring,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: true,
        };
        let card = v_flex()
            .id(("settings-theme-card", index))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .rounded(px(12.))
            .border_1()
            .border_color(theme.border.opacity(0.7))
            .cursor_pointer()
            .tooltip(tooltip("Use for both light and dark"))
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.update_theme(|t| t.pick_both(id), cx))
            });
        let card = if active {
            card.bg(theme.accent.opacity(0.3)).shadow(vec![ring])
        } else {
            card.bg(theme.card.opacity(0.6))
                .hover(move |style| style.bg(hover))
        };
        card.child(
            h_flex()
                .min_h(px(64.))
                .items_center()
                .justify_center()
                .gap(px(10.))
                .px_3()
                .pt_3()
                .child(self.orb_button(id, false, light, cx))
                .child(self.orb_button(id, true, dark, cx)),
        )
        .child(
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
                        .child(id.label()),
                )
                .child(
                    div()
                        .id(("settings-theme-duplicate", index))
                        .size(px(24.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .text_color(theme.muted_foreground)
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover.opacity(3.)))
                        .tooltip(tooltip("Duplicate theme"))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(Icon::new(Icons::Copy).size(px(14.))),
                ),
        )
    }

    /// `repeat(auto-fit, minmax(min(100%, 16rem), 1fr))` with `gap-2`.
    fn theme_grid(&self, cx: &mut Context<Self>) -> gpui::Div {
        let inner = self.content_width.min(896.) - 48.;
        let columns = (((inner + 8.) / 264.).floor() as usize).max(1);
        let mut grid = v_flex().w_full().gap_2();
        for (chunk, ids) in ThemeId::ALL.chunks(columns).enumerate() {
            let mut line = h_flex().w_full().items_start().gap_2();
            for (offset, &id) in ids.iter().enumerate() {
                line = line.child(self.theme_card(chunk * columns + offset, id, cx));
            }
            for _ in ids.len()..columns {
                line = line.child(div().flex_1().min_w_0());
            }
            grid = grid.child(line);
        }
        grid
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
        let inert = |id: &'static str, icon: Icons, label: &'static str, cx: &App| {
            outline_button(id, cx)
                .child(
                    Icon::new(icon)
                        .size(px(14.))
                        .text_color(theme.muted_foreground),
                )
                .child(label)
        };
        let create = inert(
            "settings-create-theme",
            Icons::Paintbrush,
            "Create theme",
            cx,
        );
        let add = inert("settings-add-theme", Icons::Plus, "Add theme", cx);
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
            .child(self.theme_grid(cx))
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
                "Panel animations",
                "Set how fast panels open and close.",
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
                "Environment identification",
                EnvironmentIdentification::description(stage),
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
                "Composer context",
                "Keep branch and worktree controls below the composer after a thread starts.",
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
                        "Contrast",
                        "Adjust the contrast of colors and borders across the interface.",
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
                        "Glass opacity",
                        "Higher values make menus, dialogs, and the composer more solid.",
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
                        "Chat width",
                        "Set how wide messages and the composer can grow on large screens.",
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
                        "Thread details",
                        "Choose what the thread details card shows. You can also right-click the card.",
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
                        "Sidebar thread rows",
                        "Choose what sidebar thread cards show, and where.",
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
                        "Effort display",
                        "Show reasoning effort in the composer as its name, such as High, or as bars.",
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
                        "Render math",
                        "Typeset LaTeX math, such as $x^2$ or \\[x^2\\], in messages and Markdown previews. The composer keeps TeX source editable.",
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
            .child(section("Interface", interface))
    }
}

#[cfg(test)]
mod tests {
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

    fn host(
        cx: &mut gpui::TestAppContext,
    ) -> (Entity<AppearancePanel>, &mut gpui::VisualTestContext) {
        cx.update(gpui_component::init);
        let (host, cx) = cx.add_window_view(|_, cx| fixture(cx));
        let panel = cx.update(|_, cx| host.read(cx).panel.clone());
        (panel, cx)
    }

    fn fixture(cx: &mut App) -> Host {
        use gpui::AppContext as _;

        let panel = cx.new(|cx| {
            let mut panel = AppearancePanel::new(cx);
            panel.settings = AppearanceSettings::default();
            panel.theme = ThemeChoice::default();
            panel.persist_changes = false;
            panel
        });
        Host { panel }
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
        draw(cx);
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
    fn thread_details_emits_native_toggle_and_order_events(cx: &mut gpui::TestAppContext) {
        let (panel, cx) = host(cx);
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
        let (panel, cx) = host(cx);
        exercise_sidebar_customize(&panel, cx, || {});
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
        let host = Rc::new(std::cell::RefCell::new(None));
        let host_in_window = host.clone();
        let mut harness = crate::headless_screenshots::HeadlessHarness::new(
            output_dir,
            gpui::size(gpui::px(1200.), gpui::px(1200.)),
            move |_, cx| {
                let fixture = fixture(cx);
                *host_in_window.borrow_mut() = Some(fixture.panel.clone());
                cx.new(|_| fixture)
            },
        );
        let panel = host.borrow_mut().take().expect("headless Appearance panel");
        let (mut cx, mut capture) = harness.visual_and_capture();
        exercise_sidebar_customize(&panel, &mut cx, || {
            let path = capture.capture("appearance-sidebar-customize");
            println!("HEADLESS_SCREENSHOT={}", path.display());
        });
    }
}
