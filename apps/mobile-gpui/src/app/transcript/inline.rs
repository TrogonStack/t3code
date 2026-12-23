use super::{Style, links::Mark};
use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, FontStyle, FontWeight, GlobalElementId,
    Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, LongPressEvent, MouseDownEvent,
    MouseUpEvent, Pixels, Point, RenderImage, ShapedLine, SharedString, StrikethroughStyle,
    TextAlign, TextRun, TextStyle, TruncateFrom, Window, accesskit, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

const PILL_EDGE: Pixels = px(5.);
const PILL_RISE: Pixels = px(2.);
const CODE_SCALE: f32 = 0.9;
const MARK_GAP: f32 = 0.25;

#[derive(Clone)]
pub(super) struct Run {
    pub range: Range<usize>,
    pub style: Style,
    pub color: Option<Hsla>,
    pub mark: Option<Mark>,
    pub chip: bool,
    pub pill: bool,
}

/// Text whose spans differ in size or carry an icon, which GPUI's own text cannot mix in a line.
pub(super) struct Flow {
    source: Rc<Source>,
    laid: Rc<RefCell<Option<Laid>>>,
}

type Follow = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type Hold = Rc<dyn Fn(&str, Bounds<Pixels>, &mut Window, &mut App) -> bool>;

struct Source {
    text: SharedString,
    runs: Vec<Run>,
    links: Vec<(Range<usize>, String)>,
    mono: SharedString,
    follow: Follow,
    hold: Hold,
}

struct Laid {
    room: Pixels,
    width: Pixels,
    height: Pixels,
    lines: Vec<Line>,
}

struct Line {
    height: Pixels,
    baseline: Pixels,
    width: Pixels,
    parts: Vec<Part>,
}

struct Part {
    range: Range<usize>,
    x: Pixels,
    width: Pixels,
    text_x: Pixels,
    text: ShapedLine,
    mark: Option<(Pixels, Mark)>,
}

pub(super) struct Prepared {
    hitbox: Option<Hitbox>,
    links: Vec<(Bounds<Pixels>, usize)>,
    marks: Vec<(Bounds<Pixels>, Arc<RenderImage>)>,
}

fn wide(c: char) -> bool {
    matches!(u32::from(c), 0x1100..=0x11ff | 0x2e80..=0x9fff | 0xa960..=0xa97f | 0xac00..=0xd7ff
        | 0xf900..=0xfaff | 0xfe30..=0xfe4f | 0xff01..=0xff60 | 0x1f300..=0x1faff | 0x20000..=0x3fffd)
}

/// Where a line may end: after spaces and joining punctuation, and around wide characters.
fn breaks(text: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut previous: Option<char> = None;
    for (at, c) in text.char_indices() {
        if let Some(before) = previous
            && !c.is_whitespace()
            && (before.is_whitespace()
                || before == '-' && c.is_alphabetic()
                || before == '/' && !c.is_ascii_digit() && c != '/'
                || (wide(before) || wide(c)) && !c.is_ascii_punctuation() && !closes(c))
        {
            found.push(at);
        }
        previous = Some(c);
    }
    found
}

fn closes(c: char) -> bool {
    matches!(
        c,
        '、' | '。'
            | '，'
            | '．'
            | '：'
            | '；'
            | '！'
            | '？'
            | '）'
            | '」'
            | '』'
            | '】'
            | '”'
            | '’'
    )
}

