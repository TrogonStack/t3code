//! The sheet every card and banner opens its details in. It stands at two heights and follows the finger.
use super::*;
use crate::app::context_sheet::{CLOSE_AT, EXPAND_AT, HEADER, Stop, Touch, target};
use crate::app::queue_sheet::{
    INSET, RETURN, SCALE, SLIDE, ease, sheet_bar, sheet_button, stop_fling, touches,
};
use gpui::{
    Bounds, Pixels, Point, ScrollDelta, ScrollEvent, ScrollHandle, ScrollSource, TouchPhase,
};
use std::{cell::Cell, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Content {
    Work,
    Link,
    ChildWork,
    Handoff,
    Place,
    Guest,
    Folder,
    Linked,
}

impl Content {
    fn tall_only(self) -> bool {
        self == Self::Folder
    }

    fn part(self) -> f32 {
        match self {
            Self::Place => 0.62,
            Self::Linked => 0.9,
            _ => 0.5,
        }
    }
}

pub(super) struct Sheet {
    pub(super) content: Content,
    stop: Stop,
    lift: f32,
    glide: Option<(Instant, f32)>,
    touch: Option<Touch>,
    header: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
}

impl Sheet {
    fn lift(&self, target: f32, now: Instant) -> f32 {
        match self.glide {
            Some((since, from)) => from + (target - from) * ease(since, now, self.length()),
            None if self.touch.as_ref().is_some_and(|t| t.pulls == Some(true)) => self.lift,
            None => target,
        }
    }

    fn length(&self) -> std::time::Duration {
        if self.stop == Stop::Tall {
            RETURN
        } else {
            SLIDE
        }
    }
}

/// The two heights of the sheet. The shorter one stands on the keyboard, as on iOS.
fn heights(content: Content, window: &Window, cx: &gpui::App) -> (f32, f32) {
    let tall = f32::from(window.viewport_size().height - motion::safe_area(window, cx).top);
    let keyboard = f32::from(window.insets().ime.bottom);
    ((tall * content.part() + keyboard).min(tall - 1.), tall)
}

impl App {
    pub(super) fn open_sheet(
        &mut self,
        content: Content,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.popup = None;
        let now = cx.background_executor().now();
        let closed = target(Stop::Closed, heights(content, window, cx));
        self.panels.sheet = Some(Sheet {
            content,
            stop: if content.tall_only() {
                Stop::Tall
            } else {
                Stop::Short
            },
            lift: 0.,
            glide: (!motion::reduce_motion(cx)).then_some((now, closed)),
            touch: None,
            header: Default::default(),
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    pub(super) fn shows_sheet(&self, content: Content) -> bool {
        self.panels
            .sheet
            .as_ref()
            .is_some_and(|sheet| sheet.content == content && sheet.stop != Stop::Closed)
    }

    pub(in crate::app) fn has_panel_sheet(&self) -> bool {
        self.panels.sheet.is_some() && self.panel_target().is_some()
    }

    /// A link lands after a close too, and a guest link is told only once, so the sheet waits for them.
    fn sheet_held(&self) -> bool {
        (self.shows_sheet(Content::Link) && self.linking())
            || (self.shows_sheet(Content::Guest) && self.creating_guest_link())
    }

    pub(super) fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sheet_held() {
            window.dismiss_virtual_keyboard();
            window.blur(cx);
            self.settle_sheet(Stop::Closed, window, cx);
        }
    }

    fn settle_sheet(&mut self, stop: Stop, window: &Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let still = motion::reduce_motion(cx);
        let Some(sheet) = &mut self.panels.sheet else {
            return;
        };
        let from = sheet.lift(target(sheet.stop, heights(sheet.content, window, cx)), now);
        sheet.stop = stop;
        sheet.touch = None;
        sheet.glide = (!still).then_some((now, from));
        if still && stop == Stop::Closed {
            self.sheet_closed();
        }
        cx.notify();
    }

    /// Whatever was typed in the sheet goes with it.
    pub(super) fn sheet_closed(&mut self) {
        self.panels.sheet = None;
        self.panels.reading = None;
        self.panels.link = None;
        self.panels.outputs.clear();
        self.panels.work = None;
        self.panels.workspace.folder = None;
        self.panels.guest = Default::default();
        self.panels.about = None;
    }

    fn advance_sheet(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(sheet) = &mut self.panels.sheet else {
            return;
        };
        let length = sheet.length();
        if sheet
            .glide
            .is_some_and(|(since, _)| now.saturating_duration_since(since) >= length)
        {
            sheet.glide = None;
            if sheet.stop == Stop::Closed {
                self.sheet_closed();
            }
        }
        cx.notify();
    }

    fn panel_touch(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        if event.source != ScrollSource::Touch {
            return;
        }
        let held = self.sheet_held();
        let list = self.linked_at_top();
        let now = cx.background_executor().now();
        let Some(sheet) = &mut self.panels.sheet else {
            return;
        };
        let sizes = heights(sheet.content, window, cx);
        let lift = sheet.lift(target(sheet.stop, sizes), now);
        if event.touch_phase == TouchPhase::Started {
            sheet.touch = (sheet.stop != Stop::Closed).then_some(Touch {
                from: event.position,
                total: delta,
                lift,
                pulls: None,
            });
            return;
        }
        let Some(touch) = &mut sheet.touch else {
            return;
        };
        touch.total += delta;
        let total = touch.total;
        if touch.pulls.is_none() && total != Point::default() {
            let vertical = total.y.abs() >= total.x.abs();
            let at_top = list.unwrap_or_else(|| sheet.scroll.offset().y >= px(0.));
            let short = sheet.stop == Stop::Short && (total.y < px(0.) || list.is_none());
            touch.lift = lift;
            touch.pulls = Some(
                sheet.header.get().contains(&touch.from)
                    || (vertical && (short || (total.y > px(0.) && at_top))),
            );
        }
        let pulls = touch.pulls == Some(true);
        let start = touch.lift;
        let ended = matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled);
        if !pulls {
            if ended {
                sheet.touch = None;
            }
            return;
        }
        cx.stop_propagation();
        let (short, tall) = sizes;
        sheet.glide = None;
        sheet.lift = (start - f32::from(total.y)).min(tall - short);
        if ended {
            let moved = sheet.lift - target(sheet.stop, sizes);
            let stop = match sheet.stop {
                stop if event.touch_phase == TouchPhase::Cancelled => stop,
                Stop::Short if moved > EXPAND_AT => Stop::Tall,
                Stop::Short if moved < -CLOSE_AT => Stop::Closed,
                Stop::Tall if sheet.content.tall_only() && moved < -CLOSE_AT => Stop::Closed,
                Stop::Tall if sheet.content.tall_only() => Stop::Tall,
                Stop::Tall if moved < short / 2. - tall => Stop::Closed,
                Stop::Tall if moved < (short - tall) / 2. => Stop::Short,
                stop => stop,
            };
            let stop = if held && stop == Stop::Closed {
                Stop::Short
            } else {
                stop
            };
            if stop == Stop::Closed {
                window.dismiss_virtual_keyboard();
                window.blur(cx);
            }
            stop_fling(event.position, window, cx);
            self.settle_sheet(stop, window, cx);
        }
        cx.notify();
    }

    fn sheet_content(
        &mut self,
        content: Content,
        (width, foot): (f32, f32),
        cx: &mut Context<Self>,
    ) -> (String, Div) {
        match content {
            Content::Work => self.work_sheet(cx),
            Content::Link => self.link_sheet(cx),
            Content::ChildWork => self.child_work_sheet(cx),
            Content::Handoff => self.handoff_sheet(cx),
            Content::Place => self.place_sheet(cx),
            Content::Guest => self.guest_sheet(cx),
            Content::Folder => self.folder_sheet(cx),
            Content::Linked => self.linked_sheet(width, foot, cx),
        }
    }

    pub(in crate::app) fn panel_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        self.panel_target()?;
        let now = cx.background_executor().now();
        let sheet = self.panels.sheet.as_ref()?;
        if sheet.glide.is_some() {
            cx.on_next_frame(window, Self::advance_sheet);
        }
        let sizes = heights(sheet.content, window, cx);
        let (short, tall) = sizes;
        let lift = sheet.lift(target(sheet.stop, sizes), now);
        let open = (lift / (tall - short)).clamp(0., 1.);
        let drop = (-lift).max(0.);
        let inset = INSET * (1. - open);
        let s = SCALE + (1. - SCALE) * open;
        let (header, scroll) = (sheet.header.clone(), sheet.scroll.clone());
        let content = sheet.content;
        let bottom = f32::from(motion::safe_area(window, cx).bottom);
        let width = f32::from(window.viewport_size().width) - 2. * inset;
        let (title, body) = self.sheet_content(content, (width, bottom.max(10.) + 6.), cx);
        let p = self.settings.prefs.appearance.palette();
        let dim = if p.light { 0.2 } else { 0.5 } * (1. - (drop / (short + INSET)).clamp(0., 1.));
        let keyboard = window.insets().ime.bottom;
        let foot = if keyboard > px(0.) {
            keyboard + px(20.)
        } else {
            motion::safe_area(window, cx).bottom.max(px(20.)) + px(8.)
        };
        let close = self.local("Close {title}").replace("{title}", &title);
        let held = self.sheet_held();
        let bar = sheet_bar(p, s, title.into())
            .h(px(HEADER * s))
            .child(
                gpui::canvas(move |bounds, _, _| header.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(
                sheet_button("close-panel", p, close.clone(), 45. * s)
                    .top(px((42. - 22.5) * s))
                    .right(px(19.3 * s))
                    .when(held, |button| button.opacity(0.5))
                    .on_click(cx.listener(|app, _, window, cx| app.close_sheet(window, cx))),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .child(touches(cx, Self::panel_touch))
                .child(
                    div()
                        .id("panel-backdrop")
                        .debug_selector(|| "panel-backdrop".into())
                        .role(gpui::Role::Button)
                        .aria_label(close)
                        .absolute()
                        .inset_0()
                        .bg(gpui::black().opacity(dim))
                        .on_click(cx.listener(|app, _, window, cx| app.close_sheet(window, cx))),
                )
                .child(
                    div()
                        .debug_selector(|| "panel-sheet".into())
                        .absolute()
                        .left(px(inset))
                        .w(px(width))
                        .bottom(px(inset - drop))
                        .h(px(short + lift.max(0.)))
                        .occlude()
                        .overflow_hidden()
                        .rounded_t(px(38.))
                        .rounded_b(px(47. * (1. - open)))
                        .bg(rgb(p.bg))
                        .border_1()
                        .border_color(tint(p.line, 0.5))
                        .text_color(rgb(p.text))
                        .flex()
                        .flex_col()
                        .child(bar)
                        .child(if content == Content::Linked {
                            body.into_any_element()
                        } else {
                            div()
                                .id("panel-body")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .restrict_scroll_to_axis()
                                .track_scroll(&scroll)
                                .pb(foot)
                                .child(body)
                                .into_any_element()
                        }),
                ),
        )
    }
}
