use super::*;
use std::time::Duration;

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
        .child(div().flex_1().min_w_0().truncate().child(title.into()))
}

impl App {
    pub(super) fn scoped(&self) -> impl Iterator<Item = &Environment> {
        self.environments
            .iter()
            .filter(|e| self.filter.is_none_or(|id| id == e.id))
    }

    fn select(&mut self, owner: Option<Owner>, project: Option<String>, cx: &mut Context<Self>) {
        self.filter = owner;
        self.project = project;
        self.screen = Screen::List;
        self.list_scroll.set_offset(Default::default());
        cx.notify();
    }

    fn navigate(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() {
            self.cancel_search(window, cx);
        }
        self.screen = screen;
        cx.notify();
    }

    pub(super) fn tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab =
            |id: &'static str, title: &'static str, screen: Screen| {
                div()
                    .id(id)
                    .debug_selector(|| id.to_owned())
                    .flex_1()
                    .h_full()
                    .flex()
                    .justify_center()
                    .items_center()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if self.screen == screen { TEXT } else { MUTED }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.navigate(screen.clone(), window, cx)
                    }))
                    .child(title)
            };
        div()
            .absolute()
            .left_4()
            .right_4()
            .bottom_3()
            .h(px(TAB_BAR_HEIGHT))
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .px_2()
                    .rounded_full()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(LINE))
                    .child(tab("threads-tab", "Threads", Screen::List))
                    .child(tab("projects", "Projects", Screen::Projects))
                    .child(tab("settings", "Settings", Screen::Settings)),
            )
            .when(
                self.scoped().any(|e| e.access.operate && e.access.read),
                |d| {
                    d.child(
                        div()
                            .id("new-thread")
                            .debug_selector(|| "new-thread".into())
                            .size(px(TAB_BAR_HEIGHT))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(ACCENT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(28.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.navigate(Screen::ChooseProject, window, cx);
                                if let (Some(owner), Some(id)) = (this.filter, this.project.clone())
                                {
                                    this.begin_thread(owner, id, cx);
                                }
                            }))
                            .child("+"),
                    )
                },
            )
    }

    pub(super) fn filter_button(&self, project: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, title, screen) = if project {
            let title = self
                .project
                .as_ref()
                .map(|id| {
                    self.scoped()
                        .flat_map(|e| &e.projects)
                        .find(|p| &p.id == id)
                        .map_or("Project unavailable", |p| p.title.as_str())
                })
                .unwrap_or("All projects");
            ("filter-project", title, Screen::Projects)
        } else {
            let title =
                self.filter
                    .and_then(|_| self.scoped().next())
                    .map_or("All environments", |e| {
                        e.base
                            .split_once("://")
                            .map_or(e.base.as_str(), |(_, host)| host)
                    });
            ("filter-environment", title, Screen::Environments)
        };
        action(id, title)
            .min_w_0()
            .flex_1()
            .text_size(px(13.))
            .gap_1()
            .child(label("⌄"))
            .on_click(
                cx.listener(move |this, _, window, cx| this.navigate(screen.clone(), window, cx)),
            )
    }

    fn add_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.url.update(cx, |input, cx| input.clear(window, cx));
        self.token.update(cx, |input, cx| input.clear(window, cx));
        self.status = Status::Idle;
        self.navigate(Screen::Connect, window, cx);
        window.focus(&self.url.focus_handle(cx), cx);
        window.request_virtual_keyboard();
    }

    fn disconnect(&mut self, owner: Owner, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.commands.try_send((owner, Command::Disconnect));
        self.environments.retain(|e| e.id != owner);
        if self.filter == Some(owner) {
            self.project = None;
            self.filter = None;
        }
        if self.environments.is_empty() {
            self.add_environment(window, cx);
        }
        cx.notify();
    }

    pub(super) fn navigation_screen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let choosing = self.screen == Screen::ChooseProject;
        let title = match self.screen {
            Screen::Environments => "Environments",
            Screen::Projects => "Projects",
            Screen::ChooseProject => "Choose a project",
            _ => "Settings",
        };
        let mut body = div()
            .id("navigation-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .pb(px(TAB_BAR_HEIGHT + 32.));
        if matches!(self.screen, Screen::Projects | Screen::ChooseProject) {
            if !choosing {
                body = body
                    .child(action("all-projects", "All projects").on_click(
                        cx.listener(|this, _, _, cx| this.select(this.filter, None, cx)),
                    ));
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
                for p in &e.projects {
                    count += 1;
                    let id = p.id.clone();
                    let n = counts.get(&id).copied().unwrap_or_default();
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
                                            .child(if p.root.is_empty() {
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
        } else {
            let settings = self.screen == Screen::Settings;
            if !settings {
                body = body.child(
                    action("all-environments", "All environments")
                        .on_click(cx.listener(|this, _, _, cx| this.select(None, None, cx))),
                );
            } else {
                body = body.child(label("Connected environments"));
            }
            for e in &self.environments {
                let owner = e.id;
                let status = match e.status {
                    Status::Connected if e.access.operate && e.access.read => "Can send",
                    Status::Connected if e.access.read => "Read only",
                    Status::Connected => "Access unavailable",
                    Status::Connecting => "Connecting",
                    _ => "Offline",
                };
                body = body.child(
                    action(format!("environment-{owner}"), e.base.clone())
                        .flex_none()
                        .child(label(status))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.select(Some(owner), None, cx)),
                        ),
                );
                if settings {
                    body = body.child(
                        div()
                            .flex()
                            .justify_between()
                            .child(
                                action(format!("disconnect-{owner}"), "Disconnect")
                                    .text_color(rgb(ERROR))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.disconnect(owner, window, cx)
                                    })),
                            )
                            .when(!e.history.entries().is_empty(), |d| {
                                d.child(
                                    action(format!("clear-history-{owner}"), "Clear searches")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(e) =
                                                this.environments.iter_mut().find(|e| e.id == owner)
                                            {
                                                e.history.clear();
                                                cx.notify();
                                            }
                                        })),
                                )
                            }),
                    );
                }
            }
            body = body.child(
                action("add-environment", "Add environment")
                    .text_color(rgb(0x87baff))
                    .on_click(cx.listener(|this, _, window, cx| this.add_environment(window, cx))),
            );
            if settings {
                body = body.child(label("Disconnect keeps the saved pairing on this device."));
            }
        }
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_back_gesture(
                cx.listener(|this, event: &gpui::BackGestureEvent, window, cx| {
                    if event.phase == BackGesturePhase::Committed {
                        this.back(window, cx);
                    }
                }),
            )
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
            .child(self.tabs(cx))
    }

    pub(super) fn refresh_search(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.search_task = None;
        for e in &mut self.environments {
            e.results = Results::default();
            e.search_failed = false;
        }
        let Some(input) = self.search.as_ref() else {
            return;
        };
        let query = input.read(cx).text();
        if search::payload(&query).is_none() {
            return;
        }
        let generation = self.generation;
        self.search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = this.update(cx, |app, _| {
                if generation != app.generation {
                    return;
                }
                for e in app.scoped().filter(|e| e.access.read) {
                    let _ = app.commands.try_send((
                        e.id,
                        Command::Search {
                            generation,
                            query: query.clone(),
                            project: app.project.clone(),
                        },
                    ));
                }
            });
        }));
    }

    pub(super) fn remember_query(&mut self, cx: &mut Context<Self>) {
        if let Some(input) = &self.search {
            let query = input.read(cx).text();
            for e in &mut self.environments {
                if self.filter.is_none_or(|id| id == e.id) && e.access.read {
                    e.history.remember(&query);
                }
            }
        }
    }

    pub(super) fn recent(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut recent = div()
            .id("recent")
            .max_h(px(154.))
            .overflow_y_scroll()
            .px_4();
        if let Some(e) = self.scoped().next().filter(|_| self.scoped().count() == 1) {
            for (i, query) in e.history.entries().iter().enumerate() {
                let text = query.clone();
                recent = recent.child(action(format!("recent-{i}"), query.clone()).on_click(
                    cx.listener(move |this, _, window, cx| {
                        if let Some(input) = &this.search {
                            input.update(cx, |field, cx| field.set_text(&text, window, cx));
                        }
                    }),
                ));
            }
        }
        recent
    }
}