/// Splits one paragraph into lines no wider than `room`. `x` holds each offset's position.
fn wrap(
    text: &str,
    part: Range<usize>,
    stops: &[usize],
    x: &[(usize, Pixels)],
    whole: &[Range<usize>],
    room: Pixels,
) -> Vec<Range<usize>> {
    let place = |at: usize| {
        x.get(x.partition_point(|(index, _)| *index < at))
            .or(x.last())
            .map_or(Pixels::ZERO, |(_, x)| *x)
    };
    let fits = |start: usize, end: usize| {
        let shown = text.get(start..end).unwrap_or_default().trim_end().len();
        place(start + shown) - place(start) <= room
    };
    let mut lines = Vec::new();
    let mut start = part.start;
    let mut last = start;
    let inside = stops
        .iter()
        .copied()
        .filter(|stop| part.start < *stop && *stop < part.end);
    for stop in inside.chain([part.end]) {
        while !fits(start, stop) {
            if last > start {
                lines.push(start..last);
                start = last;
                continue;
            }
            if whole.iter().any(|pill| pill.start == start) {
                break;
            }
            let mut cuts = text
                .get(start..stop)
                .unwrap_or_default()
                .char_indices()
                .skip(1)
                .map(|(at, _)| start + at);
            let Some(mut cut) = cuts.next() else { break };
            for next in cuts.take_while(|next| fits(start, *next)) {
                cut = next;
            }
            lines.push(start..cut);
            start = cut;
            last = cut;
        }
        last = stop;
    }
    lines.push(start..part.end);
    lines
}

