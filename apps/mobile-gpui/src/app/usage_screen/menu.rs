use super::*;
use crate::icons::Icon;

#[derive(serde::Serialize)]
struct OptionRow {
    id: String,
    label: String,
    subtitle: Option<String>,
    selected: bool,
}

impl App {
    fn usage_options(&self) -> Vec<OptionRow> {
        let mut rows = vec![OptionRow {
            id: "usage-all".into(),
            label: self.local("All environments"),
            selected: self.usage.selected.is_none(),
            subtitle: None,
        }];
        for env in &self.environments {
            rows.push(OptionRow {
                id: format!("usage-server-{}", env.id),
                label: thread_filters::name(env).to_owned(),
                subtitle: self.usage_status(env),
                selected: self.usage.includes(env.id),
            });
        }
        rows
    }

    #[cfg(any(target_os = "ios", test))]
    pub(in crate::app) fn native_usage_options(&self) -> String {
        serde_json::to_string(&self.usage_options()).unwrap_or_else(|_| "[]".into())
    }

    pub(in crate::app) fn choose_usage_option(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.screen != Screen::Usage {
            return;
        }
        self.usage.picker = false;
        cx.notify();
        let next = if id == "usage-all" {
            None
        } else {
            // Reconcile against the live list. UIKit can outlive a disconnected server.
            let Some(owner) = id
                .strip_prefix("usage-server-")
                .and_then(|id| id.parse::<Owner>().ok())
                .filter(|owner| self.environments.iter().any(|e| e.id == *owner))
            else {
                return;
            };
            let mut selected: BTreeSet<_> = self
                .environments
                .iter()
                .filter(|e| self.usage.includes(e.id))
                .map(|e| e.id)
                .collect();
            if !selected.remove(&owner) {
                selected.insert(owner);
            }
            (selected.len() != self.environments.len()).then_some(selected)
        };
        if self.usage.selected == next {
            return;
        }
        let old = std::mem::replace(&mut self.usage.selected, next);
        for env in &self.environments {
            if !self.usage.includes(env.id) {
                self.usage.cancel(env, &self.commands);
            } else if old.as_ref().is_some_and(|ids| !ids.contains(&env.id)) {
                self.usage.restore(env);
                self.usage.request(env, &self.commands, false);
            }
        }
        self.usage.scroll.scroll_to(Default::default());
        self.rebuild_usage();
    }

    #[cfg(all(target_os = "ios", not(test)))]
    pub(in crate::app) fn shows_native_usage_header(&self) -> bool {
        self.screen == Screen::Usage && self.transition.is_none() && !self.usage.picker
    }

    #[cfg(all(target_os = "ios", not(test)))]
    pub(in crate::app) fn shows_native_usage_filter(&self) -> bool {
        self.shows_native_usage_header() && !self.environments.is_empty()
    }

    pub(super) fn usage_filter_button(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let heading = self.local("Filter usage environments");
        let filtered = self.usage.selected.is_some();
        #[cfg(all(target_os = "ios", not(test)))]
        if self.shows_native_usage_filter() {
            return native_controls::usage_filter_button(heading, filtered, p.light);
        }
        div()
            .id("usage-server")
            .debug_selector(|| "usage-server".into())
            .role(gpui::Role::Button)
            .aria_label(heading)
            .aria_expanded(self.usage.picker)
            .size(px(44.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .text_color(rgb(p.text))
            .child(
                Icon::Filter
                    .render()
                    .size(px(24.))
                    .text_color(rgb(p.text))
                    .when(filtered, |d| {
                        d.rounded_full().bg(rgb(p.text)).text_color(rgb(p.bg))
                    }),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.usage.picker = !this.usage.picker;
                this.usage.pull = None;
                cx.notify();
            }))
    }

    pub(in crate::app) fn usage_menu(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let rows = self.usage_options().into_iter().map(|row| {
            let id = row.id;
            let selector = id.clone();
            div()
                .id(id.clone())
                .debug_selector(|| selector)
                .role(gpui::Role::Button)
                .aria_label(row.label.clone())
                .aria_selected(row.selected)
                .flex()
                .min_h(px(44.))
                .items_center()
                .px(px(12.))
                .py(px(6.))
                .gap(px(7.))
                .child(div().w(px(17.)).flex_none().when(row.selected, |d| {
                    d.child(Icon::Check.render().size(px(15.)).text_color(rgb(p.text)))
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(px(16.)).child(row.label))
                        .children(row.subtitle.map(|text| {
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(p.muted))
                                .child(text)
                        })),
                )
                .on_click(cx.listener(move |app, _, _, cx| app.choose_usage_option(&id, cx)))
        });
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("dismiss-usage-menu")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_back_gesture(cx.listener(Self::back_gesture))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.usage.picker = false;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right(px(14.))
                    .max_w(gpui::relative(0.89))
                    .w(px(252.))
                    .max_h(gpui::relative(0.75))
                    .occlude()
                    .flex()
                    .flex_col()
                    .rounded(px(32.))
                    .bg(appearance::tint(p.card, 0.976))
                    .border_1()
                    .border_color(rgb(p.line))
                    .text_color(rgb(p.text))
                    .shadow_lg()
                    .p_2()
                    .child(
                        div()
                            .pl(px(36.))
                            .py(px(7.))
                            .text_size(px(13.))
                            .text_color(rgb(p.muted))
                            .child(self.local("Filter usage environments")),
                    )
                    .child(
                        div()
                            .id("usage-servers")
                            .min_h_0()
                            .overflow_y_scroll()
                            .restrict_scroll_to_axis()
                            .children(rows),
                    ),
            )
    }
}
