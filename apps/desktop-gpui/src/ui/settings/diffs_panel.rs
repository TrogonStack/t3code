//! The "Diffs & pull requests" tab: `DiffsSettingsPanel` (SettingsPanels.tsx:1289-1430) with
//! `DiffColorsSettingsRow` (1236-1287) and `PullRequestLinksOpenInAppSetting`
//! (IntegrationsSettings.tsx:775-802). It owns its select menu and focus handles, so the
//! General tab's state stays untouched.

use super::components::{
    HoverHandler, KeyHandler, Menu, PickHandler, SelectTrigger, group, reset_button, row, section,
    select_menu, switch,
};
use super::tokens::Tokens;
use super::*;
use crate::localization::{key_or_text, settings_text as tr};
use crate::settings_diffs::{DiffColors, DiffLayout, DiffSettings, FileState};
use gpui::{FocusHandle, KeyDownEvent, rgb};
use std::rc::Rc;

fn layout_label(layout: DiffLayout) -> String {
    match layout {
        DiffLayout::Stacked => key_or_text("cc988b75573bfe24", layout.label()),
        DiffLayout::Split => tr(layout.label()),
    }
}

fn setting_row(
    title: &'static str,
    description: &'static str,
    reset: Option<AnyElement>,
    control: AnyElement,
    wide: bool,
    cx: &App,
) -> gpui::Div {
    let title = tr(title);
    let selector = format!("diffs-row-{title}");
    row(title, tr(description), reset, control, wide, cx).debug_selector(move || selector.clone())
}

fn setting_section(title: &'static str, group: impl IntoElement) -> gpui::Div {
    let title = tr(title);
    let selector = format!("diffs-section-{title}");
    section(title, group).debug_selector(move || selector.clone())
}

/// The three selects of the tab.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Layout,
    Files,
    Colors,
}

impl Choice {
    const ALL: [Self; 3] = [Self::Layout, Self::Files, Self::Colors];

    fn id(self) -> &'static str {
        match self {
            Self::Layout => "settings-diff-layout",
            Self::Files => "settings-diff-file-state",
            Self::Colors => "settings-diff-colors",
        }
    }

    /// `w-full sm:w-40` on all three.
    fn width(self) -> f32 {
        160.
    }

    /// The menu's labels; the colors menu marks its default (SettingsPanels.tsx:1281).
    fn labels(self) -> Vec<String> {
        match self {
            Self::Layout => DiffLayout::ALL.iter().copied().map(layout_label).collect(),
            Self::Files => FileState::ALL
                .iter()
                .map(|value| tr(value.label()))
                .collect(),
            Self::Colors => DiffColors::ALL
                .iter()
                .map(|value| tr(value.menu_label()))
                .collect(),
        }
    }

    /// What the trigger shows for the current value.
    fn value_label(self, settings: &DiffSettings) -> String {
        match self {
            Self::Layout => layout_label(settings.layout),
            Self::Files => tr(FileState::of(settings.files_collapsed).label()),
            Self::Colors => tr(settings.colors.label()),
        }
    }

    fn selected(self, settings: &DiffSettings) -> usize {
        let index = match self {
            Self::Layout => DiffLayout::ALL.iter().position(|v| *v == settings.layout),
            Self::Files => FileState::ALL
                .iter()
                .position(|v| *v == FileState::of(settings.files_collapsed)),
            Self::Colors => DiffColors::ALL.iter().position(|v| *v == settings.colors),
        };
        index.unwrap_or(0)
    }

    fn apply(self, settings: &mut DiffSettings, index: usize) {
        match self {
            Self::Layout => settings.layout = DiffLayout::ALL[index],
            Self::Files => settings.files_collapsed = FileState::ALL[index].collapsed(),
            Self::Colors => settings.colors = DiffColors::ALL[index],
        }
    }
}

pub struct DiffsPanel {
    settings: DiffSettings,
    menu: Option<(Choice, usize)>,
    triggers: [FocusHandle; 3],
    wide: bool,
}

