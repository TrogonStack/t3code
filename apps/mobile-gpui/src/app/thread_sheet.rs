//! The half-height sheets over the open thread.
use super::queue_sheet::{INSET, SCALE, SLIDE, ease, sheet_bar, sheet_button, stop_fling, touches};
use super::*;
use crate::icons;
use gpui::{
    Bounds, Div, Pixels, Point, ScrollDelta, ScrollEvent, ScrollHandle, ScrollSource, Stateful,
    TouchPhase,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

const HEADER: f32 = 70.6;
const PULL_TO_CLOSE: f32 = 100.;
const PULL_TO_REFRESH: f32 = 72.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Agents,
    Goal,
    GitConfirm,
    GitOverview,
    GitCommit,
    GitBranches,
    PullRequests,
    Files,
    Comment,
}

impl Kind {
    /// The part of the screen under the status bar that the sheet asks for.
    fn detent(self) -> f32 {
        match self {
            Self::Agents | Self::Goal => 0.498,
            Self::GitConfirm
            | Self::GitOverview
            | Self::GitBranches
            | Self::PullRequests
            | Self::Comment => 0.548,
            Self::GitCommit => 0.798,
            Self::Files => 0.602,
        }
    }

    /// These open over the overview and go back to it.
    fn follows_overview(self) -> bool {
        matches!(self, Self::GitConfirm | Self::GitCommit | Self::GitBranches)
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
    refresh_pull: f32,
    touch: Option<Touch>,
    places: Rc<RefCell<Places>>,
    scroll: ScrollHandle,
    below: Option<Box<Sheet>>,
}

#[derive(Default)]
struct Places {
    header: Bounds<Pixels>,
    height: f32,
}

struct Touch {
    from: Point<Pixels>,
    total: Point<Pixels>,
    claim: Option<Claim>,
}

#[derive(Clone, Copy, PartialEq)]
enum Claim {
    Close,
    Refresh,
    Scroll,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Look {
    Primary,
    Secondary,
    Text,
    Off,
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

pub(super) fn button(
    id: &'static str,
    label: String,
    icon: Option<&'static str>,
    look: Look,
    p: appearance::Palette,
) -> Stateful<Div> {
    let ink = match look {
        Look::Off => p.muted,
        Look::Primary => p.on_primary,
        Look::Secondary => p.text,
        Look::Text => p.link,
    };
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .min_h(px(fit(44.)))
        .px(px(fit(21.)))
        .py(px(fit(7.)))
        .rounded_full()
        .when(look != Look::Text, |d| {
            d.bg(rgb(match look {
                Look::Primary => p.accent,
                Look::Off => p.subtle_strong,
                _ => p.subtle,
            }))
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(fit(7.)))
        .children(icon.map(|icon| icons::feed(icon, fit(18.), ink)))
        .child(
            text(16., 23., ink)
                .min_w_0()
                .font_weight(crate::MEDIUM)
                .child(label),
        )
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

    fn settle(&mut self, now: Instant) {
        if self
            .slide
            .is_some_and(|(since, _)| now.saturating_duration_since(since) >= SLIDE)
        {
            self.slide = None;
        }
        if let Some(below) = &mut self.below {
            below.settle(now);
        }
    }

    fn slides(&self) -> bool {
        self.slide.is_some() || self.below.as_ref().is_some_and(|below| below.slides())
    }
}

/// A finger that moved down from the top of the list.
fn pulls_down(total: Point<Pixels>, scroll: &ScrollHandle) -> bool {
    total.y > px(0.) && total.y.abs() >= total.x.abs() && scroll.offset().y >= px(0.)
}

impl App {
    pub(super) fn open_thread_sheet(
        &mut self,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sheet) = &self.open_thread.sheet
            && (sheet.kind != Kind::GitOverview || sheet.closing || !kind.follows_overview())
        {
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.popup = None;
        let now = cx.background_executor().now();
        let below = self.open_thread.sheet.take().map(Box::new);
        self.open_thread.sheet = Some(Sheet {
            kind,
            phases: HashMap::new(),
            slide: (!motion::reduce_motion(cx)).then_some((now, 1.)),
            closing: false,
            pull: 0.,
            refresh_pull: 0.,
            touch: None,
            places: Rc::default(),
            scroll: ScrollHandle::new(),
            below,
        });
        self.follow_git();
        cx.notify();
    }

    /// Closes the sheet on top.
    pub(super) fn close_thread_sheet(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if motion::reduce_motion(cx) {
            self.drop_thread_sheet();
        } else if let Some(sheet) = self.open_thread.sheet.as_mut().filter(|s| !s.closing) {
            sheet.slide(true, now);
        }
        cx.notify();
    }

    /// Closes every sheet, back to the thread.
    pub(super) fn leave_thread_sheets(&mut self, cx: &mut Context<Self>) {
        if let Some(sheet) = &mut self.open_thread.sheet {
            sheet.below = None;
            self.close_thread_sheet(cx);
        }
    }

    fn drop_thread_sheet(&mut self) {
        let below = self.open_thread.sheet.take().and_then(|sheet| sheet.below);
        self.open_thread.sheet = below.map(|below| *below);
        if self.open_thread.sheet.is_none() {
            self.open_thread.git.target = None;
            self.review.comment = None;
        }
        self.follow_git();
    }

    pub(super) fn shows_thread_sheet(&self, kind: Kind) -> bool {
        self.open_thread
            .sheet
            .as_ref()
            .is_some_and(|sheet| sheet.kind == kind && !sheet.closing)
    }

    /// The open sheets, the one on top first.
    pub(super) fn thread_sheets(&self) -> impl Iterator<Item = Kind> {
        std::iter::successors(self.open_thread.sheet.as_ref(), |sheet| {
            sheet.below.as_deref()
        })
        .map(|sheet| sheet.kind)
    }

    pub(super) fn rewind_thread_sheet(&mut self) {
        if let Some(sheet) = &mut self.open_thread.sheet {
            sheet.scroll = ScrollHandle::new();
        }
    }

    fn advance_thread_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(sheet) = &mut self.open_thread.sheet else {
            return;
        };
        sheet.settle(now);
        if sheet.closing && sheet.slide.is_none() {
            window.dismiss_virtual_keyboard();
            window.blur(cx);
            self.drop_thread_sheet();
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
        let refreshes = !self.open_thread.git.overview.refreshing;
        let Some(sheet) = &mut self.open_thread.sheet else {
            return;
        };
        if event.touch_phase == TouchPhase::Started {
            sheet.touch = (!sheet.closing).then_some(Touch {
                from: event.position,
                total: delta,
                claim: None,
            });
            return;
        }
        let Some(touch) = &mut sheet.touch else {
            return;
        };
        touch.total += delta;
        let total = touch.total;
        if touch.claim.is_none() && total != Point::default() {
            touch.claim = Some(if sheet.places.borrow().header.contains(&touch.from) {
                Claim::Close
            } else if sheet.kind == Kind::GitOverview
                && refreshes
                && pulls_down(total, &sheet.scroll)
            {
                Claim::Refresh
            } else {
                Claim::Scroll
            });
        }
        let claim = touch.claim;
        let ended = matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled);
        if ended {
            sheet.touch = None;
        }
        let pull = f32::from(total.y).max(0.);
        let done = event.touch_phase == TouchPhase::Ended;
        match claim {
            Some(Claim::Close) => {
                sheet.pull = pull;
                if ended {
                    sheet.slide(done && pull > PULL_TO_CLOSE, now);
                }
            }
            Some(Claim::Refresh) => {
                sheet.refresh_pull = if ended { 0. } else { pull };
                if done && pull >= PULL_TO_REFRESH {
                    self.refresh_git(cx);
                }
            }
            Some(Claim::Scroll) if sheet.kind != Kind::Files => {
                return window.dismiss_virtual_keyboard();
            }
            _ => return,
        }
        if ended {
            stop_fling(event.position, window, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn sheet_title(&self, kind: Kind) -> Option<String> {
        Some(match kind {
            Kind::Agents => self.local("Agents"),
            Kind::Goal => self.goal_title()?,
            Kind::GitConfirm => self.local("Confirm action"),
            Kind::GitBranches => self.local("Branches & worktrees"),
            Kind::PullRequests => self.local(self.project_term().pick([
                "Linked pull requests",
                "Linked merge requests",
                "Linked change requests",
            ])),
            Kind::Comment => self.local("Add Comment"),
            Kind::GitOverview | Kind::GitCommit | Kind::Files => String::new(),
        })
    }

    /// The sheet, and how much of it shows: 1 is open, 0 is off screen.
    fn sheet_card(
        &self,
        sheet: &Sheet,
        now: Instant,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<(Stateful<Div>, f32)> {
        let kind = sheet.kind;
        let p = self.settings.prefs.appearance.palette();
        let view = window.viewport_size();
        let safe = motion::safe_area(window, cx);
        let keyboard = if kind == Kind::Files {
            0.
        } else {
            f32::from(window.insets().ime.bottom)
        };
        // The comment sheet grows behind the keyboard, the others move above it.
        let (behind, keyboard) = match kind {
            Kind::Comment => ((keyboard - INSET).max(0.), 0.),
            _ => (0., keyboard),
        };
        let room = f32::from(view.height - safe.top);
        let height = (room * kind.detent() - INSET + behind)
            .min(room - keyboard - INSET)
            .max(200.);
        let drop = sheet.hidden(now) * (height + INSET + keyboard) + sheet.pull;
        let places = sheet.places.clone();
        places.borrow_mut().height = height;
        let title = self.sheet_title(kind)?;
        let label = match kind {
            Kind::Files => self.local("Close files"),
            Kind::Goal => self.local("Close {title}").replace("{title}", &title),
            Kind::GitCommit => self.local("Cancel commit"),
            _ => self.local("Close"),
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
                _ => close.left(px(18.4)),
            });
        let header = match kind {
            Kind::Files => header.child(self.files_heading(cx)),
            Kind::GitOverview => header
                .child(heading(self.git_heading(), p))
                .child(self.git_refresh_button(p, cx)),
            Kind::GitCommit => header.child(heading(self.commit_heading(), p)),
            Kind::PullRequests => header.children(self.link_request_button(p, cx)),
            _ => header,
        };
        let below = if keyboard > 0. {
            px(16.)
        } else {
            safe.bottom.max(px(16.)) + px(8.)
        };
        let content = match kind {
            Kind::Agents => self.agents_body(cx).into_any_element(),
            Kind::Goal => self.goal_body(cx).into_any_element(),
            Kind::GitConfirm => self.confirm_body(cx).into_any_element(),
            Kind::GitOverview => self.git_overview_body(cx).into_any_element(),
            Kind::GitCommit => self.commit_body(cx).into_any_element(),
            Kind::GitBranches => self.branches_body(cx).into_any_element(),
            Kind::PullRequests => self.requests_body(cx).into_any_element(),
            Kind::Files => self.files_body(below, cx),
            Kind::Comment if behind > 0. => self.comment_body(behind + 7., window, cx),
            Kind::Comment => self.comment_body(below.into(), window, cx),
        };
        let body: Stateful<Div> = div().id("thread-sheet-body").flex_1().min_h_0();
        let body = body
            .when(!matches!(kind, Kind::Files | Kind::Comment), |d| {
                d.overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&sheet.scroll)
                    .pb(below)
            })
            .child(content);
        let refreshing = kind == Kind::GitOverview && self.open_thread.git.overview.refreshing;
        let gap = if refreshing { 44_f32 } else { 0. }.max(sheet.refresh_pull / 2.);
        let depth = usize::from(sheet.below.is_none());
        let card = div()
            .id(("thread-sheet", depth))
            .debug_selector(|| "thread-sheet".into())
            .absolute()
            .left(px(INSET))
            .w(view.width - px(2. * INSET))
            .bottom(px(INSET + keyboard - drop))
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
            .when(gap > 0., |d| {
                d.child(
                    div()
                        .flex_none()
                        .h(px(gap))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(self.spinner(20., p.muted, cx)),
                )
            })
            .child(body)
            .when(kind == Kind::Files, |d| {
                d.children(self.files_search(window))
            });
        let shown = 1. - (drop / (height + INSET + keyboard)).clamp(0., 1.);
        Some((card, shown))
    }

    pub(super) fn thread_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let now = cx.background_executor().now();
        if self
            .thread_sheets()
            .any(|kind| matches!(kind, Kind::GitOverview | Kind::PullRequests))
        {
            self.load_avatars(cx);
        }
        let sheet = self.open_thread.sheet.as_ref()?;
        if sheet.slides() {
            cx.on_next_frame(window, Self::advance_thread_sheet);
        }
        let (card, shown) = self.sheet_card(sheet, now, window, cx)?;
        let below = match &sheet.below {
            Some(below) if shown < 1. => Some(
                self.sheet_card(below, now, window, cx)
                    .map(|(card, _)| card),
            ),
            Some(_) => Some(None),
            None => None,
        };
        let light = self.settings.prefs.appearance.palette().light;
        let dim = if light { 0.2 } else { 0.5 };
        let dim = if below.is_some() { dim } else { dim * shown };
        let backdrop = |id: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .role(gpui::Role::Button)
                .aria_label(self.local("Close"))
                .absolute()
                .inset_0()
                .on_click(cx.listener(|app, _, _, cx| app.close_thread_sheet(cx)))
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .child(touches(cx, Self::thread_sheet_touch))
                .child(backdrop("thread-sheet-backdrop").bg(gpui::black().opacity(dim)))
                .when_some(below.flatten(), |d, below| {
                    d.child(below)
                        .child(backdrop("thread-sheet-cover").occlude())
                })
                .child(card),
        )
    }
}

/// A title over a smaller line, where the sheet's own title goes.
fn heading((title, subtitle): (String, String), p: appearance::Palette) -> Div {
    div()
        .absolute()
        .top(px(fit(19.4)))
        .left_0()
        .w_full()
        .h(px(fit(43.6)))
        .px(px(fit(76.)))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .child(
            text(18., 23., p.text)
                .max_w_full()
                .truncate()
                .font_weight(crate::HEAVY)
                .child(title),
        )
        .when(!subtitle.is_empty(), |d| {
            d.child(
                text(13., 17., p.secondary_label())
                    .max_w_full()
                    .truncate()
                    .child(subtitle),
            )
        })
}
