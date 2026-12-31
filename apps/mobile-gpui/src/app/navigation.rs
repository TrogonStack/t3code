use super::*;
use std::time::Duration;

// Stable tags shared with tab_bar.m. Hiding Projects must not change Usage's tag.
const TABS: [Screen; 4] = [
    Screen::List,
    Screen::Projects,
    Screen::Usage,
    Screen::Settings,
];
const COMPOSE: i32 = 4;

impl Screen {
    pub(super) fn tab(&self) -> Option<i32> {
        TABS.iter()
            .position(|screen| screen == self)
            .map(|i| i as i32)
    }

    pub(super) fn shows(&self, machine: Owner, thread: &str) -> bool {
        matches!(self, Self::Thread { owner, id, .. } if *owner == machine && id == thread)
    }
}

fn action(id: impl Into<String>, title: impl Into<String>) -> gpui::Stateful<gpui::Div> {
    let id = id.into();
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .flex()
        .items_center()
        .min_h(px(46.))
        .px_3()
        .rounded_lg()
        .bg(rgb(PANEL))
        .text_color(rgb(TEXT))
        .child(div().flex_1().min_w_0().truncate().child(title.into()))
}

impl App {
    pub(super) fn scoped(&self) -> impl Iterator<Item = &Environment> {
        self.environments
            .iter()
            .filter(|e| self.filter.is_none_or(|id| id == e.id))
    }

    pub(super) fn select(
        &mut self,
        owner: Option<Owner>,
        project: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.filter = owner;
        self.project = project;
        self.refresh_search(cx);
        self.show_screen(Screen::List, cx);
        self.list_scroll.scroll_to(Default::default());
        cx.notify();
    }

    pub(super) fn navigate(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen == screen {
            return;
        }
        if self.screen == Screen::Usage {
            self.close_usage();
        }
        if self.search.is_some() {
            self.cancel_search(window, cx);
        }
        if screen == Screen::Settings {
            self.settings.enter();
        }
        self.show_screen(screen, cx);
        if self.screen == Screen::Usage {
            self.open_usage();
        }
        cx.notify();
    }

    fn tab_visible(&self, screen: &Screen) -> bool {
        match screen {
            Screen::Projects => !self.settings.prefs.hide_projects,
            Screen::Usage => !self.settings.prefs.hide_usage,
            Screen::List | Screen::Settings => true,
            _ => false,
        }
    }

    pub(super) fn native_tab_bar(&self) -> glass::Layer {
        let appearance = &self.settings.prefs.appearance;
        let visible = TABS
            .iter()
            .enumerate()
            .filter(|(_, screen)| self.tab_visible(screen))
            .fold(0, |mask, (tag, _)| mask | (1 << tag));
        glass::Layer::NativeTabs {
            visible,
            selected: self.screen.tab().unwrap_or(-1),
            accent: appearance.palette().accent,
            light: appearance.is_light(),
            compose: self.local("New chat"),
        }
    }

    pub(super) fn tab_pressed(&mut self, tag: i32, window: &mut Window, cx: &mut Context<Self>) {
        // A queued UIKit action can outlive its page or the server's write access.
        if !self.dock_interactive() {
            return;
        }
        if let Some(screen) = TABS.get(tag as usize).filter(|s| self.tab_visible(s)) {
            self.navigate(screen.clone(), window, cx);
        } else if tag == COMPOSE {
            if let Some((owner, id)) = self.initial_project() {
                if self.search.is_some() {
                    self.cancel_search(window, cx);
                }
                self.begin_thread(owner, id, cx);
            } else {
                self.navigate(Screen::ChooseProject, window, cx);
            }
        }
    }

