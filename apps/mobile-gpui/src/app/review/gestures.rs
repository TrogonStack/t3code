//! Sideways scrolling of a file's code or name, and pulling the screen down to refresh.
use super::{
    rows::{CODE, HEAD, SMALL},
    view::Row,
};
use crate::app::queue_sheet::{SLIDE, ease};
use crate::app::*;
use gpui::{Pixels, Point, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase};
use std::time::Instant;

/// How far the content follows a pull, how far it must come, and where it waits.
const DRAG: f32 = 0.5;
const REFRESH: f32 = 64.;
pub(super) const WAIT: f32 = 52.;

pub(super) struct Pan {
    held: Held,
    /// The finger is down. What comes after is the content gliding on.
    touching: bool,
}

#[derive(Clone, Copy)]
enum Held {
    Code(usize, f32),
    Name(usize, f32),
    Other,
}

#[derive(Default)]
pub(super) struct Pull {
    offset: f32,
    pub waiting: bool,
    slide: Option<(Instant, f32)>,
}

impl Pull {
    fn rest(&self) -> f32 {
        if self.waiting { WAIT } else { 0. }
    }

    pub fn offset(&self, now: Instant) -> f32 {
        match self.slide {
            Some((since, from)) => from + (self.rest() - from) * ease(since, now, SLIDE),
            None => self.offset,
        }
    }

    pub fn moving(&self) -> bool {
        self.slide.is_some()
    }

    fn settle(&mut self, waiting: bool, now: Instant) {
        let from = self.offset(now);
        self.waiting = waiting;
        self.offset = self.rest();
        self.slide = (from != self.offset).then_some((now, from));
    }
}

impl App {
    pub(super) fn review_touch(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        if event.source != ScrollSource::Touch || !self.review_is_on_top() {
            return;
        }
        if event.touch_phase == TouchPhase::Started {
            self.review.view.pan = Some(Pan {
                held: self.held_at(event.position, window),
                touching: true,
            });
        }
        let now = cx.background_executor().now();
        let view = &mut self.review.view;
        let Some(pan) = &mut view.pan else { return };
        let ended = matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled);
        let touching = pan.touching;
        pan.touching &= !ended;
        if delta.x != px(0.) {
            let to = |x: f32, most: f32| (x - f32::from(delta.x)).clamp(0., most);
            match pan.held {
                Held::Code(block, most) => {
                    if let Some(block) = view.blocks.get_mut(block) {
                        block.x = to(block.x, most);
                    }
                }
                Held::Name(block, most) => {
                    if let Some(block) = view.blocks.get_mut(block) {
                        block.name_x = to(block.name_x, most);
                    }
                }
                Held::Other => {}
            }
            cx.stop_propagation();
            cx.notify();
        }
        if !touching {
            return;
        }
        let rest = view.pull.rest();
        let pulled = view.pull.offset(now);
        if pulled > rest || (delta.y > px(0.) && view.at_top()) {
            view.pull.slide = None;
            view.pull.offset = (pulled + f32::from(delta.y) * DRAG).max(rest);
            cx.stop_propagation();
            cx.notify();
        }
        if ended && view.pull.offset > rest {
            let refresh = event.touch_phase == TouchPhase::Ended
                && !view.pull.waiting
                && view.pull.offset > REFRESH;
            let waiting = view.pull.waiting || refresh;
            view.pull.settle(waiting, now);
            queue_sheet::stop_fling(event.position, window, cx);
            if refresh {
                self.refresh_review(cx);
            }
        }
    }

    /// Lets the pulled content go back once its refresh is over. Called while drawing.
    pub(super) fn advance_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) -> f32 {
        let now = cx.background_executor().now();
        let loading = self.review_slot().is_some_and(|slot| slot.loading());
        let still = motion::reduce_motion(cx);
        let pull = &mut self.review.view.pull;
        if pull.waiting && !loading {
            pull.settle(false, now);
        }
        if still
            || pull
                .slide
                .is_some_and(|(since, _)| now.saturating_duration_since(since) >= SLIDE)
        {
            pull.slide = None;
        }
        if pull.moving() {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        pull.offset(now)
    }

    fn held_at(&self, position: Point<Pixels>, window: &Window) -> Held {
        let view = &self.review.view;
        let bounds = view.list.viewport_bounds();
        let (wide, y) = (
            f32::from(bounds.size.width),
            f32::from(position.y - bounds.top()),
        );
        if y < 0. {
            return Held::Other;
        }
        let row = if (view.inset..view.inset + HEAD).contains(&y)
            && let Some((block, pushed)) = self.held_file()
            && y < view.inset + HEAD - pushed
        {
            Row::Head(block)
        } else {
            let top = view.list.logical_scroll_top();
            let mut below = -f32::from(top.offset_in_item);
            let mut rows = view.rows.iter().skip(top.item_ix);
            let found = rows.find(|row| {
                below += self.review_row_height(**row);
                y < below
            });
            let Some(row) = found else { return Held::Other };
            *row
        };
        let look = self.review_look();
        match row {
            Row::Hunk(block, _) | Row::Line(block, _) => {
                let columns = view.blocks.get(block).map_or(0, |one| one.columns);
                let long = CODE + 7. + columns as f32 * look.letter(window);
                Held::Code(block, (long - wide).max(0.))
            }
            Row::Head(block) => {
                let file = view.blocks.get(block).and_then(|one| {
                    let files = self.review_slot()?.files();
                    files.get(one.index)
                });
                let Some(file) = file else {
                    return Held::Other;
                };
                let bold = FontWeight::SEMIBOLD;
                let counts = [("+", file.added), ("−", file.deleted)];
                let counts = counts.into_iter().filter(|(_, count)| *count > 0);
                let counts: f32 = counts
                    .map(|(sign, count)| {
                        let text = format!("{sign}{}", self.local_number(count));
                        look.width(&text, 10., bold, window) + 5.
                    })
                    .sum();
                let room = wide - 68. - 12. - (counts - 5.).max(0.) - 40.;
                let long = look.width(&file.shown_name(), SMALL, bold, window);
                Held::Name(block, (long - room).max(0.))
            }
            _ => Held::Other,
        }
    }
}
