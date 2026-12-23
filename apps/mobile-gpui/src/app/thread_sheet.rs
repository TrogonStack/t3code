//! The half-height sheets over the open thread.
use super::queue_sheet::{INSET, SCALE, SLIDE, ease, sheet_bar, sheet_button, stop_fling, touches};
use super::*;
use gpui::{
    Bounds, Div, Pixels, Point, ScrollDelta, ScrollEvent, ScrollSource, Stateful, TouchPhase,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

const HEADER: f32 = 70.6;
const PULL_TO_CLOSE: f32 = 100.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Agents,
    Goal,
    GitConfirm,
    Files,
}

impl Kind {
    /// The part of the screen under the status bar that the sheet asks for.
    fn detent(self) -> f32 {
        match self {
            Self::Agents | Self::Goal => 0.498,
            Self::GitConfirm => 0.548,
            Self::Files => 0.602,
        }
    }
}

pub(super) struct Sheet {
    pub(super) kind: Kind,
    /// The open phase of each workflow, by the workflow agent's key.
    pub(super) phases: HashMap<String, Option<u64>>,
    /// Where the running slide started: 0 is open, 1 is off screen.
    slide: Option<(Instant, f32)>,
    closing: bool,
    pull: f32,
    touch: Option<Touch>,
    places: Rc<RefCell<Places>>,
}

#[derive(Default)]
struct Places {
    header: Bounds<Pixels>,
    height: f32,
}

struct Touch {
    from: Point<Pixels>,
    total: Point<Pixels>,
    pulls: Option<bool>,
}

pub(super) fn fit(size: f32) -> f32 {
    size * SCALE
}

pub(super) fn text(size: f32, line: f32, color: u32) -> Div {
    div()
        .text_size(px(fit(size)))
        .line_height(px(fit(line)))
        .text_color(rgb(color))
}

pub(super) fn section(title: Option<String>, p: appearance::Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(fit(7.)))
        .children(title.map(|title| {
            text(14., 19., p.muted)
                .px(px(fit(7.)))
                .font_weight(crate::MEDIUM)
                .child(title)
        }))
}

pub(super) fn card(p: appearance::Palette) -> Div {
    div()
        .overflow_hidden()
        .rounded(px(24.))
        .bg(rgb(p.panel))
        .flex()
        .flex_col()
}

impl Sheet {
    fn hidden(&self, now: Instant) -> f32 {
        let target = if self.closing { 1. } else { 0. };
        match self.slide {
            Some((since, from)) => from + (target - from) * ease(since, now, SLIDE),
            None => target,
        }
    }

    fn slide(&mut self, closing: bool, now: Instant) {
        let height = self.places.borrow().height;
        let from = (self.hidden(now) + self.pull / height.max(1.)).min(1.);
        self.pull = 0.;
        self.closing = closing;
        self.slide = Some((now, from));
    }
}

