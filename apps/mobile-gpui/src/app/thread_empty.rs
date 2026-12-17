use super::*;

impl App {
    fn thread_empty_labels(&self, query: &str) -> (String, String) {
        if !query.trim().is_empty() {
            let (title, detail) = if self
                .scoped()
                .any(|e| e.search_status == SearchStatus::Pending)
            {
                (
                    "Searching thread messages…",
                    "Looking for \"{query}\" in messages.",
                )
            } else if self
                .scoped()
                .any(|e| e.search_status == SearchStatus::Failed)
            {
                (
                    "Search failed",
                    "Couldn't search messages for \"{query}\". Change the search to try again.",
                )
            } else {
                ("No results", "No threads matching \"{query}\".")
            };
            return (
                self.local(title),
                self.local(detail).replace("{query}", query),
            );
        }

        let (name, detail) = if let Some(name) = self.filtered_project_name() {
            (name, "Choose another project or create a new task.")
        } else if let Some(name) = self.filtered_environment_name() {
            (name, "Choose another environment or create a new task.")
        } else {
            return (
                self.local("No threads yet"),
                self.local("Create a task to start a new coding session."),
            );
        };
        (
            self.local("No threads in {name}").replace("{name}", name),
            self.local(detail),
        )
    }

    pub(super) fn thread_empty(&self, query: &str) -> impl IntoElement {
        let appearance = &self.settings.prefs.appearance;
        let p = appearance.palette();
        let scale = appearance.text_size() / 16.;
        let detail_size = (14. * scale).round();
        let (title, detail) = self.thread_empty_labels(query);
        div()
            .id("thread-empty-scroll")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .pb(px(TAB_BAR_HEIGHT + 24.))
            .child(
                div()
                    .id("thread-empty")
                    .debug_selector(|| "thread-empty".into())
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .rounded(px(22.))
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.card))
                    // Mobile's p-5 and mt-2 use a 14-point rem in Metro.
                    .p(px(17.5))
                    .gap(px(7.))
                    .child(
                        div()
                            .id("thread-empty-title")
                            .role(gpui::Role::Heading)
                            .aria_label(title.clone())
                            .min_w_0()
                            .text_size(px((18. * scale).round()))
                            .line_height(px((23. * scale).round()))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(p.text))
                            .child(title),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(detail_size))
                            .line_height(px(detail_size * 1.625))
                            .text_color(rgb(p.muted))
                            .child(detail),
                    ),
            )
    }
}
