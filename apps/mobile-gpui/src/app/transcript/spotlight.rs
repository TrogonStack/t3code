//! Shows where a reply is being read, and moves the reading to a tapped word.
use super::{Text, inline::Shape, spoken::Lit};
use crate::app::{App, appearance::tint};
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Pixels, Point, Rgba, SharedString, TextLayout, canvas,
    div, fill, point, prelude::*, px,
};
use std::ops::Range;

/// The line being read, in the window, and how far the feed was scrolled then.
#[derive(Clone, Copy, PartialEq)]
pub(in crate::app) struct Spot {
    pub lit: Lit,
    pub bounds: Bounds<Pixels>,
    pub scrolled: Pixels,
}

#[derive(Default)]
struct Last(Option<Spot>);

impl gpui::Global for Last {}

pub(in crate::app) fn last(cx: &gpui::App) -> Option<Spot> {
    cx.try_global::<Last>().and_then(|last| last.0)
}

pub(in crate::app) fn forget(cx: &mut gpui::App) {
    if cx.has_global::<Last>() {
        cx.set_global(Last(None));
    }
}

/// A reply while it is read, whose words can be tapped before the first one is heard.
#[derive(Clone, Copy)]
pub(super) struct Reading {
    pub lit: Option<Lit>,
    pub light: bool,
}

impl Reading {
    fn block(self) -> Rgba {
        if self.light {
            tint(0x3b82f6, 0.09)
        } else {
            tint(0x3b82f6, 0.22)
        }
    }

    fn word(self) -> Rgba {
        if self.light {
            tint(0x3b82f6, 0.32)
        } else {
            tint(0x3b82f6, 0.55)
        }
    }

    /// The bytes of a text of the reply that are in the block being read.
    fn part(self, seat: u32) -> Option<Range<usize>> {
        let lit = self
            .lit
            .filter(|lit| (lit.first.0..=lit.last.0).contains(&seat))?;
        let start = if seat == lit.first.0 { lit.first.1 } else { 0 };
        let end = if seat == lit.last.0 {
            lit.last.1
        } else {
            u32::MAX
        };
        Some(start as usize..end as usize)
    }
}

pub(super) enum Shown {
    Plain(TextLayout),
    Mixed(Shape),
    Whole,
}

impl Shown {
    fn rects(&self, range: &Range<usize>, bounds: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
        match self {
            Self::Plain(layout) => plain_rects(layout, range, bounds),
            Self::Mixed(shape) => shape.rects(range, bounds),
            Self::Whole => vec![bounds],
        }
    }

    fn index(&self, at: Point<Pixels>, bounds: Bounds<Pixels>) -> usize {
        match self {
            Self::Plain(layout) => match layout.index_for_position(at) {
                Ok(index) | Err(index) => index,
            },
            Self::Mixed(shape) => shape.index(at, bounds),
            Self::Whole => 0,
        }
    }
}

fn plain_rects(
    layout: &TextLayout,
    range: &Range<usize>,
    bounds: Bounds<Pixels>,
) -> Vec<Bounds<Pixels>> {
    let mut rects = Vec::new();
    let height = layout.line_height();
    let Some(mut from) = layout.position_for_index(range.start) else {
        return rects;
    };
    while from.y < bounds.bottom() && height > px(0.) {
        let beyond = point(bounds.right() + px(1000.), from.y + height / 2.);
        let end = match layout.index_for_position(beyond) {
            Ok(index) | Err(index) => index,
        };
        let last = end >= range.end;
        let end = layout.position_for_index(end.min(range.end));
        // The index at a wrap belongs to the line before it, so such a part has no width.
        if let Some(to) = end.filter(|to| to.y == from.y && to.x > from.x) {
            rects.push(Bounds::from_corners(from, point(to.x, from.y + height)));
        }
        if last {
            break;
        }
        from = point(bounds.left(), from.y + height);
    }
    rects
}

/// A text of the reply being read: the block's tint, the word's, and a tap that reads from there.
pub(super) fn over(
    text: &Text,
    shown: Shown,
    reading: Reading,
    element: AnyElement,
    row: &SharedString,
    cx: &Context<App>,
) -> AnyElement {
    let (seat, from, size) = (text.seat, text.from, text.body.len());
    let own = move |range: Range<usize>| {
        let (start, end) = (range.start.max(from), range.end.min(from + size));
        (start < end).then(|| start - from..end - from)
    };
    let block = reading.part(seat).and_then(own);
    let word = reading.lit.and_then(|lit| {
        let word = lit.word.filter(|word| word.seat == seat)?;
        own(word.start as usize..word.end as usize)
    });
    let shown = std::rc::Rc::new(shown);
    let area = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
    let (seen, texts) = (area.clone(), shown.clone());
    let app = cx.weak_entity();
    let shade = canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            seen.set(bounds);
            for rect in block.iter().flat_map(|range| texts.rects(range, bounds)) {
                window.paint_quad(fill(rect, reading.block()).corner_radii(px(4.)));
            }
            let mut line = None;
            for rect in word.iter().flat_map(|range| texts.rects(range, bounds)) {
                line = Some(rect);
                let rect = rect.dilate(px(1.));
                window.paint_quad(fill(rect, reading.word()).corner_radii(px(4.)));
            }
            if let Some((bounds, lit)) = line.zip(reading.lit) {
                found(lit, bounds, &app, cx);
            }
        },
    );
    let links = text.links.clone();
    let row = row.clone();
    div()
        .id(("spoken", from))
        .debug_selector(move || format!("spoken-{seat}-{from}"))
        .relative()
        .min_w_0()
        .child(shade.absolute().inset_0())
        .child(element)
        .on_click(cx.listener(move |app, event: &ClickEvent, _, cx| {
            let at = shown.index(event.position(), area.get());
            if !links.iter().any(|(range, _)| range.contains(&at)) {
                app.read_from(&row, seat, from + at, cx);
            }
        }))
        .into_any_element()
}

fn found(lit: Lit, bounds: Bounds<Pixels>, app: &gpui::WeakEntity<App>, cx: &mut gpui::App) {
    if last(cx).is_some_and(|last| last.lit == lit) {
        return;
    }
    let app = app.clone();
    cx.defer(move |cx| {
        let _ = app.update(cx, |app, cx| {
            let scrolled = app.scroll.scroll_px_offset_for_scrollbar().y;
            cx.set_global(Last(Some(Spot {
                lit,
                bounds,
                scrolled,
            })));
            app.follow_reading(cx);
        });
    });
}

/// A box of the reply, such as a table, that is tinted whole.
pub(super) fn over_box(
    seats: Range<u32>,
    reading: Option<Reading>,
    cx: &Context<App>,
) -> Option<impl IntoElement + use<>> {
    let reading = reading?;
    let lit = reading.lit?;
    (lit.first.0 < seats.end && lit.last.0 >= seats.start).then(|| {
        let app = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                window.paint_quad(fill(bounds, reading.block()).corner_radii(px(8.)));
                let line = gpui::size(bounds.size.width, bounds.size.height.min(px(24.)));
                found(lit, Bounds::new(bounds.origin, line), &app, cx);
            },
        )
        .absolute()
        .inset_0()
    })
}