impl DiffsPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            settings: DiffSettings::load(),
            menu: None,
            triggers: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            wide: true,
        }
    }

    pub fn settings(&self) -> DiffSettings {
        self.settings
    }

    /// Re-reads the file and closes any menu, as the dialog does when it opens.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.settings = DiffSettings::load();
        self.menu = None;
        cx.notify();
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    pub fn restore_defaults(&mut self, cx: &mut Context<Self>) {
        self.update(|settings| *settings = DiffSettings::default(), cx);
    }

    /// Closes an open menu; returns whether there was one, so Escape stops there.
    pub fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((choice, _)) = self.menu.take() else {
            return false;
        };
        let slot = Choice::ALL.iter().position(|c| *c == choice).unwrap_or(0);
        window.focus(&self.triggers[slot], cx);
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

    fn update(&mut self, change: impl FnOnce(&mut DiffSettings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        self.settings.save();
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((choice, highlighted)) = self.menu else {
            return;
        };
        let count = choice.labels().len();
        match event.keystroke.key.as_str() {
            "down" => self.menu = Some((choice, (highlighted + 1) % count)),
            "up" => self.menu = Some((choice, (highlighted + count - 1) % count)),
            "home" => self.menu = Some((choice, 0)),
            "end" => self.menu = Some((choice, count - 1)),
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
        restore: fn(&mut DiffSettings, &DiffSettings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = cx.entity();
        changed.then(|| {
            reset_button(
                id,
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.update(|s| restore(s, &DiffSettings::default()), cx)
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
        toggle: fn(&mut DiffSettings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        div()
            .debug_selector(|| id.to_owned())
            .child(switch(
                id,
                checked,
                Rc::new(move |_, cx| view.update(cx, |this, cx| this.update(toggle, cx))),
                window,
                cx,
            ))
            .into_any_element()
    }

    /// Two 8px dots with a 4px gap (`size-2 rounded-full`, `gap-1`).
    fn dots(&self, dark: bool) -> AnyElement {
        h_flex()
            .flex_shrink_0()
            .gap_1()
            .children(
                self.settings
                    .colors
                    .dots(dark)
                    .map(|hex| div().size(px(8.)).rounded_full().bg(rgb(hex))),
            )
            .into_any_element()
    }

    /// `Select` (select.tsx) over a `Popover`, as the General tab builds it.
    fn select(&self, choice: Choice, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let labels = choice.labels();
        let selected = choice.selected(&self.settings);
        let open = matches!(self.menu, Some((open, _)) if open == choice);
        let highlighted = match self.menu {
            Some((open, index)) if open == choice => index,
            _ => usize::MAX,
        };
        let slot = Choice::ALL.iter().position(|c| *c == choice).unwrap_or(0);
        let on_key: KeyHandler = {
            let view = view.clone();
            Rc::new(move |event, _, cx| {
                if matches!(
                    event.keystroke.key.as_str(),
                    "enter" | "space" | "down" | "up"
                ) {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| this.open_menu(choice, cx));
                }
            })
        };
        let mut trigger = SelectTrigger::new(
            choice.id(),
            choice.value_label(&self.settings),
            choice.width(),
            self.triggers[slot].clone(),
            on_key,
        );
        if choice == Choice::Colors {
            trigger = trigger.leading(self.dots(Tokens::of(cx).dark));
        }
        let on_pick: PickHandler = {
            let view = view.clone();
            Rc::new(move |index, window, cx| {
                view.update(cx, |this, cx| this.pick(choice, index, window, cx))
            })
        };
        let on_hover: HoverHandler = {
            let view = view.clone();
            Rc::new(move |index, cx| {
                view.update(cx, |this, cx| {
                    if this.menu.is_some_and(|(_, current)| current != index) {
                        this.menu = Some((choice, index));
                        cx.notify();
                    }
                })
            })
        };
        Popover::new(("settings-diff-select", slot))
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
            .trigger(trigger)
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
                        width: choice.width(),
                        on_pick: on_pick.clone(),
                        on_hover: on_hover.clone(),
                    },
                    cx,
                )
            })
            .into_any_element()
    }
}

impl Render for DiffsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.settings;
        let d = DiffSettings::default();
        let wide = self.wide;
        let rows = |items: Vec<gpui::Div>| -> Vec<AnyElement> {
            items
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        };

        let diffs = group(
            rows(vec![
                setting_row(
                    "Diff layout",
                    "Show diffs stacked or side by side. The toggle in the diff toolbar changes this too.",
                    self.reset(
                        "settings-reset-diff-layout",
                        s.layout != d.layout,
                        |s, d| s.layout = d.layout,
                        window,
                        cx,
                    ),
                    self.select(Choice::Layout, cx),
                    wide,
                    cx,
                ),
                setting_row(
                    "Hide whitespace changes",
                    "Set whether the diff panel ignores whitespace-only edits by default.",
                    self.reset(
                        "settings-reset-diff-whitespace",
                        s.ignore_whitespace != d.ignore_whitespace,
                        |s, d| s.ignore_whitespace = d.ignore_whitespace,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-diff-whitespace",
                        s.ignore_whitespace,
                        |s| s.ignore_whitespace = !s.ignore_whitespace,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
                setting_row(
                    "Default diff file state",
                    "Start with files expanded or collapsed when opening diffs or a pull request's Code tab.",
                    self.reset(
                        "settings-reset-diff-file-state",
                        s.files_collapsed != d.files_collapsed,
                        |s, d| s.files_collapsed = d.files_collapsed,
                        window,
                        cx,
                    ),
                    self.select(Choice::Files, cx),
                    wide,
                    cx,
                ),
                setting_row(
                    "Collapse generated files",
                    "Collapse files that .gitattributes marks as linguist-generated when opening a pull request's Code tab. Expanding one stays expanded.",
                    self.reset(
                        "settings-reset-collapse-generated-files",
                        s.generated_files_collapsed != d.generated_files_collapsed,
                        |s, d| s.generated_files_collapsed = d.generated_files_collapsed,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-collapse-generated-files",
                        s.generated_files_collapsed,
                        |s| s.generated_files_collapsed = !s.generated_files_collapsed,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
                setting_row(
                    "Diff colors",
                    "Choose colors for additions and deletions, including change counts.",
                    self.reset(
                        "settings-reset-diff-colors",
                        s.colors != d.colors,
                        |s, d| s.colors = d.colors,
                        window,
                        cx,
                    ),
                    self.select(Choice::Colors, cx),
                    wide,
                    cx,
                ),
            ]),
            cx,
        );
        let pull_requests = group(
            rows(vec![
                setting_row(
                    "Open subagents, pull requests, and changes panels proactively",
                    "Open active subagents and linked pull requests first. Otherwise, open Changes for edits to at least 3 files or 50 lines.",
                    self.reset(
                        "settings-reset-proactive-panels",
                        s.proactive_panels != d.proactive_panels,
                        |s, d| s.proactive_panels = d.proactive_panels,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-proactive-panels",
                        s.proactive_panels,
                        |s| s.proactive_panels = !s.proactive_panels,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
                setting_row(
                    "Open pull requests in T3 Code",
                    "Clicking a pull request link opens it in T3 Code. Turn off to open pull request links like any other link, on your git host.",
                    self.reset(
                        "settings-reset-pr-links-in-app",
                        s.pr_links_in_app != d.pr_links_in_app,
                        |s, d| s.pr_links_in_app = d.pr_links_in_app,
                        window,
                        cx,
                    ),
                    self.flag(
                        "settings-pr-links-in-app",
                        s.pr_links_in_app,
                        |s| s.pr_links_in_app = !s.pr_links_in_app,
                        window,
                        cx,
                    ),
                    wide,
                    cx,
                ),
            ]),
            cx,
        );
        v_flex()
            .w_full()
            .gap_8()
            .on_key_down(cx.listener(|this, event, window, cx| this.key_down(event, window, cx)))
            .child(setting_section("Diffs", diffs))
            .child(setting_section("Pull requests", pull_requests))
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{click, draw};
    use super::*;

    #[gpui::test]
    fn collapse_generated_files_toggles_and_resets(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (panel, ref mut cx) = cx.add_window_view(|_, cx| DiffsPanel::new(cx));
        draw(cx);
        let collapsed = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| panel.read(cx).settings().generated_files_collapsed)
        };
        assert!(collapsed(cx));
        assert!(
            cx.debug_bounds("settings-reset-collapse-generated-files")
                .is_none()
        );

        click(cx, "settings-collapse-generated-files");
        assert!(!collapsed(cx));
        assert!(
            cx.debug_bounds("settings-reset-collapse-generated-files")
                .is_some()
        );

        click(cx, "settings-reset-collapse-generated-files");
        assert!(collapsed(cx));
        assert!(
            cx.debug_bounds("settings-reset-collapse-generated-files")
                .is_none()
        );
    }

    #[gpui::test]
    fn diffs_panel_follows_a_runtime_language_switch(cx: &mut gpui::TestAppContext) {
        let _english = crate::localization::test_locale("en");
        cx.update(gpui_component::init);
        let (panel, ref mut cx) = cx.add_window_view(|_, cx| DiffsPanel::new(cx));
        draw(cx);
        assert!(cx.debug_bounds("diffs-row-Diff layout").is_some());

        let _locale = crate::localization::test_locale("de");
        cx.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
        draw(cx);

        for selector in [
            "diffs-row-Diff-Layout",
            "diffs-row-Leerzeichenänderungen ausblenden",
            "diffs-row-Standardzustand von Diff-Dateien",
            "diffs-row-Generierte Dateien einklappen",
            "diffs-row-Diff-Farben",
            "diffs-row-Subagenten-, Pull-Request- und Änderungs-Panels proaktiv öffnen",
            "diffs-row-Pull Requests in T3 Code öffnen",
        ] {
            assert!(
                cx.debug_bounds(selector).is_some(),
                "{selector} should be rendered"
            );
        }
        assert!(cx.debug_bounds("diffs-section-Diffs").is_some());
        assert!(cx.debug_bounds("diffs-section-Pull Requests").is_some());
        assert_eq!(
            Choice::Layout.labels(),
            vec!["Untereinander".to_owned(), "Nebeneinander".to_owned()]
        );
        assert_eq!(
            Choice::Layout.value_label(&DiffSettings::default()),
            "Untereinander"
        );
    }
}
