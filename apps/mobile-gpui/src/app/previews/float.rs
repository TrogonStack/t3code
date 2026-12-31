//! The small live page that shows when the agent reveals a browser tab.
use super::super::*;
use super::State;
use super::bridge::{self, Page};
use super::stream::{Phase, Source, Stream};
use crate::previews::address;
use gpui::{Div, Pixels};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) struct Float {
    page: Page,
    pub(super) tab: String,
    pub(super) stream: Stream,
    /// The width of the page for every unit of height.
    aspect: f32,
    shown: Value,
}

const LONGEST: f32 = 184.;

fn size(aspect: f32) -> (f32, f32) {
    let aspect = aspect.clamp(0.5, 2.);
    let width = if aspect >= 1. {
        LONGEST
    } else {
        (LONGEST * aspect).round()
    };
    (width, (width / aspect).round())
}

impl State {
    pub(super) fn floats(&self, page: u64) -> bool {
        self.float
            .as_ref()
            .is_some_and(|float| float.page.id == page)
    }
}

impl App {
    /// Shows a tab the agent has just revealed, unless the browser already fills the screen.
    pub(super) fn reveal_tab(&mut self, cx: &mut Context<Self>) {
        let Some(watch) = &mut self.previews.watch else {
            return;
        };
        let revealed = watch.reveals.next(&watch.tabs.list);
        let gone = self
            .previews
            .float
            .as_ref()
            .is_some_and(|float| watch.tabs.find(&float.tab).is_none());
        if gone {
            self.previews.float = None;
        }
        let Some(tab) = revealed.filter(|_| self.previews.open.is_none()) else {
            return;
        };
        if self
            .previews
            .float
            .as_ref()
            .is_some_and(|float| float.tab == tab)
        {
            return;
        }
        let page = Page::new(cx);
        let source = Source::Tab {
            id: tab.clone(),
            touch: false,
        };
        let mut stream = Stream::new(page.id, source);
        stream.phase = Phase::Off;
        self.previews.float = Some(Float {
            page,
            tab,
            stream,
            aspect: 1.6,
            shown: Value::Null,
        });
    }

    /// Streams only while the thread itself is what the person looks at.
    pub(super) fn float_frame(&mut self, cx: &mut Context<Self>) {
        let Some(float) = &self.previews.float else {
            return;
        };
        let live = !self.previews.away
            && self.previews.open.is_none()
            && !self.covers_thread()
            && matches!(self.face(), Screen::Thread { .. });
        let page = float.page.id;
        match (live, float.stream.phase == Phase::Off) {
            (true, true) => self.start_stream(page, Duration::ZERO, cx),
            (false, false) => {
                if let Some(float) = &mut self.previews.float {
                    float.stream.halt(Phase::Off);
                }
            }
            _ => {}
        }
        let Some(view) = self.float_model() else {
            return;
        };
        if let Some(float) = &mut self.previews.float
            && float.shown != view
        {
            bridge::send(page, &view);
            float.shown = view;
        }
    }

    fn float_model(&self) -> Option<Value> {
        let float = self.previews.float.as_ref()?;
        let watch = self.previews.watch.as_ref()?;
        let tab = watch.tabs.find(&float.tab)?;
        let base = &self
            .environments
            .iter()
            .find(|env| env.id == watch.key.owner)?
            .base;
        let name = Some(tab.name()).filter(|name| !name.is_empty());
        let name = name.unwrap_or_else(|| self.local("New tab"));
        let phase = &float.stream.phase;
        let mut view = json!({
            "type": "float",
            "spin": matches!(phase, Phase::Access | Phase::Connecting),
            "cover": *phase != Phase::Streaming,
            "open": self.local("Open browser, {title}").replace("{title}", &name),
            "hint": self.local("Opens the browser tab full screen"),
            "close": self.local("Close floating preview"),
            "pdf": tab.loaded.then(|| address::pdf(&tab.url, base)).flatten(),
        });
        self.dress_view(&mut view);
        Some(view)
    }

    pub(super) fn float_event(
        &mut self,
        event: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let float = self.previews.float.take();
        if event["id"] == "open"
            && let Some(float) = float
        {
            self.open_browser(Some(&float.tab), window, cx);
        }
        cx.notify();
    }

    pub(super) fn float_sized(&mut self, page: u64, viewport: &Value) {
        let (width, height) = (viewport["width"].as_f64(), viewport["height"].as_f64());
        if let (Some(width), Some(height)) = (width, height)
            && let Some(float) = &mut self.previews.float
            && float.page.id == page
            && width > 0.
            && height > 0.
        {
            float.aspect = (width / height) as f32;
        }
    }

    pub(super) fn drop_float(&mut self, page: u64) {
        if self.previews.floats(page) {
            self.previews.float = None;
        }
    }

    pub(in crate::app) fn float_view(&self, top: Pixels) -> Option<Div> {
        let float = self.previews.float.as_ref()?;
        if float.stream.phase == Phase::Off {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        let (width, height) = size(float.aspect);
        Some(
            div()
                .debug_selector(|| "browser-float".into())
                .occlude()
                .absolute()
                .right(px(10.5))
                .top(top + px(8.))
                .w(px(width))
                .h(px(height))
                .rounded(px(14.))
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.bg))
                .shadow(vec![gpui::BoxShadow {
                    color: appearance::tint(0, 0.2).into(),
                    offset: gpui::point(px(0.), px(4.)),
                    blur_radius: px(6.),
                    spread_radius: px(-1.),
                    inset: false,
                }])
                .child(bridge::place(float.page.id).size_full()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_small_page_keeps_its_shape_within_bounds() {
        assert_eq!(size(1.6), (184., 115.));
        assert_eq!(size(375. / 667.), (103., 183.));
        assert_eq!(size(9.), (184., 92.));
    }
}
