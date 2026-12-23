//! The text of a file as numbered, highlighted lines.
use super::super::draft::syntax;
use super::super::*;
use gpui::{
    AnyElement, Div, HighlightStyle, ListHorizontalSizingBehavior, ListOffset, ListState, Pixels,
    StyledText, UniformListScrollHandle, list, uniform_list,
};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

const GUTTER: f32 = 46.;
const NUMBER_END: f32 = 39.;
const CODE: f32 = 53.;
const TAB: &str = "    ";
/// Unwrapped lines end here, as in the original's code view.
const WIDEST: f32 = 32_000.;
/// Wrapped lines are laid out in parts of this many bytes, so one huge line stays smooth.
const PART: usize = 2_000;

type Span = (Range<usize>, usize);

pub(super) struct Lines {
    lines: Vec<Line>,
    parts: Vec<(usize, Range<usize>)>,
    columns: usize,
}

struct Line {
    text: SharedString,
    spans: Vec<Span>,
}

#[derive(Clone, Copy, PartialEq)]
struct Metrics {
    size: f32,
    row: f32,
    number: f32,
    advance: f32,
    line: f32,
}

pub(super) struct Source {
    lines: Arc<Lines>,
    flat: UniformListScrollHandle,
    wrapped: ListState,
    wrap: bool,
    metrics: Cell<Option<Metrics>>,
    target: Option<usize>,
    jump: Cell<bool>,
}

pub(super) fn columns(text: &str) -> usize {
    text.chars()
        .map(|ch| if ch.is_ascii() { 1 } else { 2 })
        .sum()
}

pub(super) fn row(size: f32) -> f32 {
    (22. * size / 12.).round().max(14.)
}

