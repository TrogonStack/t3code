use super::*;
use crate::icons::{Chevron, Icon};
use glass::Layer;
use gpui::{Div, Role, UniformListScrollHandle, canvas, fill, point, size, uniform_list};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Filter {
    Environment,
    Project,
}

impl Filter {
    fn heading(self) -> &'static str {
        match self {
            Self::Environment => "Filter threads by environment",
            Self::Project => "Filter threads by project",
        }
    }
}

struct OptionRow {
    id: String,
    label: String,
    owner: Option<Owner>,
    project: Option<String>,
}

pub(super) struct Menu {
    filter: Filter,
    rows: Vec<OptionRow>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
}

pub(super) fn name(env: &Environment) -> &str {
    env.info
        .as_ref()
        .and_then(|info| info.name.as_deref())
        .filter(|name| !name.is_empty())
        .or(env.name.as_deref())
        .unwrap_or_else(|| {
            env.base
                .split_once("://")
                .map_or(&env.base, |(_, host)| host)
        })
}

impl App {
    pub(super) fn filtered_environment_name(&self) -> Option<&str> {
        self.filter?;
        self.scoped().next().map(name)
    }

    pub(super) fn filtered_project_name(&self) -> Option<&str> {
        let id = self.project.as_ref()?;
        self.scoped()
            .flat_map(|e| &e.projects)
            .find(|p| p.id == *id)
            .map(|p| p.title.as_str())
    }

    fn filter_options(&self, filter: Filter) -> (Vec<OptionRow>, Option<usize>) {
        let mut rows = Vec::new();
        match filter {
            Filter::Environment => {
                rows.push(OptionRow {
                    id: "all-environments".into(),
                    label: self.local("All environments"),
                    owner: None,
                    project: None,
                });
                rows.extend(self.environments.iter().map(|env| OptionRow {
                    id: format!("environment-{}", env.id),
                    label: name(env).to_owned(),
                    owner: Some(env.id),
                    project: None,
                }));
            }
            Filter::Project => {
                rows.push(OptionRow {
                    id: "all-projects".into(),
                    label: self.local("All projects"),
                    owner: self.filter,
                    project: None,
                });
                let multiple = self.scoped().nth(1).is_some();
                for env in self.scoped() {
                    let mut latest = std::collections::HashMap::new();
                    for row in &env.rows {
                        latest
                            .entry(row.project_id.as_str())
                            .or_insert(row.updated_ms);
                    }
                    let mut groups = self.settings.prefs.grouping.groups(&env.projects);
                    groups.sort_by_cached_key(|group| {
                        std::cmp::Reverse(
                            group
                                .iter()
                                .filter_map(|p| latest.get(p.id.as_str()).copied().flatten())
                                .max(),
                        )
                    });
                    for group in groups {
                        let p = group[0];
                        let label = if multiple {
                            format!("{} · {}", p.title, name(env))
                        } else {
                            p.title.clone()
                        };
                        rows.push(OptionRow {
                            id: format!("project-{}-{}", env.id, p.id),
                            label,
                            owner: Some(env.id),
                            project: Some(p.id.clone()),
                        });
                    }
                }
            }
        }
        let selected = rows.iter().position(|r| {
            r.owner == self.filter && (filter == Filter::Environment || r.project == self.project)
        });
        (rows, selected)
    }

    #[cfg(any(target_os = "ios", test))]
    pub(super) fn native_options(&self, filter: Filter) -> String {
        let (rows, selected) = self.filter_options(filter);
        let options: Vec<_> = rows.iter().enumerate().map(|(i, row)| {
            serde_json::json!({"id":row.id, "label":row.label, "selected":Some(i) == selected})
        }).collect();
        serde_json::Value::Array(options).to_string()
    }