    pub(super) fn tabs(
        &self,
        active: &Screen,
        previous: Option<(&Screen, f32)>,
        glass: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use crate::icons::Icon;
        use glass::Layer;
        let appearance = &self.settings.prefs.appearance;
        let light = appearance.is_light();
        let accent = appearance.palette().accent;
        let ink = if light { 0x151515 } else { 0xf5f5f5 };
        let surface = rgb(if light { 0xe6e6e6 } else { 0x2d2d2d });
        let rim = rgb(ink).opacity(if light { 0.1 } else { 0.08 });
        let selection = if light { gpui::white() } else { gpui::black() };
        let tab = |id: &'static str, title: &'static str, screen: Screen, icon: Icon| {
            let selected = *active == screen;
            let tint = if selected { accent } else { ink };
            let index = screen.tab().expect("dock tab");
            let weight = match previous {
                Some((old, remaining)) if *old == screen => remaining,
                Some((_, remaining)) if selected => 1. - remaining,
                _ => f32::from(selected),
            };
            div()
                .id(id)
                .debug_selector(|| id.to_owned())
                .role(gpui::Role::Tab)
                .aria_label(title)
                .aria_selected(selected)
                .flex_1()
                .min_w(px(44.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .when(weight > 0., |d| {
                    d.flex_grow(1. + 0.32 * weight)
                        .when(!glass, |d| d.bg(selection.opacity(0.52 * weight)))
                })
                .on_click(
                    cx.listener(move |this, _, window, cx| this.tab_pressed(index, window, cx)),
                )
                .when(glass, |d| {
                    d.child(
                        Layer::Tab {
                            index,
                            tint,
                            weight,
                            selected,
                        }
                        .element(),
                    )
                })
                .when(!glass, |d| {
                    let symbol = match (icon, selected) {
                        (Icon::Threads, true) => Icon::ThreadsFilled,
                        _ => icon,
                    };
                    d.child(symbol.render().size(px(24.)).text_color(rgb(tint)))
                })
        };
        div()
            .absolute()
            .left(px(27.))
            .right(px(20.))
            .bottom_0()
            .h(px(TAB_BAR_HEIGHT))
            .flex()
            .justify_center()
            .items_center()
            .gap_2()
            .child(
                div()
                    .debug_selector(|| "workspace-tabs".into())
                    .block_mouse_except_scroll()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(316.))
                    .h_full()
                    .flex()
                    .items_center()
                    .rounded_full()
                    .when(glass, |d| {
                        d.p(px(4.)).child(Layer::Dock { light }.element())
                    })
                    .when(!glass, |d| {
                        d.p(px(3.))
                            .bg(surface)
                            .shadow_md()
                            .border_1()
                            .border_color(rim)
                    })
                    .child(tab("threads-tab", "Threads", Screen::List, Icon::Threads))
                    .when(self.tab_visible(&Screen::Projects), |d| {
                        d.child(tab(
                            "projects",
                            "Projects",
                            Screen::Projects,
                            Icon::Projects,
                        ))
                    })
                    .when(self.tab_visible(&Screen::Usage), |d| {
                        d.child(tab("usage", "Usage", Screen::Usage, Icon::Usage))
                    })
                    .child(tab(
                        "settings",
                        "Settings",
                        Screen::Settings,
                        Icon::Settings,
                    )),
            )
            .child(
                div()
                    .id("new-thread")
                    .debug_selector(|| "new-thread".into())
                    .block_mouse_except_scroll()
                    .size(px(TAB_BAR_HEIGHT))
                    .flex_none()
                    .rounded_full()
                    .role(gpui::Role::Button)
                    .aria_label(self.local("New chat"))
                    .when(glass, |d| {
                        d.child(Layer::Compose { light, tint: ink }.element())
                    })
                    .when(!glass, |d| {
                        d.bg(surface)
                            .shadow_md()
                            .border_1()
                            .border_color(rim)
                            .child(Icon::Compose.render().size(px(24.)).text_color(rgb(ink)))
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.tab_pressed(COMPOSE, window, cx);
                    })),
            )
    }