impl Source {
    fn shape(
        &self,
        run: &Run,
        range: &Range<usize>,
        room: Pixels,
        style: &TextStyle,
        window: &mut Window,
    ) -> Part {
        let base = style.font_size.to_pixels(window.rem_size());
        let size = if run.style.code {
            base * CODE_SCALE
        } else {
            base
        };
        let mut font = style.font();
        if run.style.code {
            font.family = self.mono.clone();
        }
        if run.style.strong && !run.chip {
            font.weight = FontWeight::BOLD;
        }
        if run.style.emphasis {
            font.style = FontStyle::Italic;
        }
        let mut text: SharedString = self
            .text
            .get(range.clone())
            .unwrap_or_default()
            .to_owned()
            .into();
        let shaped = |len| TextRun {
            len,
            font: font.clone(),
            color: run.color.unwrap_or(style.color),
            background_color: None,
            underline: None,
            strikethrough: run.style.strike.then_some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            }),
        };
        let edge = if run.pill { PILL_EDGE } else { Pixels::ZERO };
        let mark = run
            .mark
            .clone()
            .filter(|_| run.range.start == range.start)
            .map(|mark| (edge, mark));
        let lead = if mark.is_some() {
            edge + base * (1. + MARK_GAP)
        } else {
            edge
        };
        let mut runs = vec![shaped(text.len())];
        if run.pill && room < Pixels::MAX {
            let (short, cut) = window
                .text_system()
                .line_wrapper(font.clone(), size)
                .truncate_line(
                    text.clone(),
                    (room - lead - edge).max(px(1.)),
                    "…",
                    &runs,
                    TruncateFrom::End,
                );
            text = short;
            runs = cut.into_owned();
        }
        let text = window.text_system().shape_line(text, size, &runs, None);
        Part {
            range: range.clone(),
            x: Pixels::ZERO,
            width: lead + text.width + edge,
            text_x: lead,
            text,
            mark,
        }
    }

    fn lay(&self, room: Pixels, style: &TextStyle, window: &mut Window) -> Laid {
        let size = style.font_size.to_pixels(window.rem_size());
        let line_height = style.line_height_in_pixels(window.rem_size());
        let base = window.text_system().shape_line(
            "x".into(),
            size,
            &[TextRun {
                len: 1,
                font: style.font(),
                color: style.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        let tall = (base.ascent + base.descent + PILL_RISE * 2.).ceil();
        let whole: Vec<_> = self
            .runs
            .iter()
            .filter(|run| run.pill)
            .map(|run| run.range.clone())
            .collect();
        let mut stops = breaks(&self.text);
        stops.retain(|stop| {
            !whole
                .iter()
                .any(|pill| pill.start < *stop && *stop < pill.end)
        });
        stops.extend(whole.iter().flat_map(|pill| [pill.start, pill.end]));
        stops.sort_unstable();

        let mut lines = Vec::new();
        let mut offset = 0;
        for paragraph in self.text.split('\n') {
            let part = offset..offset + paragraph.len();
            offset = part.end + 1;
            let mut x = Vec::new();
            let mut right = Pixels::ZERO;
            for (run, range) in self.within(&part) {
                let shaped = self.shape(run, &range, room, style, window);
                x.push((range.start, right));
                if !run.pill {
                    let from = right + shaped.text_x;
                    let mut glyphs: Vec<_> = shaped
                        .text
                        .runs
                        .iter()
                        .flat_map(|run| &run.glyphs)
                        .filter(|glyph| glyph.index > 0)
                        .map(|glyph| (range.start + glyph.index, from + glyph.position.x))
                        .collect();
                    glyphs.sort_unstable_by_key(|(index, _)| *index);
                    x.extend(glyphs);
                }
                right += shaped.width;
            }
            x.push((part.end, right));
            for line in wrap(&self.text, part, &stops, &x, &whole, room) {
                let shown = self
                    .text
                    .get(line.clone())
                    .map_or(line.end, |text| line.start + text.trim_end().len());
                let mut right = Pixels::ZERO;
                let mut height = line_height;
                let mut parts = Vec::new();
                for (run, range) in self.within(&(line.start..shown)) {
                    let mut part = self.shape(run, &range, room, style, window);
                    part.x = right;
                    right += part.width;
                    if run.pill {
                        height = height.max(tall);
                    }
                    parts.push(part);
                }
                lines.push(Line {
                    height,
                    baseline: (height - base.ascent - base.descent) / 2. + base.ascent,
                    width: right,
                    parts,
                });
            }
        }
        Laid {
            room,
            width: lines
                .iter()
                .map(|line| line.width)
                .fold(Pixels::ZERO, Pixels::max),
            height: lines
                .iter()
                .fold(Pixels::ZERO, |sum, line| sum + line.height),
            lines,
        }
    }

    fn within(&self, part: &Range<usize>) -> Vec<(&Run, Range<usize>)> {
        self.runs
            .iter()
            .filter_map(|run| {
                let start = run.range.start.max(part.start);
                let end = run.range.end.min(part.end);
                (start < end).then_some((run, start..end))
            })
            .collect()
    }
}

impl Flow {
    /// `runs` must cover the text in order.
    pub fn new(
        text: String,
        runs: Vec<Run>,
        links: Vec<(Range<usize>, String)>,
        mono: &'static str,
        follow: Follow,
        hold: Hold,
    ) -> Self {
        Self {
            source: Rc::new(Source {
                text: text.into(),
                runs,
                links,
                mono: mono.into(),
                follow,
                hold,
            }),
            laid: Rc::default(),
        }
    }

    pub fn shape(&self) -> Shape {
        Shape(self.laid.clone())
    }
}

/// Where the words of a left aligned flow are, once it is laid out.
pub(super) struct Shape(Rc<RefCell<Option<Laid>>>);

impl Shape {
    pub fn rects(&self, range: &Range<usize>, bounds: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
        let laid = self.0.borrow();
        let mut rects = Vec::new();
        let mut top = bounds.top();
        for line in laid.iter().flat_map(|laid| &laid.lines) {
            let edges = line.parts.iter().filter_map(|part| {
                let start = range.start.max(part.range.start);
                let end = range.end.min(part.range.end);
                (start < end).then(|| (part.edge(start), part.edge(end)))
            });
            if let Some((left, right)) =
                edges.reduce(|(left, right), (from, to)| (left.min(from), right.max(to)))
            {
                rects.push(Bounds::new(
                    point(bounds.left() + left, top),
                    size(right - left, line.height),
                ));
            }
            top += line.height;
        }
        rects
    }

    pub fn index(&self, at: Point<Pixels>, bounds: Bounds<Pixels>) -> usize {
        let laid = self.0.borrow();
        let mut bottom = bounds.top();
        let mut found = 0;
        for line in laid.iter().flat_map(|laid| &laid.lines) {
            bottom += line.height;
            let x = at.x - bounds.left();
            let part = line.parts.iter().find(|part| x < part.x + part.width);
            if let Some(part) = part.or(line.parts.last()) {
                let own = part.text.index_for_x(x - part.x - part.text_x).unwrap_or(0);
                found = (part.range.start + own).min(part.range.end);
            }
            if at.y < bottom {
                break;
            }
        }
        found
    }
}

impl Part {
    /// The left edge of a byte, where the ends of the part include its icon and padding.
    fn edge(&self, at: usize) -> Pixels {
        if at <= self.range.start {
            self.x
        } else if at >= self.range.end {
            self.x + self.width
        } else {
            self.x + self.text_x + self.text.x_for_index(at - self.range.start)
        }
    }
}

impl Element for Flow {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;

    fn id(&self) -> Option<ElementId> {
        (!self.source.links.is_empty()).then(|| "links".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        Some(accesskit::Role::Label)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        node.set_value(self.source.text.to_string());
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let source = self.source.clone();
        let laid = self.laid.clone();
        let style = window.text_style();
        let id =
            window.request_measured_layout(Default::default(), move |known, space, window, _| {
                let room = known.width.unwrap_or(match space.width {
                    AvailableSpace::Definite(width) => width,
                    _ => Pixels::MAX,
                });
                let mut laid = laid.borrow_mut();
                let laid = match laid.take().filter(|laid| laid.room == room) {
                    Some(kept) => laid.insert(kept),
                    None => laid.insert(source.lay(room, &style, window)),
                };
                size(laid.width.ceil().min(room), laid.height)
            });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepared {
        let mut laid = self.laid.borrow_mut();
        let stale = laid.as_ref().is_none_or(|laid| {
            laid.width > bounds.size.width + px(1.) || laid.room + px(1.) < bounds.size.width
        });
        if stale {
            *laid = Some(
                self.source
                    .lay(bounds.size.width, &window.text_style(), window),
            );
        }
        let align = window.text_style().text_align;
        let mut links = Vec::new();
        let mut marks = Vec::new();
        let mut top = bounds.top();
        for line in laid.iter_mut().flat_map(|laid| &mut laid.lines) {
            let spare = (bounds.size.width - line.width).max(Pixels::ZERO);
            let left = bounds.left()
                + match align {
                    TextAlign::Left => Pixels::ZERO,
                    TextAlign::Center => spare / 2.,
                    TextAlign::Right => spare,
                };
            for part in &mut line.parts {
                let start = left + part.x;
                if let Some(link) = self.source.links.iter().position(|(range, _)| {
                    range.start <= part.range.start && part.range.end <= range.end
                }) {
                    links.push((
                        Bounds::new(point(start, top), size(part.width, line.height)),
                        link,
                    ));
                }
                if let Some((x, mark)) = &part.mark {
                    let side = (part.text_x - *x) / (1. + MARK_GAP);
                    let area = Bounds::new(
                        point(start + *x, top + (line.height - side) / 2.),
                        size(side, side),
                    );
                    if let Some(image) = mark.image.clone().use_render_image(window, cx) {
                        marks.push((area, image));
                    }
                }
            }
            top += line.height;
        }
        Prepared {
            hitbox: (!links.is_empty())
                .then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal)),
            links,
            marks,
        }
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepared: &mut Prepared,
        window: &mut Window,
        cx: &mut App,
    ) {
        let align = window.text_style().text_align;
        let laid = self.laid.borrow();
        let mut top = bounds.top();
        for line in laid.iter().flat_map(|laid| &laid.lines) {
            let spare = (bounds.size.width - line.width).max(Pixels::ZERO);
            let left = bounds.left()
                + match align {
                    TextAlign::Left => Pixels::ZERO,
                    TextAlign::Center => spare / 2.,
                    TextAlign::Right => spare,
                };
            for part in &line.parts {
                let own =
                    (line.height - part.text.ascent - part.text.descent) / 2. + part.text.ascent;
                let origin = point(left + part.x + part.text_x, top + line.baseline - own);
                let _ = part
                    .text
                    .paint(origin, line.height, TextAlign::Left, None, window, cx);
            }
            top += line.height;
        }
        for (area, image) in prepared.marks.drain(..) {
            let _ = window.paint_image(area, area, Default::default(), image, 0, false);
        }
        if let (Some(id), Some(hitbox)) = (id, prepared.hitbox.take()) {
            follow_links(
                id,
                hitbox,
                std::mem::take(&mut prepared.links),
                &self.source,
                window,
            );
        }
    }
}

fn follow_links(
    id: &GlobalElementId,
    hitbox: Hitbox,
    areas: Vec<(Bounds<Pixels>, usize)>,
    source: &Rc<Source>,
    window: &mut Window,
) {
    let areas = Rc::new(areas);
    let find = move |position: Point<Pixels>| {
        areas
            .iter()
            .find(|(area, _)| area.contains(&position))
            .copied()
    };
    let on = find.clone();
    let at = move |position: Point<Pixels>| on(position).map(|(_, link)| link);
    // A tap presses and releases within one frame, so both are heard from the start.
    window.with_element_state::<Rc<Cell<Option<usize>>>, _>(id, |pressed, window| {
        let pressed = pressed.unwrap_or_default();
        let (held, over, on) = (pressed.clone(), hitbox.clone(), at.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
            if phase == gpui::DispatchPhase::Bubble && over.is_hovered(window) {
                held.set(on(event.position));
            }
        });
        let (held, over, own) = (pressed.clone(), hitbox.clone(), source.clone());
        window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
            // The row around the text also answers to a hold, so the link has to hear it first.
            if phase == gpui::DispatchPhase::Capture
                && event.phase == gpui::TouchPhase::Started
                && over.is_hovered_at(event.start_position, window)
                && let Some((area, link)) = find(event.start_position)
                && let Some((_, url)) = own.links.get(link)
                && (own.hold)(url, area, window, cx)
            {
                held.take();
                window.prevent_default();
                cx.stop_propagation();
            }
        });
        let (held, source) = (pressed.clone(), source.clone());
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == gpui::DispatchPhase::Bubble
                && let Some(down) = held.take()
                && hitbox.is_hovered(window)
                && at(event.position) == Some(down)
                && let Some((_, url)) = source.links.get(down)
            {
                (source.follow)(url, window, cx);
            }
        });
        ((), pressed)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str, pills: &[Range<usize>], room: f32) -> Vec<String> {
        let x: Vec<_> = (0..=text.len()).map(|at| (at, px(at as f32))).collect();
        let mut stops = breaks(text);
        stops.retain(|stop| {
            !pills
                .iter()
                .any(|pill| pill.start < *stop && *stop < pill.end)
        });
        stops.extend(pills.iter().flat_map(|pill| [pill.start, pill.end]));
        stops.sort_unstable();
        wrap(text, 0..text.len(), &stops, &x, pills, px(room))
            .into_iter()
            .filter_map(|line| text.get(line).map(str::to_owned))
            .collect()
    }

    #[test]
    fn lines_break_at_words_then_characters_and_never_inside_a_pill() {
        for (text, pills, room, expected) in [
            ("one two three", None, 7., vec!["one two ", "three"]),
            ("abcdefgh", None, 3., vec!["abc", "def", "gh"]),
            ("an abcdefgh", None, 4., vec!["an ", "abcd", "efgh"]),
            (
                "see a file here",
                Some(4..10),
                8.,
                vec!["see ", "a file ", "here"],
            ),
            (
                "a file here",
                Some(0..6),
                3.,
                vec!["a file", " ", "her", "e"],
            ),
            ("你好世界", None, 6., vec!["你好", "世界"]),
            ("", None, 4., vec![""]),
        ] {
            let pills: Vec<_> = pills.into_iter().collect();
            assert_eq!(lines(text, &pills, room), expected, "{text}");
        }
    }
}