    #[cfg(any(target_os = "ios", test))]
    pub(super) fn choose_option(&mut self, filter: Filter, id: &str, cx: &mut Context<Self>) {
        // Servers can reorder or remove projects while UIKit is presenting the menu.
        let (rows, selected) = self.filter_options(filter);
        if let Some((index, row)) = rows.into_iter().enumerate().find(|(_, row)| row.id == id)
            && Some(index) != selected
        {
            self.select(row.owner, row.project, cx);
        }
    }

    fn open_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        let (rows, selected) = self.filter_options(filter);
        let scroll = UniformListScrollHandle::new();
        if let Some(index) = selected {
            scroll.scroll_to_item(index, gpui::ScrollStrategy::Nearest);
        }
        self.thread_menu = Some(Menu {
            filter,
            rows,
            selected,
            scroll,
        });
        cx.notify();
    }

    pub(super) fn thread_filters(&self, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let ink = rgb(p.text);
        let button = |filter: Filter, id: &'static str, label: String, selected: bool| {
            #[cfg(all(target_os = "ios", not(test)))]
            if self.shows_native_thread_controls() {
                return native_controls::filter_button(
                    id,
                    filter,
                    label,
                    self.local(filter.heading()),
                    selected,
                    self.settings.prefs.appearance.is_light(),
                    p.accent,
                );
            }
            let color = if selected {
                rgb(0xffffff)
            } else {
                ink.opacity(0.63)
            };
            div()
                .id(id)
                .debug_selector(|| id.into())
                .role(Role::Button)
                .aria_label(self.local(filter.heading()))
                .aria_selected(selected)
                .flex()
                .min_w_0()
                .items_center()
                .h(px(44.))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .items_center()
                        .h(px(30.))
                        .px(px(10.))
                        .gap(px(5.))
                        .rounded_full()
                        .border_1()
                        .border_color(ink.opacity(0.08))
                        .bg(if selected {
                            rgb(p.accent)
                        } else {
                            ink.opacity(0.125)
                        })
                        .child(
                            div()
                                .min_w_0()
                                .max_w(px(180.))
                                .truncate()
                                .text_size(px(14.))
                                .text_color(color)
                                .child(label),
                        )
                        .child(
                            Chevron::Filter
                                .render(if selected { 0xffffff } else { p.text })
                                .when(!selected, |d| d.opacity(0.63)),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.open_filter(filter, cx)))
        };
        let environment = self
            .filtered_environment_name()
            .map_or_else(|| self.local("All environments"), str::to_owned);
        let project = match self.filtered_project_name() {
            Some(name) => name.to_owned(),
            None if self.project.is_some() => self.local("Unavailable project"),
            None => self.local("All projects"),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .px(px(20.))
            .gap(px(8.))
            .child(button(
                Filter::Environment,
                "filter-environment",
                environment,
                self.filter.is_some(),
            ))
            .child(button(
                Filter::Project,
                "filter-project",
                project,
                self.project.is_some(),
            ))
            .when(self.filter.is_some() || self.project.is_some(), |d| {
                d.child(
                    div()
                        .id("reset-thread-filters")
                        .debug_selector(|| "reset-thread-filters".into())
                        .role(Role::Button)
                        .aria_label(self.local("Reset thread filters"))
                        .flex_none()
                        .flex()
                        .w(px(30.))
                        .h(px(44.))
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(18.))
                                .rounded_full()
                                .bg(ink.opacity(0.48))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::Close.render().size(px(12.)).text_color(rgb(p.bg))),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.select(None, None, cx))),
                )
            })
    }

    fn filter_option(
        &self,
        menu: &Menu,
        index: usize,
        glass: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let row = &menu.rows[index];
        let id = row.id.clone();
        let selected = Some(index) == menu.selected;
        let ink = rgb(self.settings.prefs.appearance.palette().text);
        div()
            .id(id.clone())
            .debug_selector(move || id.clone())
            .role(Role::Button)
            .aria_label(row.label.clone())
            .aria_selected(selected)
            .flex()
            .items_center()
            .w_full()
            .h(px(42.))
            .when(glass, |d| {
                d.child(
                    Layer::Row {
                        index,
                        label: row.label.clone(),
                        selected,
                    }
                    .element(),
                )
            })
            .when(!glass, |d| {
                d.px(px(17.))
                    .gap(px(7.))
                    .child(div().flex_none().size(px(17.)).when(selected, |d| {
                        d.child(Icon::Check.render().size(px(17.)).text_color(ink))
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(17.))
                            .child(row.label.clone()),
                    )
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(menu) = this.thread_menu.as_ref() else {
                    return;
                };
                if Some(index) == menu.selected {
                    this.thread_menu = None;
                    cx.notify();
                } else if let Some(row) = menu.rows.get(index) {
                    this.select(row.owner, row.project.clone(), cx);
                }
            }))
    }

    pub(super) fn thread_filter_menu(&self, menu: &Menu, glass: bool, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let ink = rgb(p.text);
        let light = self.settings.prefs.appearance.is_light();
        let heading = self.local(menu.filter.heading());
        let scroll = menu.scroll.0.borrow().base_handle.clone();
        let viewport = scroll.clone();
        let choices = uniform_list(
            "thread-filter-options",
            menu.rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let Some(menu) = &this.thread_menu else {
                    return Vec::new();
                };
                range
                    .map(|index| this.filter_option(menu, index, glass, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&menu.scroll)
        .w_full()
        .min_h_0()
        .h(px(42. * menu.rows.len() as f32));
        let bar = canvas(
            |_, _, _| (),
            move |_, _, window, cx| {
                let overflow = scroll.max_offset().y;
                if overflow > px(0.) {
                    let bounds = scroll.bounds();
                    let height = bounds.size.height;
                    let thumb = (height * (height / (height + overflow)))
                        .max(px(20.))
                        .min(height);
                    let y = bounds.top()
                        + (height - thumb) * (-scroll.offset().y / overflow).clamp(0., 1.);
                    let thumb =
                        gpui::Bounds::new(point(bounds.right() - px(6.), y), size(px(3.), thumb));
                    if glass {
                        Layer::Indicator.paint(thumb, window, cx);
                    } else {
                        window.paint_quad(fill(thumb, ink.opacity(0.5)).corner_radii(px(1.5)));
                    }
                }
            },
        );
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .pt(px(63.))
            .pb(px(14.))
            .px(px(20.))
            .when(menu.filter == Filter::Project, |d| {
                d.items_center().pl(px(44.))
            })
            .child(
                div()
                    .id("dismiss-thread-filter")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_back_gesture(cx.listener(Self::back_gesture))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.thread_menu = None;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .debug_selector(|| "thread-filter-menu".into())
                    .occlude()
                    .on_back_gesture(cx.listener(Self::back_gesture))
                    .w(px(252.))
                    .max_w(gpui::relative(1.))
                    .max_h(px(520.))
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(30.))
                    .when(glass, |d| {
                        d.px(px(1.)).py(px(11.)).child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, cx| {
                                    Layer::Menu { light }.paint(bounds, window, cx);
                                    Layer::Viewport.paint(viewport.bounds(), window, cx);
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                    })
                    .when(!glass, |d| {
                        d.shadow_lg()
                            .bg(rgb(p.panel).blend(ink.opacity(0.065)))
                            .border_1()
                            .border_color(ink.opacity(0.10))
                            .py(px(10.))
                    })
                    .child(
                        div()
                            .flex_none()
                            .pl(px(41.))
                            .pr(px(41.))
                            .py(px(8.))
                            .text_color(ink.opacity(if glass { 0. } else { 0.58 }))
                            .text_size(px(13.))
                            .line_height(px(17.))
                            .child(
                                div()
                                    .relative()
                                    .child(heading.clone())
                                    .when(glass, |d| d.child(Layer::Heading(heading).element())),
                            ),
                    )
                    .child(choices)
                    .child(bar.absolute().inset_0()),
            )
    }
}
