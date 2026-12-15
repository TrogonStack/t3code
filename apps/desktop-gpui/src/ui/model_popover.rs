//! The web's `ProviderModelPicker` popover: the rail and model list of `ModelPickerContent.tsx`,
//! the effort column of `ComposerModelEffort.tsx`, and the footer's speed and permissions controls.

use super::*;
use crate::model_picker::{Focus, Listing, Tab};
use crate::providers::{Control, Mark, PickerInstance};

/// `h-86.5`: the body, rail and columns, above the footer.
const BODY_HEIGHT: f32 = 346.;
/// `w-screen max-w-90`: the rail and model list together.
const PICKER_WIDTH: f32 = 360.;
/// The effort column's `w-48`.
const EFFORT_WIDTH: f32 = 192.;
/// The rail's `w-11`.
const RAIL_WIDTH: f32 = 44.;
/// `COLUMN_ROW`'s `h-8`.
const ROW_HEIGHT: f32 = 32.;

/// What the popover asks of whoever opened it: the composer, or a settings picker.
pub(crate) enum Act {
    Tab(Tab),
    Older,
    Favorite(String, String),
    Pick(String, String),
    Option(String, serde_json::Value),
}

pub(crate) type Host = std::rc::Rc<dyn Fn(Act, &mut Window, &mut App)>;

/// The composer's footer: speed and permissions.
pub(crate) struct Footer {
    pub permissions: Entity<PermissionsPanel>,
    pub open: bool,
    pub mode: RuntimeMode,
}

pub(crate) struct Panel {
    pub host: Host,
    pub search: Entity<InputState>,
    pub instances: Vec<PickerInstance>,
    pub trigger: Trigger,
    pub tab: Tab,
    pub expanded: bool,
    pub highlight: usize,
    pub focus: Focus,
    pub effort: usize,
    pub footer: Option<Footer>,
}

/// The tokens every part of the popover paints with.
#[derive(Clone, Copy)]
struct Palette {
    foreground: Hsla,
    muted: Hsla,
    border: Hsla,
    primary: Hsla,
    warning: Hsla,
    fill: Hsla,
    hover: Hsla,
    accent: Hsla,
    track: Hsla,
    selected: Hsla,
    ring: Hsla,
    kbd: Hsla,
    update: Hsla,
    update_text: Hsla,
    radius: Pixels,
}

impl Palette {
    fn of(cx: &App) -> Self {
        let theme = cx.theme();
        Self {
            foreground: theme.foreground,
            muted: theme.muted_foreground,
            border: theme.border.opacity(0.7),
            primary: theme.primary,
            warning: theme.warning,
            fill: theme.muted.opacity(0.4),
            hover: theme.foreground.opacity(0.09),
            accent: theme.accent,
            track: theme.input.opacity(0.4),
            selected: theme.input.opacity(0.72),
            ring: theme.ring,
            kbd: theme.foreground.opacity(0.07),
            update: theme.primary,
            update_text: if theme.is_dark() {
                gpui::rgb(0x60a5fa).into()
            } else {
                theme.primary
            },
            radius: theme.radius - px(1.),
        }
    }
}