    pub(super) fn add_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.url.update(cx, |input, cx| input.clear(window, cx));
        self.token.update(cx, |input, cx| input.clear(window, cx));
        self.status = Status::Idle;
        self.navigate(Screen::Connect, window, cx);
        window.focus(&self.url.focus_handle(cx), cx);
        window.request_virtual_keyboard();
    }

    pub(super) fn disconnect(&mut self, owner: Owner, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(env) = self.environments.iter().find(|env| env.id == owner)
            && !self.servers.remember(&env.base, false)
        {
            self.save_warning = Some("Could not save the disconnect for the next launch.".into());
        }
        self.remove_environment(owner, cx);
        if self.environments.is_empty() {
            self.add_environment(window, cx);
        }
        cx.notify();
    }

    pub(super) fn navigation_screen(
        &self,
        screen: &Screen,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let choosing = *screen == Screen::ChooseProject;
        let title = match screen {
            Screen::Projects => "Projects",
            Screen::ChooseProject => "Choose a project",
            _ => unreachable!(),
        };
        let mut body = div()
            .id("navigation-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .pb(px(TAB_BAR_HEIGHT + 32.));
        if !choosing {
            body = body.child(
                action("all-projects", "All projects")
                    .on_click(cx.listener(|this, _, _, cx| this.select(this.filter, None, cx))),
            );
        }
        let mut count = 0;
        for e in self.scoped() {
            if choosing && !(e.access.read && e.access.operate) {
                continue;
            }
            let owner = e.id;
            body = body.child(
                div()
                    .pt_2()
                    .text_color(rgb(MUTED))
                    .truncate()
                    .child(e.base.clone()),
            );
            let mut counts = std::collections::HashMap::new();
            for row in &e.rows {
                *counts.entry(&row.project_id).or_insert(0usize) += 1;
            }
            let grouping = if choosing {
                settings::Grouping::Separate
            } else {
                self.settings.prefs.grouping
            };
            for group in grouping.groups(&e.projects) {
                let p = group[0];
                count += 1;
                let id = p.id.clone();
                let n: usize = group
                    .iter()
                    .filter_map(|member| counts.get(&member.id))
                    .sum();
                body = body.child(
                    div()
                        .id(format!("project-{owner}-{id}"))
                        .debug_selector(|| format!("project-{owner}-{id}"))
                        .flex()
                        .items_center()
                        .min_h(px(48.))
                        .gap_2()
                        .p_3()
                        .rounded_lg()
                        .bg(rgb(PANEL))
                        .text_color(rgb(TEXT))
                        .flex_none()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().child(p.title.clone()))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(MUTED))
                                        .truncate()
                                        .child(if group.len() > 1 {
                                            format!("{} checkouts", group.len())
                                        } else if p.root.is_empty() {
                                            id.clone()
                                        } else {
                                            p.root.clone()
                                        }),
                                ),
                        )
                        .child(div().text_color(rgb(MUTED)).child(n.to_string()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if choosing {
                                this.begin_thread(owner, id.clone(), cx);
                            } else {
                                this.select(Some(owner), Some(id.clone()), cx);
                            }
                        })),
                );
            }
        }
        if count == 0 {
            body = body.child(label("No projects available"));
        }
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_4()
                    .child(
                        action("nav-back", "Back")
                            .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
                    )
                    .child(
                        div()
                            .text_size(px(23.))
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    ),
            )
            .child(body)
    }

    pub(super) fn refresh_search(&mut self, cx: &mut Context<Self>) {
        self.list_dirty = true;
        self.generation += 1;
        self.search_task = None;
        let query = self
            .search
            .as_ref()
            .map(|input| input.read(cx).text())
            .filter(|query| search::payload(query).is_some());
        // Include the debounce in the pending state so typing never flashes "No results".
        for e in &mut self.environments {
            if !query
                .as_deref()
                .is_some_and(|query| e.results.stands_in_for(query))
            {
                e.results = Results::default();
            }
            e.search_status =
                if query.is_some() && e.access.read && self.filter.is_none_or(|id| id == e.id) {
                    SearchStatus::Pending
                } else {
                    SearchStatus::Ready
                };
        }
        let waiting = self
            .environments
            .iter()
            .any(|e| e.search_status == SearchStatus::Pending);
        self.inbox.search_changed(waiting);
        let Some(query) = query else {
            return;
        };
        let generation = self.generation;
        self.search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = this.update(cx, |app, cx| {
                if generation != app.generation {
                    return;
                }
                for e in &mut app.environments {
                    if e.search_status != SearchStatus::Pending {
                        continue;
                    }
                    let command = Command::Search {
                        generation,
                        query: query.clone(),
                        projects: app
                            .project
                            .as_deref()
                            .map(|id| {
                                let grouping = app.settings.prefs.grouping;
                                let mut ids: Vec<_> = grouping
                                    .members(&e.projects, id)
                                    .into_iter()
                                    .map(str::to_owned)
                                    .collect();
                                ids.sort();
                                ids
                            })
                            .filter(|ids: &Vec<_>| !ids.is_empty()),
                    };
                    if app.commands.try_send((e.id, command)).is_err() {
                        e.search_status = SearchStatus::Failed;
                        cx.notify();
                    }
                }
            });
        }));
    }

    pub(super) fn remember_query(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self.search.as_ref().map(|input| input.read(cx).text()) else {
            return;
        };
        if !query.trim().is_empty() {
            self.settings.prefs.searches.remember(&query);
            self.save_preferences(cx);
        }
    }

    pub(super) fn recent(&self, cx: &mut Context<Self>) -> gpui::Div {
        let recent = div().px_4();
        let queries = self.settings.prefs.searches.entries();
        if queries.is_empty() {
            return recent;
        }
        let p = self.settings.prefs.appearance.palette();
        let clear = self.local("Clear search history");
        let mut list = div()
            .id("recent")
            .max_h(px(154.))
            .overflow_y_scroll()
            .restrict_scroll_to_axis();
        for (i, query) in queries.iter().enumerate() {
            let text = query.clone();
            list = list.child(
                action(format!("recent-{i}"), query.clone()).on_click(cx.listener(
                    move |this, _, window, cx| {
                        if let Some(input) = &this.search {
                            input.update(cx, |field, cx| field.set_text(&text, window, cx));
                            #[cfg(all(target_os = "ios", not(test)))]
                            native_controls::set_query(window, &text);
                        }
                    },
                )),
            );
        }
        recent
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(14.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(p.muted))
                            .child(self.local("Recent searches")),
                    )
                    .child(
                        super::controls::row_button("clear-search-history", clear.clone().into())
                            .px_0()
                            .text_color(rgb(p.accent))
                            .child(clear)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.prefs.searches.clear();
                                this.save_preferences(cx);
                            })),
                    ),
            )
            .child(list)
    }
}
