//! The logos that stand in for the symbol of a tool call.
use super::*;
use crate::net::activity::Logo;
use gpui::{ObjectFit, img};

impl App {
    /// The symbol stays until the logo is there, and for good when it cannot load.
    pub(super) fn logo_or(&mut self, logo: Option<&Logo>, symbol: Div, cx: &Context<Self>) -> Div {
        let Some(logo) = logo else {
            return symbol;
        };
        let light = self.settings.prefs.appearance.is_light();
        let image = self.logo(if light { &logo.light } else { &logo.dark }, light, cx);
        div()
            .size(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .map(|d| match image {
                Some(image) => d.child(
                    img(image)
                        .size(px(14.))
                        .rounded(px(3.))
                        .object_fit(ObjectFit::Contain)
                        .when(!light, |d| d.opacity(0.7)),
                ),
                None => d.child(symbol),
            })
    }
}
