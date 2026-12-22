use super::*;
use crate::icons::Icon;
use gpui::{AnimationExt, Div, Role, SpringAnimation, SpringConfig, SpringPlayback, svg};

pub(super) const WORDMARK: &[u8] = include_bytes!(
    "../../../mobile-nitro/ios/ReactNitro/Assets.xcassets/T3Wordmark.imageset/wordmark.svg"
);

impl App {
    pub(super) fn thread_header(&self, query: &str, cx: &Context<Self>) -> Div {
        #[cfg(all(target_os = "ios", not(test)))]
        if self.shows_native_thread_controls() && native_controls::supports_search() {
            return native_controls::header(
                self.settings.prefs.appearance.is_light(),
                self.local("Search threads"),
                self.local("Chats"),
                self.search.as_ref().map(|_| query.to_owned()),
            );
        }
        let p = self.settings.prefs.appearance.palette();
        let ink = rgb(p.text);
        let surface = || {
            div()
                .flex()
                .items_center()
                .h(px(44.))
                .rounded_full()
                .bg(ink.opacity(0.125))
                .border_1()
                .border_color(ink.opacity(0.08))
        };
        let button = |id: &'static str, label: &str, icon: Icon| {
            surface()
                .id(id)
                .debug_selector(|| id.into())
                .role(Role::Button)
                .aria_label(self.local(label))
                .flex_none()
                .w(px(44.))
                .justify_center()
                .child(icon.render().size(px(24.)).text_color(ink))
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(44.))
            .mb(px(6.))
            .px(px(20.));
        let title = div()
            .id("thread-title")
            .role(Role::Heading)
            .aria_label("T3 Code")
            .flex()
            .flex_1()
            .items_center()
            .gap(px(5.))
            .child(svg().data(WORDMARK).w(px(25.)).h(px(15.)).text_color(ink))
            .child(
                div()
                    .text_size(px(21.))
                    .font_weight(crate::MEDIUM)
                    .text_color(rgb(p.muted))
                    .child("Code"),
            )
            .child(
                div()
                    .rounded_full()
                    .px(px(5.))
                    .py(px(2.))
                    .bg(rgb(p.panel))
                    .text_color(rgb(p.muted))
                    .text_size(px(9.))
                    .line_height(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .child("BETA"),
            );
        let field = if let Some(input) = self.search.clone() {
            let focus = input.focus_handle(cx);
            surface()
                .id("thread-search")
                .debug_selector(|| "thread-search".into())
                .role(Role::SearchInput)
                .aria_label(self.local("Search threads"))
                .min_w_0()
                .overflow_hidden()
                .pl(px(13.))
                .gap(px(9.))
                .on_click(move |_, window, cx| {
                    window.focus(&focus, cx);
                    window.request_virtual_keyboard();
                })
                .child(
                    Icon::Search
                        .render()
                        .size(px(17.))
                        .flex_none()
                        .text_color(ink),
                )
                .child(div().flex_1().min_w_0().h_full().child(input.clone()))
                .when(query.is_empty(), |d| d.pr(px(12.)))
                .when(!query.is_empty(), |d| {
                    d.child(
                        div()
                            .id("clear-search")
                            .debug_selector(|| "clear-search".into())
                            .role(Role::Button)
                            .aria_label(self.local("Clear search"))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(px(44.))
                            .h_full()
                            .child(
                                div()
                                    .size(px(18.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgb(p.muted))
                                    .child(
                                        Icon::Close.render().size(px(13.)).text_color(rgb(p.bg)),
                                    ),
                            )
                            .on_click(move |_, window, cx| {
                                input.update(cx, |field, cx| field.clear(window, cx));
                                window.focus(&input.focus_handle(cx), cx);
                                window.request_virtual_keyboard();
                            }),
                    )
                })
        } else {
            button("find", "Search threads", Icon::Search)
                .justify_start()
                .pl(px(9.))
                .on_click(cx.listener(|this, _, window, cx| this.start_search(window, cx)))
        };
        let cancel = self.search.as_ref().map(|_| {
            button("cancel-search", "Cancel", Icon::Close)
                .absolute()
                .right_0()
                .top_0()
                .on_click(cx.listener(|this, _, window, cx| this.cancel_search(window, cx)))
        });
        // Keep one spring mounted across taps. A restored search mounts at its target.
        let mut spring =
            SpringAnimation::new(SpringConfig::new(900., 60., 1.)).to(self.search.is_some());
        if self.transition.is_some()
            || self.thread_menu.is_some()
            || self.swipe.has_menu()
            || crate::phone::reduce_motion()
        {
            spring = spring.playback(SpringPlayback::Completed);
        }
        header.child(
            div()
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .with_spring("thread-search-expansion", spring, move |row, phase| {
                    let t = phase.clamp(0.0..=1.0).0;
                    row.when(t < 1., |row| {
                        row.child(
                            title
                                .min_w_0()
                                .overflow_hidden()
                                .flex_grow(1. - t)
                                .opacity((1. - 2. * t).max(0.)),
                        )
                    })
                    .when_some(cancel, |row, cancel| row.child(cancel.opacity(t)))
                    .child(field.flex_basis(px(44.)).flex_grow(t).mr(px(56. * t)))
                }),
        )
    }
}