impl App {
    pub(super) fn open_thread_sheet(
        &mut self,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_thread.sheet.is_some() {
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.popup = None;
        let now = cx.background_executor().now();
        self.open_thread.sheet = Some(Sheet {
            kind,
            phases: HashMap::new(),
            slide: (!motion::reduce_motion(cx)).then_some((now, 1.)),
            closing: false,
            pull: 0.,
            touch: None,
            places: Rc::default(),
        });
        cx.notify();
    }

    pub(super) fn close_thread_sheet(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if motion::reduce_motion(cx) {
            self.open_thread.sheet = None;
        } else if let Some(sheet) = self.open_thread.sheet.as_mut().filter(|s| !s.closing) {
            sheet.slide(true, now);
        }
        cx.notify();
    }

    pub(super) fn shows_thread_sheet(&self, kind: Kind) -> bool {
        self.open_thread
            .sheet
            .as_ref()
            .is_some_and(|sheet| sheet.kind == kind && !sheet.closing)
    }

    fn advance_thread_sheet(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(sheet) = &mut self.open_thread.sheet else {
            return;
        };
        if sheet
            .slide
            .is_some_and(|(since, _)| now.saturating_duration_since(since) >= SLIDE)
        {
            sheet.slide = None;
        }
        if sheet.closing && sheet.slide.is_none() {
            self.open_thread.sheet = None;
        }
        cx.notify();
    }

    fn thread_sheet_touch(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        if event.source != ScrollSource::Touch || self.popup.is_some() {
            return;
        }
        let now = cx.background_executor().now();
        let Some(sheet) = &mut self.open_thread.sheet else {
            return;
        };
        if event.touch_phase == TouchPhase::Started {
            sheet.touch = (!sheet.closing).then_some(Touch {
                from: event.position,
                total: delta,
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
            touch.pulls = Some(sheet.places.borrow().header.contains(&touch.from));
        }
        let pulls = touch.pulls == Some(true);
        let ended = matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled);
        if ended {
            sheet.touch = None;
        }
        if !pulls {
            return;
        }
        sheet.pull = f32::from(total.y).max(0.);
        if ended {
            let close = event.touch_phase == TouchPhase::Ended && sheet.pull > PULL_TO_CLOSE;
            sheet.slide(close, now);
            stop_fling(event.position, window, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn thread_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let now = cx.background_executor().now();
        let sheet = self.open_thread.sheet.as_ref()?;
        if sheet.slide.is_some() {
            cx.on_next_frame(window, Self::advance_thread_sheet);
        }
        let kind = sheet.kind;
        let p = self.settings.prefs.appearance.palette();
        let view = window.viewport_size();
        let safe = motion::safe_area(window, cx);
        let height = (f32::from(view.height - safe.top) * kind.detent() - INSET).max(200.);
        let drop = sheet.hidden(now) * (height + INSET) + sheet.pull;
        let places = sheet.places.clone();
        places.borrow_mut().height = height;
        let dim = if p.light { 0.2 } else { 0.5 } * (1. - (drop / (height + INSET)).clamp(0., 1.));
        let title = match kind {
            Kind::Agents => self.local("Agents"),
            Kind::Goal => self.goal_title()?,
            Kind::GitConfirm => self.local("Confirm action"),
            Kind::Files => String::new(),
        };
        let label = match kind {
            Kind::Agents | Kind::GitConfirm => self.local("Close"),
            Kind::Files => self.local("Close files"),
            Kind::Goal => self.local("Close {title}").replace("{title}", &title),
        };
        let close = sheet_button("close-thread-sheet", p, label, 42.)
            .top(px(18.7))
            .on_click(cx.listener(|app, _, _, cx| app.close_thread_sheet(cx)));
        let header = sheet_bar(p, SCALE, title.into())
            .h(px(HEADER))
            .child(
                gpui::canvas(
                    move |bounds, _, _| places.borrow_mut().header = bounds,
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(match kind {
                Kind::Goal | Kind::Files => close.right(px(18.4)),
                Kind::Agents | Kind::GitConfirm => close.left(px(18.4)),
            })
            .when(kind == Kind::Files, |d| d.child(self.files_heading(cx)));
        let body: Stateful<Div> = div().id("thread-sheet-body").flex_1().min_h_0();
        let below = safe.bottom.max(px(16.)) + px(8.);
        let content = match kind {
            Kind::Agents => self.agents_body(cx).into_any_element(),
            Kind::Goal => self.goal_body(cx).into_any_element(),
            Kind::GitConfirm => self.confirm_body(cx).into_any_element(),
            Kind::Files => self.files_body(below, cx),
        };
        let body = body
            .when(kind != Kind::Files, |d| d.overflow_y_scroll().pb(below))
            .child(content);
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .child(touches(cx, Self::thread_sheet_touch))
                .child(
                    div()
                        .id("thread-sheet-backdrop")
                        .debug_selector(|| "thread-sheet-backdrop".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Close"))
                        .absolute()
                        .inset_0()
                        .bg(gpui::black().opacity(dim))
                        .on_click(cx.listener(|app, _, _, cx| app.close_thread_sheet(cx))),
                )
                .child(
                    div()
                        .debug_selector(|| "thread-sheet".into())
                        .absolute()
                        .left(px(INSET))
                        .w(view.width - px(2. * INSET))
                        .bottom(px(INSET - drop))
                        .h(px(height))
                        .occlude()
                        .overflow_hidden()
                        .rounded_t(px(38.))
                        .rounded_b(px(47.))
                        .bg(rgb(p.bg))
                        .border_1()
                        .border_color(appearance::tint(p.line, 0.5))
                        .flex()
                        .flex_col()
                        .child(header)
                        .child(body)
                        .when(kind == Kind::Files, |d| {
                            d.children(self.files_search(window))
                        }),
                ),
        )
    }
}
