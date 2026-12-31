use super::sheet::round_button;
use super::*;
use crate::app::popup::{Item, Kind};
use gpui::Div;

const BAR: f32 = 48.7;
const ABOVE_KEYBOARD: f32 = 9.;
const ABOVE_EDGE: f32 = 28.;

impl App {
    /// Distance from the bottom of the screen to the floating search bar.
    fn toolbar_gap(&self, window: &Window) -> f32 {
        let keyboard = f32::from(window.insets().ime.bottom);
        if keyboard > 0. {
            keyboard + ABOVE_KEYBOARD
        } else {
            ABOVE_EDGE
        }
    }

    pub(super) fn settings_bottom(&self, window: &Window) -> f32 {
        self.toolbar_gap(window) + BAR + 12.
    }

    pub(super) fn settings_toolbar(&self, window: &Window, cx: &Context<Self>) -> Option<Div> {
        let sheet = self.thread_settings.sheet.as_ref()?;
        let p = self.settings.prefs.appearance.palette();
        let typing = window.insets().ime.bottom > px(0.);
        let bar = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(self.toolbar_gap(window)))
            .h(px(BAR))
            .flex()
            .items_center();
        let query = !sheet.search.read(cx).text().is_empty();
        let pill = div()
            .id("settings-search")
            .debug_selector(|| "settings-search".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded_full()
            .occlude()
            .bg(rgb(if p.light { 0xffffff } else { 0x2a2a2a }))
            .border_1()
            .border_color(rgb(if p.light { 0xe4e4e7 } else { 0x3c3c3d }))
            .pl(px(14.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(17.))
            .line_height(px(22.))
            .child(icons::feed("magnifyingglass", 19., p.text))
            .child(div().flex_1().min_w_0().child(sheet.search.clone()))
            .when(query, |pill| {
                pill.child(
                    div()
                        .id("settings-clear-search")
                        .debug_selector(|| "settings-clear-search".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Clear model search"))
                        .size(px(40.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::feed("xmark.circle.fill", 18., p.muted))
                        .on_click(
                            cx.listener(|app, _, window, cx| app.clear_settings_search(window, cx)),
                        ),
                )
            })
            .on_click(cx.listener(|app, _, window, cx| {
                if let Some(sheet) = &app.thread_settings.sheet {
                    let focus = sheet.search.read(cx).focus_handle(cx);
                    window.focus(&focus, cx);
                }
            }));
        if typing {
            let cancel = round_button("settings-cancel-search", self.local("Cancel"), p)
                .relative()
                .size(px(BAR))
                .flex_none()
                .occlude()
                .child(icons::feed("xmark", 20., p.text))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.clear_settings_search(window, cx);
                    window.dismiss_virtual_keyboard();
                    window.blur(cx);
                }));
            return Some(bar.px(px(8.)).gap(px(11.)).child(pill).child(cancel));
        }
        let symbol = if sheet.filtered() {
            "line.3.horizontal.decrease.circle.fill"
        } else {
            "line.3.horizontal.decrease"
        };
        let filter = self.opens_popup(
            round_button("settings-filters", self.local("Model filters"), p)
                .size(px(BAR))
                .flex_none()
                .occlude()
                .child(icons::feed(symbol, 21., p.text)),
            Kind::ModelFilters,
            false,
            cx,
        );
        Some(bar.px(px(28.)).gap(px(18.6)).child(filter).child(pill))
    }

    fn clear_settings_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sheet) = &self.thread_settings.sheet {
            sheet
                .search
                .clone()
                .update(cx, |field, cx| field.clear(window, cx));
        }
        self.narrow(cx);
    }

    pub(in crate::app) fn filter_items(&self) -> Vec<Item> {
        let Some(sheet) = &self.thread_settings.sheet else {
            return vec![];
        };
        let mut items = vec![
            Item::choice(
                "favorites-only",
                self.local("Favorites only"),
                sheet.favorites_only,
            ),
            Item::menu("provider", self.local("Provider"), self.provider_items()),
        ];
        let mut entries = sheet.groups.iter().flat_map(|group| &group.entries);
        if entries.any(|entry| entry.legacy) {
            items.push(Item::choice(
                "show-legacy",
                self.local("Show legacy models"),
                sheet.legacy,
            ));
        }
        items
    }

    pub(in crate::app) fn provider_items(&self) -> Vec<Item> {
        let Some(sheet) = &self.thread_settings.sheet else {
            return vec![];
        };
        let all = Item::choice(
            "all-providers",
            self.local("All providers"),
            sheet.provider.is_none(),
        );
        let each = sheet.groups.iter().map(|group| {
            Item::choice(
                format!("provider:{}", group.instance),
                group.label.clone(),
                sheet.provider.as_ref() == Some(&group.instance),
            )
        });
        std::iter::once(all).chain(each).collect()
    }

    pub(in crate::app) fn choose_filter(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.thread_settings.sheet else {
            return;
        };
        match id {
            "favorites-only" => sheet.favorites_only = !sheet.favorites_only,
            "show-legacy" => sheet.legacy = !sheet.legacy,
            _ => sheet.provider = id.strip_prefix("provider:").map(str::to_owned),
        }
        self.narrow(cx);
    }
}
