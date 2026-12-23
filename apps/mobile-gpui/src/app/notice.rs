use super::*;
use crate::icons;

pub(super) struct Notice {
    pub(super) id: &'static str,
    pub(super) symbol: &'static str,
    pub(super) danger: bool,
    pub(super) text: String,
    pub(super) dismiss: &'static str,
}

impl App {
    /// A dismissible message floating above the composer.
    pub(super) fn notice(
        &self,
        notice: Notice,
        cx: &Context<Self>,
        dismiss: impl Fn(&mut Self) + 'static,
    ) -> gpui::Div {
        let p = self.settings.prefs.appearance.palette();
        let tint = if notice.danger { p.danger } else { p.tertiary };
        let id = notice.id;
        div().px(px(2.)).pb(px(10.5)).child(
            div()
                .debug_selector(move || id.into())
                .occlude()
                .p(px(14.))
                .rounded(px(20.))
                .border_1()
                .border_color(rgb(if p.light { 0xffffff } else { 0x3c3c3d }))
                .bg(rgb(if p.light { 0xfcfcfc } else { 0x292929 }))
                .shadow(vec![gpui::BoxShadow {
                    color: appearance::tint(0, if p.light { 0.15 } else { 0.35 }).into(),
                    offset: gpui::point(px(0.), px(6.)),
                    blur_radius: px(28.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .flex()
                .items_start()
                .gap(px(10.5))
                .child(div().flex_none().pt(px(1.75)).child(match notice.symbol {
                    "arrow.clockwise" => icons::refresh(16., tint),
                    name => icons::feed(name, 16., tint),
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .text_color(rgb(p.text))
                        .child(notice.text),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("{id}-dismiss")))
                        .debug_selector(move || format!("{id}-dismiss"))
                        .role(gpui::Role::Button)
                        .aria_label(self.local(notice.dismiss))
                        .flex_none()
                        .size(px(41.))
                        .m(px(-10.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .active(|d| d.opacity(0.6))
                        .child(icons::feed("xmark", 14., p.tertiary))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            dismiss(app);
                            cx.notify();
                        })),
                ),
        )
    }

    pub(super) fn composer_notices(&self, cx: &Context<Self>) -> Vec<gpui::Div> {
        let fresh = (self.starts_fresh() && self.may_start_fresh()).then(|| {
            let notice = Notice {
                id: "fresh-session",
                symbol: "arrow.clockwise",
                danger: false,
                text: self.local("Your next message starts a fresh session. The agent won't see earlier messages in this thread."),
                dismiss: "Keep the current session",
            };
            self.notice(notice, cx, Self::keep_session)
        });
        let error = self.send_error.clone().map(|text| {
            let notice = Notice {
                id: "composer-error",
                symbol: "exclamationmark.circle",
                danger: true,
                text,
                dismiss: "Dismiss error",
            };
            self.notice(notice, cx, |app| app.send_error = None)
        });
        fresh
            .into_iter()
            .chain(self.mode_notice(cx))
            .chain(error)
            .collect()
    }
}