impl Panel {
    pub fn render(&self, window: &mut Window, cx: &mut App) -> AnyElement {
        let palette = Palette::of(cx);
        let query = self.search.read(cx).value();
        let listing = model_picker::listing(&self.instances, &self.tab, &query, self.expanded);
        let searching = !query.trim().is_empty();
        let controls = &self.trigger.controls;
        let effort_column = controls.effort.is_some() || !controls.others.is_empty();
        let width = PICKER_WIDTH + if effort_column { EFFORT_WIDTH } else { 0. };
        let search_focused = self.search.focus_handle(cx).is_focused(window);
        v_flex()
            .w(px(width))
            .child(
                h_flex()
                    .h(px(BODY_HEIGHT))
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.rail(searching, palette, cx))
                    .child(self.models(
                        &listing,
                        searching,
                        search_focused,
                        !effort_column,
                        palette,
                        cx,
                    ))
                    .children(effort_column.then(|| self.effort_column(palette))),
            )
            .children(
                self.footer
                    .as_ref()
                    .map(|footer| self.footer(footer, palette, cx)),
            )
            .into_any_element()
    }

    /// `ModelPickerSidebar`: the favorites star, a divider, then one square per instance.
    fn rail(&self, searching: bool, palette: Palette, cx: &App) -> impl IntoElement {
        let has_favorites = self
            .instances
            .iter()
            .any(|i| i.models.iter().any(|m| m.favorite));
        let favorites = self.rail_item(
            "model-tab-favorites",
            searching,
            self.tab == Tab::Favorites,
            tr("Favorites"),
            true,
            None,
            Tab::Favorites,
            palette,
            Icon::new(if has_favorites {
                Icons::StarFill
            } else {
                Icons::Star
            })
            .size(px(20.))
            .text_color(if self.tab == Tab::Favorites && !searching {
                palette.foreground
            } else {
                palette.muted
            })
            .into_any_element(),
        );
        let items = self.instances.iter().enumerate().map(|(index, instance)| {
            let tab = Tab::Instance(instance.instance_id.clone());
            let note = instance
                .unavailable
                .clone()
                .unwrap_or_else(|| instance.name.clone());
            self.rail_item(
                ("model-tab", index),
                searching,
                self.tab == tab,
                note,
                instance.unavailable.is_none(),
                Some(instance.mark.clone()),
                tab,
                palette,
                provider_mark_at(&instance.mark, 24., 20., 1., cx).into_any_element(),
            )
        });
        div()
            .w(px(RAIL_WIDTH))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .overflow_hidden()
            .bg(cx.theme().muted.opacity(0.3))
            .rounded_tl(palette.radius)
            .child(
                v_flex()
                    .id("model-rail")
                    .size_full()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .flex_shrink_0()
                            .min_h_full()
                            .gap_1()
                            .p_1()
                            .child(favorites)
                            .child(div().h_px().w_full().flex_shrink_0().bg(palette.border))
                            .children(items),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn rail_item(
        &self,
        id: impl Into<gpui::ElementId>,
        searching: bool,
        active: bool,
        note: String,
        usable: bool,
        mark: Option<Mark>,
        tab: Tab,
        palette: Palette,
        icon: AnyElement,
    ) -> impl IntoElement {
        let host = self.host.clone();
        let current = active && !searching;
        let focused = current && self.focus == Focus::Sidebar;
        div()
            .id(id)
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(RAIL_WIDTH - 8.))
            .rounded_md()
            .when(focused, |item| item.bg(palette.foreground.opacity(0.1)))
            .when(usable, |item| {
                item.cursor_pointer()
                    .hover(move |style| style.bg(palette.foreground.opacity(0.1)))
            })
            .when(!usable, |item| item.opacity(0.5).cursor_not_allowed())
            .tooltip(rail_tooltip(note, mark))
            .child(icon)
            .when(current, |item| {
                // `h-5 w-0.75` at `right-1`, centered on the item.
                item.child(
                    div()
                        .absolute()
                        .right(px(4.))
                        .top(px((RAIL_WIDTH - 8. - 20.) / 2.))
                        .h(px(20.))
                        .w(px(3.))
                        .rounded_full()
                        .bg(palette.primary),
                )
            })
            .when(usable, |item| {
                item.on_click(move |_, window, cx| host(Act::Tab(tab.clone()), window, cx))
            })
    }

    /// The middle column: the search, the rows, and the older-models toggle.
    fn models(
        &self,
        listing: &Listing,
        searching: bool,
        search_focused: bool,
        last: bool,
        palette: Palette,
        cx: &App,
    ) -> impl IntoElement {
        let jumps = listing.jump_rows();
        let on_list = self.focus == Focus::List;
        let rows = listing.rows.iter().enumerate().map(|(index, row)| {
            let jump = jumps.iter().position(|&at| at == index);
            self.model_row(
                index,
                row.instance,
                row.model,
                jump,
                on_list && self.highlight == index,
                palette,
                cx,
            )
        });
        let toggle = listing.older.map(|expanded| {
            let host = self.host.clone();
            let highlighted = on_list && self.highlight == listing.rows.len();
            div()
                .id("model-older")
                .flex()
                .h(px(28.))
                .w_full()
                .flex_shrink_0()
                .items_center()
                .px_2()
                .rounded_sm()
                .text_sm()
                .line_height(px(19.25))
                .text_color(palette.muted)
                .cursor_pointer()
                .when(highlighted, |row| {
                    row.bg(palette.hover).text_color(palette.foreground)
                })
                .hover(move |style| style.bg(palette.hover).text_color(palette.foreground))
                .on_click(move |_, window, cx| host(Act::Older, window, cx))
                .child(if expanded {
                    tr("Show less")
                } else {
                    tr("Show more")
                })
        });
        let empty = listing.rows.is_empty().then(|| {
            let text = if searching {
                tr("No models found")
            } else if self.tab == Tab::Favorites {
                tr("No favorites yet")
            } else {
                "No models".to_owned()
            };
            div()
                .px_2()
                .py_3()
                .text_sm()
                .text_color(palette.muted)
                .child(text)
        });
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(palette.fill)
            .when(last, |column| column.rounded_tr(palette.radius))
            .border_l_1()
            .border_color(palette.border)
            .child(
                // The search sits in a `px-3 pt-2.5` strip, underlined in the ring tone on focus.
                div().px_3().pt(px(10.)).child(
                    h_flex()
                        .relative()
                        .top(px(-1.))
                        .pb(px(6.))
                        .border_b_1()
                        .border_color(if search_focused {
                            palette.ring
                        } else {
                            palette.border
                        })
                        .child(
                            Input::new(&self.search)
                                .appearance(false)
                                .h(px(26.))
                                .px_0()
                                .prefix(
                                    Icon::new(IconName::Search)
                                        .size_4()
                                        .text_color(palette.muted.opacity(0.55)),
                                ),
                        ),
                ),
            )
            .child(
                v_flex()
                    .id("model-list")
                    .flex_1()
                    .min_h_0()
                    .gap(px(2.))
                    .overflow_y_scroll()
                    .py(px(6.))
                    .pl_2()
                    .pr_px()
                    .children(rows)
                    .children(toggle)
                    .children(empty),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn model_row(
        &self,
        index: usize,
        instance: &PickerInstance,
        model: &providers::PickerModel,
        jump: Option<usize>,
        highlighted: bool,
        palette: Palette,
        cx: &App,
    ) -> impl IntoElement {
        let disabled_reason = model
            .disabled_reason
            .clone()
            .or_else(|| instance.unavailable.clone());
        let usable = disabled_reason.is_none();
        let chosen =
            instance.instance_id == self.trigger.instance_id && model.slug == self.trigger.slug;
        let group: SharedString = format!("model-row-{index}").into();
        let (host, id, slug) = (
            self.host.clone(),
            instance.instance_id.clone(),
            model.slug.clone(),
        );
        let star = {
            let (host, id, slug) = (host.clone(), id.clone(), slug.clone());
            let favorite = model.favorite;
            // A starred model shows its star, except in the favorites tab where it is hover-only.
            let resting = favorite && self.tab != Tab::Favorites;
            let tip = if favorite {
                tr("Remove from favorites")
            } else {
                tr("Add to favorites")
            };
            div()
                .id(("model-star", index))
                .flex()
                .size(px(24.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .text_color(palette.muted)
                .when(!resting && !highlighted, |star| {
                    star.opacity(0.)
                        .group_hover(group.clone(), |style| style.opacity(1.))
                })
                .hover(move |style| style.bg(palette.accent).text_color(palette.foreground))
                .tooltip(tooltip(tip))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    host(Act::Favorite(id.clone(), slug.clone()), window, cx);
                })
                .child(
                    Icon::new(if favorite {
                        Icons::StarFill
                    } else {
                        Icons::Star
                    })
                    .size(px(12.))
                    .text_color(if favorite {
                        palette.warning
                    } else {
                        palette.muted
                    }),
                )
        };
        h_flex()
            .id(("model-row", index))
            .debug_selector(|| format!("model-row-{index}"))
            .group(group)
            .h(px(ROW_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .gap_2()
            .px_2()
            .items_center()
            .rounded_sm()
            .text_sm()
            .when(highlighted, |row| row.bg(palette.hover))
            .when(usable, |row| {
                row.cursor_pointer()
                    .hover(move |style| style.bg(palette.hover))
            })
            .when_some(disabled_reason, |row, reason| {
                row.opacity(0.45).tooltip(tooltip(reason))
            })
            .child(provider_mark(&instance.mark, 1., cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .line_height(px(19.25))
                            .child(model.label.clone()),
                    )
                    .when(chosen, |row| {
                        row.child(
                            Icon::new(IconName::Check)
                                .size(px(14.))
                                .flex_shrink_0()
                                .text_color(palette.foreground),
                        )
                    })
                    .children(model.sub_provider.clone().map(|name| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(palette.muted.opacity(0.7))
                            .child(name)
                    }))
                    .children(model.new.then(|| {
                        div()
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(palette.update.opacity(0.35))
                            .bg(palette.update.opacity(0.15))
                            .px(px(2.))
                            .py_px()
                            .text_size(px(10.))
                            .line_height(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(palette.update_text)
                            .child("NEW")
                    })),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .items_center()
                    .when(usable, |row| row.child(star))
                    .children(jump.map(|n| {
                        div()
                            .flex()
                            .h(px(20.))
                            .min_w(px(20.))
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .px_1()
                            .rounded(px(4.))
                            .bg(palette.kbd)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.muted)
                            .child(format!("\u{2318}{}", n + 1))
                    })),
            )
            .when(usable, |row| {
                row.on_click(move |_, window, cx| {
                    host(Act::Pick(id.clone(), slug.clone()), window, cx)
                })
            })
    }

    /// `ComposerModelEffort`: the header, then a row per level and per further option.
    fn effort_column(&self, palette: Palette) -> impl IntoElement {
        let controls = &self.trigger.controls;
        let on_column = self.focus == Focus::Effort;
        let mut index = 0;
        let mut rows = Vec::new();
        if let Some(effort) = &controls.effort {
            for level in &effort.levels {
                rows.push(
                    self.level_row(
                        index,
                        effort,
                        level,
                        on_column && self.effort == index,
                        palette,
                    )
                    .into_any_element(),
                );
                index += 1;
            }
            if effort.levels.is_empty() {
                rows.push(
                    div()
                        .flex()
                        .h(px(ROW_HEIGHT))
                        .items_center()
                        .px_2()
                        .text_sm()
                        .text_color(palette.muted)
                        .child(tr("No effort levels"))
                        .into_any_element(),
                );
            }
        }
        let separated = controls.effort.is_some();
        let mut others = Vec::new();
        for control in &controls.others {
            others.push(
                self.option_row(index, control, on_column && self.effort == index, palette)
                    .into_any_element(),
            );
            index += 1;
        }
        if !others.is_empty() {
            rows.push(
                v_flex()
                    .gap(px(2.))
                    .when(separated, |group| {
                        group
                            .mt_1()
                            .pt_1()
                            .border_t_1()
                            .border_color(palette.border)
                    })
                    .children(others)
                    .into_any_element(),
            );
        }
        v_flex()
            .w(px(EFFORT_WIDTH))
            .h_full()
            .flex_shrink_0()
            .bg(palette.fill)
            .rounded_tr(palette.radius)
            .border_l_1()
            .border_color(palette.border)
            .child(
                div().px_3().pt(px(10.)).child(
                    h_flex()
                        .h(px(33.))
                        .relative()
                        .top(px(-1.))
                        .gap_2()
                        .pb(px(6.))
                        .items_center()
                        .border_b_1()
                        .border_color(palette.border)
                        .text_sm()
                        .child(div().text_color(palette.muted).child(controls.title()))
                        .child(
                            div()
                                .ml_auto()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(palette.muted)
                                .child(self.trigger.model.clone()),
                        ),
                ),
            )
            .child(
                v_flex()
                    .id("model-effort-list")
                    .flex_1()
                    .min_h_0()
                    .gap(px(2.))
                    .overflow_y_scroll()
                    .px_2()
                    .pt(px(10.))
                    .pb(px(6.))
                    .children(rows),
            )
    }

    fn level_row(
        &self,
        index: usize,
        control: &Control,
        level: &providers::Level,
        highlighted: bool,
        palette: Palette,
    ) -> impl IntoElement {
        let (host, id, value) = (self.host.clone(), control.id.clone(), level.value.clone());
        h_flex()
            .id(("model-level", index))
            .h(px(ROW_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .gap_2()
            .px_2()
            .items_center()
            .rounded_sm()
            .text_sm()
            .cursor_pointer()
            .when(highlighted, |row| row.bg(palette.hover))
            .hover(move |style| style.bg(palette.hover))
            .when_some(level.description.clone(), |row, tip| {
                row.tooltip(tooltip(tip))
            })
            .on_click(move |_, window, cx| host(Act::Option(id.clone(), value.clone()), window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(level.label.clone()),
            )
            .when(level.is_default && !level.selected, |row| {
                row.child(
                    div()
                        .text_xs()
                        .text_color(palette.muted.opacity(0.7))
                        .child(tr("Default")),
                )
            })
            .when(level.selected, |row| {
                row.child(
                    Icon::new(IconName::Check)
                        .size(px(14.))
                        .text_color(palette.foreground),
                )
            })
    }

    /// A further option as one row: its name over the current value, clicking steps to the next.
    fn option_row(
        &self,
        index: usize,
        control: &Control,
        highlighted: bool,
        palette: Palette,
    ) -> impl IntoElement {
        let (host, id) = (self.host.clone(), control.id.clone());
        let next = control.next().map(|level| level.value.clone());
        v_flex()
            .id(("model-option", index))
            .w_full()
            .flex_shrink_0()
            .py_1()
            .px_2()
            .rounded_sm()
            .cursor_pointer()
            .when(highlighted, |row| row.bg(palette.hover))
            .hover(move |style| style.bg(palette.hover))
            .on_click(move |_, window, cx| {
                if let Some(value) = next.clone() {
                    host(Act::Option(id.clone(), value), window, cx);
                }
            })
            .child(
                div()
                    .text_xs()
                    .text_color(palette.muted)
                    .child(control.label.clone()),
            )
            .child(
                div().text_sm().truncate().child(
                    control
                        .current()
                        .map(|level| level.label.clone())
                        .unwrap_or_default(),
                ),
            )
    }

    /// The footer: the speed segments, and the permissions control at the end.
    fn footer(&self, footer: &Footer, palette: Palette, cx: &App) -> impl IntoElement {
        let speed = self.trigger.controls.speed.as_ref().map(|speed| {
            let last = speed.levels.len().saturating_sub(1);
            let segments = speed.levels.iter().enumerate().map(|(index, level)| {
                let (host, id, value) = (self.host.clone(), speed.id.clone(), level.value.clone());
                let selected = level.selected;
                let bolt = providers::is_fast_label(&level.label);
                h_flex()
                    .id(("model-speed", index))
                    .h(px(24.))
                    .px_2()
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .text_color(palette.muted)
                    .cursor_pointer()
                    .when(index == 0, |s| s.rounded_l_md())
                    .when(index == last, |s| s.rounded_r_md())
                    .when(selected, |s| {
                        s.bg(palette.selected).text_color(palette.foreground)
                    })
                    .hover(move |style| style.text_color(palette.foreground))
                    .when_some(level.description.clone(), |s, tip| s.tooltip(tooltip(tip)))
                    .on_click(move |_, window, cx| {
                        host(Act::Option(id.clone(), value.clone()), window, cx)
                    })
                    .children(bolt.then(|| Icon::new(Icons::Zap).size(px(12.))))
                    .child(level.label.clone())
            });
            h_flex()
                .rounded_lg()
                .bg(palette.track)
                .p(px(2.))
                .children(segments)
        });
        h_flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(palette.border)
            .bg(palette.fill)
            .rounded_bl(palette.radius)
            .rounded_br(palette.radius)
            .children(speed)
            .child(div().ml_auto().child(permissions_popover(
                &footer.permissions,
                footer.open,
                footer.mode,
                FooterPermissions {
                    mode: footer.mode,
                    open: false,
                    hover: palette.hover,
                    foreground: palette.foreground,
                    muted: palette.muted,
                },
                cx,
            )))
    }
}

/// The rail's tooltip: the instance's mark beside its name.
fn rail_tooltip(
    label: String,
    mark: Option<Mark>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |window, cx| {
        let (label, mark) = (label.clone(), mark.clone());
        Tooltip::element(move |_, cx| {
            h_flex()
                .gap_2()
                .items_center()
                .children(mark.as_ref().map(|mark| provider_mark(mark, 1., cx)))
                .child(label.clone())
        })
        .text_xs()
        .py_1()
        .rounded(px(6.))
        .build(window, cx)
    }
}

/// `PermissionsMenu`'s trigger: `h-7 gap-1.5 rounded-md px-2 text-xs`, the mode's icon, its name,
/// and a chevron.
#[derive(IntoElement)]
struct FooterPermissions {
    mode: RuntimeMode,
    open: bool,
    hover: Hsla,
    foreground: Hsla,
    muted: Hsla,
}

impl Selectable for FooterPermissions {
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

impl RenderOnce for FooterPermissions {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (hover, foreground) = (self.hover, self.foreground);
        h_flex()
            .id("model-permissions")
            .h(px(28.))
            .gap(px(6.))
            .px_2()
            .items_center()
            .rounded_md()
            .text_xs()
            .text_color(self.muted)
            .cursor_pointer()
            .hover(move |style| style.bg(hover).text_color(foreground))
            .when(self.open, move |button| {
                button.bg(hover).text_color(foreground)
            })
            .child(Icon::new(runtime_icon(self.mode)).size(px(14.)))
            .child(tr(self.mode.label()))
            .child(Icon::new(Icons::ChevronUp).size(px(12.)))
    }
}