/// The largest index up to `at` that does not split a character.
fn boundary(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn within(spans: &[Span], range: &Range<usize>) -> Vec<Span> {
    spans
        .iter()
        .filter(|(span, _)| span.start < range.end && span.end > range.start)
        .map(|(span, token)| {
            (
                span.start.max(range.start) - range.start..span.end.min(range.end) - range.start,
                *token,
            )
        })
        .collect()
}

impl Lines {
    /// Splits and highlights a file. Slow for a large one.
    pub(super) fn read(path: &str, contents: &str) -> Self {
        let text = contents.replace("\r\n", "\n").replace('\r', "\n");
        let text = text.replace('\t', TAB);
        let spans = syntax::tokens(path, &text);
        let (mut lines, mut parts) = (vec![], vec![]);
        let (mut start, mut first, mut widest) = (0, 0, 0);
        for (index, line) in text.split('\n').enumerate() {
            let range = start..start + line.len();
            while spans
                .get(first)
                .is_some_and(|(span, _)| span.end <= range.start)
            {
                first += 1;
            }
            let last = first + spans[first..].partition_point(|(span, _)| span.start < range.end);
            widest = widest.max(columns(line));
            let mut from = 0;
            loop {
                let mut to = boundary(line, from + PART);
                if to <= from {
                    to = line.len();
                }
                parts.push((index, from..to));
                from = to;
                if from >= line.len() {
                    break;
                }
            }
            lines.push(Line {
                text: line.to_owned().into(),
                spans: within(&spans[first..last], &range),
            });
            start = range.end + 1;
        }
        Self {
            lines,
            parts,
            columns: widest,
        }
    }

    fn part(&self, line: usize) -> usize {
        self.parts.partition_point(|(index, _)| *index < line)
    }
}

impl Source {
    pub(super) fn new(lines: Lines, target: Option<usize>) -> Self {
        let target = target.map(|line| line.min(lines.lines.len()));
        Self {
            wrapped: ListState::new(lines.parts.len() + 1, gpui::ListAlignment::Top, px(400.)),
            lines: Arc::new(lines),
            flat: UniformListScrollHandle::new(),
            wrap: false,
            metrics: Cell::new(None),
            jump: Cell::new(target.is_some()),
            target,
        }
    }

    /// Shows other contents of the same file where the reader was.
    pub(super) fn replace(&mut self, lines: Lines) {
        let top = self.top_line();
        self.wrapped = ListState::new(lines.parts.len() + 1, gpui::ListAlignment::Top, px(400.));
        self.lines = Arc::new(lines);
        self.metrics.set(None);
        if self.wrap
            && let Some(line) = top
        {
            self.show_wrapped(line);
        }
    }

    fn offset(&self) -> gpui::Point<Pixels> {
        self.flat.0.borrow().base_handle.offset()
    }

    pub(super) fn scrolled(&self) -> bool {
        if self.wrap {
            let top = self.wrapped.logical_scroll_top();
            top.item_ix > 0 || top.offset_in_item > px(1.)
        } else {
            self.offset().y < px(-1.)
        }
    }

    /// The first line on screen, when the file is scrolled at all.
    fn top_line(&self) -> Option<usize> {
        if self.wrap {
            let part = self.wrapped.logical_scroll_top().item_ix.checked_sub(1)?;
            Some(self.lines.parts.get(part)?.0)
        } else {
            let row = self.metrics.get()?.row;
            self.scrolled()
                .then(|| (-f32::from(self.offset().y) / row) as usize)
        }
    }

    fn show_wrapped(&self, line: usize) {
        self.wrapped.scroll_to(ListOffset {
            item_ix: self.lines.part(line) + 1,
            offset_in_item: px(0.),
        });
    }

    fn set_wrap(&mut self, wrap: bool) {
        if self.wrap == wrap {
            return;
        }
        let (line, row) = (self.top_line().unwrap_or(0), self.metrics.get());
        self.wrap = wrap;
        if wrap {
            if line > 0 {
                self.show_wrapped(line);
            }
        } else {
            let y = row.map_or(0., |m| m.row * line as f32);
            self.scroll_flat(y);
        }
    }

    fn scroll_flat(&self, y: f32) {
        self.flat
            .0
            .borrow()
            .base_handle
            .set_offset(gpui::point(px(0.), px(-y.max(0.))));
    }

    /// Puts the line a link names a little above the middle of the page.
    fn jump(&self, metrics: Metrics, top: f32, height: f32) {
        let Some(line) = self.target.filter(|_| self.jump.take()) else {
            return;
        };
        let above = height * 0.3;
        if self.wrap {
            self.show_wrapped(line - 1);
            self.wrapped.scroll_by(px(-above));
        } else {
            self.scroll_flat(top + metrics.row * (line - 1) as f32 - above);
        }
    }

    pub(super) fn element(
        &mut self,
        wrap: bool,
        (top, bottom): (f32, f32),
        look: &appearance::Preferences,
        window: &Window,
    ) -> AnyElement {
        let metrics = Metrics::new(look, window);
        self.set_wrap(wrap);
        if self.metrics.replace(Some(metrics)) != Some(metrics) {
            self.wrapped.remeasure();
        }
        self.jump(metrics, top, f32::from(window.viewport_size().height));
        let p = look.palette();
        let (lines, target) = (self.lines.clone(), self.target);
        let paint = Rc::new(Paint {
            lines,
            target,
            metrics,
            light: p.light,
            back: p.code_bg,
            number: p.muted,
            mark: p.text,
        });
        let body = if wrap {
            list(self.wrapped.clone(), move |index, _, _| {
                match index.checked_sub(1) {
                    Some(part) => paint.wrapped(part),
                    None => div().h(px(top)).into_any_element(),
                }
            })
            .size_full()
            .pb(px(bottom))
            .into_any_element()
        } else {
            let width = CODE + paint.lines.columns as f32 * metrics.advance;
            let width = width.min(WIDEST);
            let scroll = self.flat.clone();
            // The list leaves its bottom padding blank while scrolling, so empty rows make the room.
            let rows = self.lines.lines.len() + (bottom / metrics.row).ceil() as usize;
            let mut list = uniform_list("file-source", rows, move |range, _, _| {
                let left = -scroll.0.borrow().base_handle.offset().x;
                range
                    .filter_map(|index| paint.flat(index, width, left))
                    .collect::<Vec<_>>()
            })
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .track_scroll(&self.flat)
            .size_full()
            .pt(px(top));
            list.interactivity().base_style.restrict_scroll_to_axis = Some(true);
            list.into_any_element()
        };
        div()
            .debug_selector(|| "file-source".into())
            .size_full()
            .font_family(look.mono())
            .text_size(px(metrics.size))
            .line_height(px(metrics.line))
            .text_color(rgb(p.code_text))
            .child(body)
            .into_any_element()
    }
}

impl Metrics {
    fn new(look: &appearance::Preferences, window: &Window) -> Self {
        let size = look.code_size();
        let scale = size / 12.;
        let text = window.text_system();
        let font = text.resolve_font(&gpui::font(look.mono()));
        let advance = text
            .ch_advance(font, px(size))
            .map_or(size * 0.6, f32::from);
        let line =
            f32::from(text.ascent(font, px(size))) + f32::from(text.descent(font, px(size))).abs();
        Self {
            size,
            row: row(size),
            number: (11. * scale).round().max(8.),
            advance,
            line,
        }
    }
}

struct Paint {
    lines: Arc<Lines>,
    target: Option<usize>,
    metrics: Metrics,
    light: bool,
    back: u32,
    number: u32,
    mark: u32,
}

impl Paint {
    fn code(&self, text: SharedString, spans: Vec<Span>) -> StyledText {
        let styles: Vec<(Range<usize>, HighlightStyle)> = spans
            .into_iter()
            .filter_map(|(range, token)| {
                let color = syntax::token_style(token, self.light)?.color;
                let style = HighlightStyle {
                    color,
                    ..HighlightStyle::default()
                };
                Some((range, style))
            })
            .collect();
        StyledText::new(text).with_highlights(styles)
    }

    fn gutter(&self, line: usize) -> Div {
        div()
            .absolute()
            .top_0()
            .w(px(GUTTER))
            .h_full()
            .bg(rgb(self.back))
            .child(
                div()
                    .w(px(NUMBER_END))
                    .h(px(self.metrics.row))
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_size(px(self.metrics.number))
                    .text_color(rgb(self.number))
                    .child((line + 1).to_string()),
            )
            .when(self.target == Some(line + 1), |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(4.))
                        .h_full()
                        .bg(rgb(self.mark))
                        .opacity(0.95),
                )
            })
    }

    fn flat(&self, index: usize, width: f32, left: Pixels) -> Option<Div> {
        let line = self.lines.lines.get(index)?;
        let fits = ((width - CODE) / self.metrics.advance).ceil() as usize;
        let shown = if line.text.len() > fits {
            let end = line
                .text
                .char_indices()
                .nth(fits)
                .map_or(line.text.len(), |(at, _)| at);
            self.code(
                line.text[..end].to_owned().into(),
                within(&line.spans, &(0..end)),
            )
        } else {
            self.code(line.text.clone(), line.spans.clone())
        };
        Some(
            div()
                .relative()
                .w(px(width))
                .h(px(self.metrics.row))
                .flex()
                .items_center()
                .pl(px(CODE))
                .child(div().flex_none().whitespace_nowrap().child(shown))
                .child(self.gutter(index).left(left)),
        )
    }

    fn wrapped(&self, part: usize) -> AnyElement {
        let Some((index, range)) = self.lines.parts.get(part) else {
            return div().into_any_element();
        };
        let Some(line) = self.lines.lines.get(*index) else {
            return div().into_any_element();
        };
        let whole = range.len() == line.text.len();
        let code = if whole {
            self.code(line.text.clone(), line.spans.clone())
        } else {
            self.code(
                line.text[range.clone()].to_owned().into(),
                within(&line.spans, range),
            )
        };
        let gap = ((self.metrics.row - self.metrics.line) / 2.).max(0.);
        let first = range.start == 0;
        div()
            .relative()
            .w_full()
            .pl(px(CODE))
            .pr(px(17.))
            .when(first, |d| d.min_h(px(self.metrics.row)).pt(px(gap)))
            .when(range.end == line.text.len(), |d| d.pb(px(gap)))
            .child(div().w_full().child(code))
            .when(first, |d| d.child(self.gutter(*index).left_0()))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_keep_their_highlights_and_long_ones_split_between_characters() {
        let long = "é".repeat(1500);
        let source = format!("fn main() {{\r\n\tlet a = \"b\";\r}}\n{long}");
        let lines = Lines::read("main.rs", &source);
        let shown: Vec<_> = lines.lines.iter().map(|line| line.text.as_ref()).collect();
        assert_eq!(shown[..3], ["fn main() {", "    let a = \"b\";", "}"]);
        let text = |line: usize| {
            let line = &lines.lines[line];
            line.spans
                .iter()
                .map(|(range, _)| &line.text[range.clone()])
                .collect::<Vec<_>>()
        };
        assert_eq!(text(0)[..2], ["fn ", "main"]);
        assert!(text(1).contains(&"\"b\""));
        let parts: Vec<_> = lines.parts.iter().filter(|(line, _)| *line == 3).collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].1.end, parts[1].1.start);
        assert_eq!(parts[1].1.end, long.len());
        assert_eq!(lines.part(3), 3);
    }
}
