use super::*;
use crate::net::activity::Link;

impl App {
    /// The current title of the thread that a row points at.
    pub(super) fn linked_title(&self, activity: &Activity) -> Option<String> {
        let link = activity.link.as_ref()?;
        let known = self.known_thread(link.environment.as_deref(), &link.thread);
        let title = known
            .map(|(_, title)| title.trim().to_owned())
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| link.title.clone());
        (!title.is_empty()).then_some(title)
    }

    pub(super) fn thread_link(
        &self,
        id: &str,
        link: &Link,
        title: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<Div>> {
        self.known_thread(link.environment.as_deref(), &link.thread)?;
        let p = self.settings.prefs.appearance.palette();
        let link = link.clone();
        let id = format!("open-thread-{id}");
        Some(
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .role(gpui::Role::Link)
                .aria_label(self.local("Open thread {title}").replace("{title}", title))
                .flex_none()
                .size(px(24.5))
                .rounded(px(5.25))
                .flex()
                .items_center()
                .justify_center()
                .active(|d| d.bg(rgb(p.subtle)))
                .child(crate::icons::feed("arrow.up.right", 12., p.tertiary))
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    app.open_linked(&link, cx);
                })),
        )
    }

    pub(super) fn open_linked(&mut self, link: &Link, cx: &mut Context<Self>) {
        crate::phone::selection_tick();
        self.open_known_thread(link.environment.as_deref(), &link.thread, cx);
    }
}
