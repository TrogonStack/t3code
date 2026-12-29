mod code;
mod contrast;
mod fold;
mod inline;
mod links;
mod list;
mod math;
mod review;
mod sections;
pub(super) mod spoken;
pub(super) mod spotlight;
mod table;
use super::{
    App, Entry,
    appearance::{Palette, tint},
    draft::syntax::Source,
};
use crate::net::media::Asset;
use gpui::{
    Context, Div, FontStyle, FontWeight, HighlightStyle, Rgba, SharedString, StrikethroughStyle,
    StyledText, Window, div, prelude::*, px, rgb,
};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use spotlight::Shown;
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

const HAIRLINE: f32 = 1. / 3.;

#[derive(Default)]
pub(super) struct Cache(VecDeque<Cached>);

struct Cached {
    id: String,
    math: bool,
    text: Arc<str>,
    blocks: Rc<[Block]>,
}

impl Cache {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    // Only rows requested by the virtual list are parsed. Streaming replaces the
    // Arc for one row, so unchanged rows keep their tokenization jobs.
    pub(super) fn blocks(&mut self, entry: &Entry, math: bool) -> Rc<[Block]> {
        if let Some(pos) = self.0.iter().position(|row| row.id == entry.id)
            && let Some(row) = self.0.remove(pos)
            && row.math == math
            && (Arc::ptr_eq(&row.text, &entry.text) || row.text == entry.text)
        {
            let blocks = row.blocks.clone();
            self.0.push_front(row);
            return blocks;
        }
        let blocks: Rc<[Block]> = if entry.kind == crate::thread::Kind::User {
            user(&entry.text, math)
        } else {
            let mut blocks = fold::reply(&entry.text, math, 0);
            spoken::seat(&mut blocks, &mut 0);
            blocks
        }
        .into();
        self.0.truncate(47);
        self.0.push_front(Cached {
            id: entry.id.clone(),
            math,
            text: entry.text.clone(),
            blocks: blocks.clone(),
        });
        blocks
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Style {
    strong: bool,
    emphasis: bool,
    strike: bool,
    code: bool,
    link: bool,
}

#[derive(Default)]
struct Text {
    body: String,
    equations: Vec<(Range<usize>, math::Equation)>,
    spans: Vec<(Range<usize>, Style)>,
    links: Vec<(Range<usize>, String)>,
    marks: Vec<(Range<usize>, Badge)>,
    /// Its number in the reply, and where this part of it starts.
    seat: u32,
    from: usize,
}

#[derive(Clone)]
enum Badge {
    File(&'static str),
    Host(String),
    Chip { look: String, boxed: bool },
}

#[derive(Clone, Copy)]
struct Look {
    ink: Ink,
    fence: Rgba,
    border: Rgba,
    code_text: u32,
    code_size: f32,
    size: f32,
    line_height: f32,
    mono: &'static str,
    light: bool,
}

/// The color of a chip that reads on every surface it can stand on.
pub(super) fn chip_color(color: u32, p: Palette) -> u32 {
    let surfaces: Vec<_> = [(p.bubble, p.bubble_text), (p.bg, p.text), (p.card, p.text)]
        .into_iter()
        .filter(|(_, own)| contrast::dark(*own) == contrast::dark(p.text))
        .map(|(surface, _)| surface)
        .collect();
    contrast::accent(color, &surfaces, 5.)
}

fn readable(color: u32, p: Palette, user: bool) -> u32 {
    type Seen = ([u32; 6], HashMap<u32, u32>);
    thread_local! {
        static SEEN: RefCell<Seen> = RefCell::default();
    }
    let text = if user { p.bubble_text } else { p.text };
    let key = [p.bubble, p.bubble_text, p.bg, p.card, p.text, text];
    SEEN.with_borrow_mut(|(kept, colors)| {
        if *kept != key {
            colors.clear();
            *kept = key;
        }
        *colors.entry(color).or_insert_with(|| {
            let surfaces: Vec<_> = [(p.bubble, p.bubble_text), (p.bg, p.text), (p.card, p.text)]
                .into_iter()
                .filter(|(_, own)| contrast::dark(*own) == contrast::dark(text))
                .map(|(surface, _)| surface)
                .collect();
            contrast::accent(color, &surfaces, 5.)
        })
    })
}

#[derive(Clone, Copy)]
struct Ink {
    text: u32,
    link: u32,
    palette: Palette,
    user: bool,
    code: gpui::Rgba,
    mono: &'static str,
    reading: Option<spotlight::Reading>,
}

impl Ink {
    fn new(p: Palette, user: bool, mono: &'static str) -> Self {
        if user {
            Self {
                text: p.bubble_text,
                link: contrast::readable(p.link, p.bubble),
                palette: p,
                user,
                code: tint(p.bubble_text, 0.78),
                mono,
                reading: None,
            }
        } else {
            Self {
                text: p.text,
                link: p.link,
                palette: p,
                user,
                code: rgb(p.muted),
                mono,
                reading: None,
            }
        }
    }

    fn accent(self, look: &str) -> u32 {
        if look == "missing" {
            self.text
        } else {
            readable(super::tiles::accent(look), self.palette, self.user)
        }
    }
}

impl Text {
    fn push(&mut self, value: &str, style: Style) {
        let start = self.body.len();
        self.body.push_str(value);
        if !value.is_empty() && style != Style::default() {
            self.spans.push((start..self.body.len(), style));
        }
    }

    fn file(&mut self, file: links::File, link: &str) {
        let start = self.body.len();
        self.push(&file.label, Style::default());
        self.marks
            .push((start..self.body.len(), Badge::File(file.icon)));
        self.links.push((start..self.body.len(), link.to_owned()));
    }

    fn cut(&mut self, end: usize) {
        self.body.truncate(end);
        self.spans.retain(|(range, _)| range.end <= end);
        self.links.retain(|(range, _)| range.end <= end);
        self.marks.retain(|(range, _)| range.end <= end);
        self.equations.retain(|(range, _)| range.end <= end);
    }

    /// The text as runs of one look each, or None when GPUI's own text can draw it.
    fn runs(&self, ink: Ink) -> Option<Vec<inline::Run>> {
        let plain = self.marks.is_empty() && self.links.is_empty();
        if plain && !self.spans.iter().any(|(_, style)| style.code) {
            return None;
        }
        let mut edges: Vec<_> = [0, self.body.len()]
            .into_iter()
            .chain(self.spans.iter().flat_map(|(r, _)| [r.start, r.end]))
            .chain(self.marks.iter().flat_map(|(r, _)| [r.start, r.end]))
            .collect();
        edges.sort_unstable();
        edges.dedup();
        let mut spans = self.spans.iter().peekable();
        let mut marks = self.marks.iter().peekable();
        let runs = edges.windows(2).filter_map(|pair| {
            let &[start, end] = pair else { return None };
            while spans.next_if(|(range, _)| range.end <= start).is_some() {}
            while marks.next_if(|(range, _)| range.end <= start).is_some() {}
            let style = spans
                .peek()
                .filter(|(range, _)| range.start <= start)
                .map_or_else(Style::default, |(_, style)| *style);
            let badge = marks
                .peek()
                .filter(|(range, _)| range.start == start)
                .map(|(_, badge)| badge);
            let (mark, chip, pill) = match badge {
                Some(Badge::File(icon)) => {
                    let color = ink.accent("mention");
                    (links::file_mark(icon), Some(color), true)
                }
                Some(Badge::Host(host)) => (links::host_mark(host, ink.link), None, false),
                Some(Badge::Chip { look, boxed }) => {
                    let color = ink.accent(look);
                    let label = self.body.get(start..end).unwrap_or_default();
                    let name = label.rsplit_once(" · ").map_or(label, |(name, _)| name);
                    (links::chip_mark(look, name, color), Some(color), *boxed)
                }
                None => (None, None, false),
            };
            let color = if let Some(color) = chip {
                Some(rgb(color).into())
            } else if style.link {
                Some(rgb(ink.link).into())
            } else {
                style.code.then(|| ink.code.into())
            };
            Some(inline::Run {
                range: start..end,
                style,
                color,
                mark,
                chip: chip.is_some(),
                pill,
            })
        });
        Some(runs.collect())
    }

    fn equation(&mut self, tex: String, display: bool) {
        let start = self.body.len();
        self.body.push_str(&tex);
        if self.equations.len() < 32 && !tex.is_empty() {
            self.equations
                .push((start..self.body.len(), math::Equation::new(tex, display)));
        }
    }

    fn rich(&self, ink: Ink, row: &SharedString, size: f32, cx: &Context<App>) -> gpui::AnyElement {
        if self.equations.is_empty() {
            return self.view(ink, row, cx);
        }
        let mut line = div().flex().flex_wrap().items_center().min_w_0();
        let mut start = 0;
        for (i, (range, eq)) in self.equations.iter().enumerate() {
            let formula = eq.view(row, size, ink.text, cx);
            let formula = match ink.reading {
                Some(reading) => {
                    let part = self.part(range.clone());
                    let formula = formula.into_any_element();
                    spotlight::over(&part, Shown::Whole, reading, formula, row, cx)
                }
                None => formula.into_any_element(),
            };
            if start < range.start {
                line = line.child(
                    div()
                        .id(("before", i))
                        .min_w_0()
                        .child(self.part(start..range.start).view(ink, row, cx)),
                );
            }
            line = line.child(div().id(("math", i)).min_w_0().max_w_full().child(formula));
            start = range.end;
        }
        if start < self.body.len() {
            line = line.child(
                div()
                    .min_w_0()
                    .child(self.part(start..self.body.len()).view(ink, row, cx)),
            );
        }
        line.into_any_element()
    }

    fn part(&self, part: Range<usize>) -> Self {
        let from = self.from + part.start;
        let within = |r: &Range<usize>| {
            let a = r.start.max(part.start);
            let b = r.end.min(part.end);
            (a < b).then(|| a - part.start..b - part.start)
        };
        Self {
            body: self.body[part.clone()].to_owned(),
            spans: self
                .spans
                .iter()
                .filter_map(|(r, s)| Some((within(r)?, *s)))
                .collect(),
            links: self
                .links
                .iter()
                .filter_map(|(r, s)| Some((within(r)?, s.clone())))
                .collect(),
            marks: self
                .marks
                .iter()
                .filter_map(|(r, badge)| Some((within(r)?, badge.clone())))
                .collect(),
            seat: self.seat,
            from,
            ..Default::default()
        }
    }

    fn view(&self, ink: Ink, row: &SharedString, cx: &Context<App>) -> gpui::AnyElement {
        if let Some(runs) = self.runs(ink) {
            let (app, own) = (cx.weak_entity(), row.clone());
            let follow = Rc::new(move |url: &str, window: &mut Window, cx: &mut gpui::App| {
                let _ = app.update(cx, |app, cx| app.follow_link(url, &own, window, cx));
            });
            let (app, own) = (cx.weak_entity(), row.clone());
            let hold = Rc::new(
                move |url: &str, area, window: &mut Window, cx: &mut gpui::App| {
                    app.update(cx, |app, cx| app.hold_link(url, &own, area, window, cx))
                        .unwrap_or_default()
                },
            );
            let links = self.links.clone();
            let flow = inline::Flow::new(self.body.clone(), runs, links, ink.mono, follow, hold);
            let Some(reading) = ink.reading else {
                return flow.into_any_element();
            };
            let shown = Shown::Mixed(flow.shape());
            return spotlight::over(self, shown, reading, flow.into_any_element(), row, cx);
        }
        let text = StyledText::new(self.body.clone()).with_highlights(self.spans.iter().map(
            |(range, style)| {
                (
                    range.clone(),
                    HighlightStyle {
                        font_weight: style.strong.then_some(FontWeight::BOLD),
                        font_style: style.emphasis.then_some(FontStyle::Italic),
                        strikethrough: style.strike.then_some(StrikethroughStyle {
                            thickness: px(1.),
                            color: None,
                        }),
                        ..Default::default()
                    },
                )
            },
        ));
        let Some(reading) = ink.reading else {
            return text.into_any_element();
        };
        let shown = Shown::Plain(text.layout().clone());
        spotlight::over(self, shown, reading, text.into_any_element(), row, cx)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Marker {
    Bullet,
    Number(u64),
    Task(bool),
}

pub(super) struct Block {
    quote: bool,
    place: Option<list::Place>,
    marker: Option<Marker>,
    starts_list: bool,
    content: Content,
}

impl Block {
    fn alone(content: Content) -> Self {
        Self {
            quote: false,
            place: None,
            marker: None,
            starts_list: false,
            content,
        }
    }

    fn apart(&self) -> bool {
        matches!(
            self.content,
            Content::Code(_) | Content::Table(..) | Content::Image { .. } | Content::Clip(_)
        )
    }

    fn is_box(&self) -> bool {
        matches!(self.content, Content::Fold(_) | Content::Template(_))
    }

    // A heading keeps its own space only where a text segment starts; after other text the
    // two margins collapse.
    fn gap(&self, previous: Option<&Self>) -> f32 {
        let heading = matches!(self.content, Content::Prose(_, Some(_)));
        let note = |block: &Self| matches!(block.content, Content::Review(_));
        if note(self) || previous.is_some_and(note) {
            return if previous.is_some() { 7. } else { 0. };
        }
        let previous = match (self.is_box(), previous) {
            (own, Some(previous)) if own || previous.is_box() => {
                let sides = f32::from(u8::from(own) + u8::from(previous.is_box()));
                return 7. * sides + if heading { 8. } else { 0. };
            }
            (true, None) => return 7.,
            (_, previous) => previous,
        };
        let Some(previous) = previous else {
            return if heading { 8. } else { 0. };
        };
        let plain = |block: &Self| matches!(block.content, Content::Prose(_, None));
        if previous.place.is_some() && self.marker.is_some() && plain(previous) && plain(self) {
            let new_list = self.place.map(|place| place.depth) == Some(0) && self.starts_list;
            return if new_list { 8. } else { 0. };
        }
        let after = if previous.apart() { 12. } else { 8. };
        let after_quote = previous.quote && !self.quote;
        let before = match self.content {
            Content::Divider => 8.,
            _ if heading && (previous.apart() || after_quote) => 8.,
            _ if self.apart() => 4.,
            _ => 0.,
        };
        after + before
    }
}

enum Content {
    Image { url: String, alt: String },
    Clip(Clip),
    Prose(Text, Option<usize>),
    Code(code::Fence),
    Table(Vec<Vec<Text>>, Vec<Alignment>),
    Divider,
    Fold(fold::Fold),
    Template(sections::Template),
    Review(review::Note),
}

#[derive(Debug, PartialEq)]
pub(super) struct Clip {
    pub key: String,
    pub name: String,
    pub kind: super::clips::Kind,
}

struct List {
    next: Option<u64>,
    kind: Marker,
    first: usize,
}

#[derive(Default)]
struct Document {
    blocks: Vec<Block>,
    text: Text,
    heading: Option<usize>,
    quotes: usize,
    lists: Vec<List>,
    marker: Option<Marker>,
}

impl Document {
    fn add(&mut self, content: Content) {
        self.blocks.push(Block {
            quote: self.quotes > 0,
            place: self.lists.last().map(|list| list::Place {
                depth: self.lists.len() - 1,
                kind: list.kind,
                widest: 0,
            }),
            starts_list: self
                .lists
                .last()
                .is_some_and(|list| list.first == self.blocks.len()),
            marker: self.marker.take(),
            content,
        });
    }

    fn mark(&mut self, marker: Marker) {
        if let Some(list) = self.lists.last_mut() {
            list.kind = marker;
            self.marker = Some(marker);
        }
    }

    // Every number in a list is as wide as the last one.
    fn close_list(&mut self) {
        self.flush();
        let Some(list) = self.lists.pop() else {
            return;
        };
        let (depth, widest) = (self.lists.len(), list.next.unwrap_or(1).saturating_sub(1));
        for block in self.blocks.iter_mut().skip(list.first) {
            if let Some(place) = &mut block.place
                && place.depth == depth
            {
                place.widest = widest;
            }
        }
    }

    // An item without text still shows its bullet.
    fn close_item(&mut self) {
        self.flush();
        if self.marker.is_some() {
            self.add(Content::Prose(Text::default(), None));
        }
    }

    fn flush(&mut self) {
        if !self.text.body.is_empty() {
            let text = std::mem::take(&mut self.text);
            self.add(Content::Prose(text, self.heading));
        }
    }
}

/// What the chip of a destination looks like, and its label when the destination holds it.
/// A chip with a label of its own is one unbreakable box, as is a file with its size.
fn chip(destination: &str) -> Option<(String, Option<String>)> {
    if let Some(rest) = destination.strip_prefix("t3-context://v1/") {
        let look = rest.split('/').next().unwrap_or_default();
        return Some((look.to_owned(), None));
    }
    if crate::composer_context::thread_link(destination).is_some() {
        return Some(("thread".to_owned(), None));
    }
    if !destination.starts_with("t3-citation://v1/") {
        return None;
    }
    let url = url::Url::parse(destination).ok()?;
    let value = |key: &str| {
        let mut own = url.query_pairs().filter(|(name, _)| name == key);
        let (_, value) = own.next()?;
        own.next().is_none().then_some(value)
    };
    let place = |key| value(key)?.parse::<u64>().ok();
    let whole = value("prefix").is_some()
        && value("suffix").is_some()
        && !value("text")?.trim().is_empty()
        && place("start")? < place("end")?
        && url.path().split('/').count() == 4;
    if !whole {
        return None;
    }
    let said = ["comment", "text"].into_iter().find_map(|key| {
        let (_, value) = url.query_pairs().find(|(name, _)| name == key)?;
        let words = value.split_whitespace().collect::<Vec<_>>().join(" ");
        (!words.is_empty()).then_some(words)
    })?;
    let mut label: String = said.chars().take(64).collect();
    if label.len() < said.len() {
        label.push('…');
    }
    Some(("citation".to_owned(), Some(label)))
}

/// The path on the host that a link names.
pub(super) fn file_path(destination: &str) -> Option<String> {
    links::file(destination).map(|file| file.path)
}

fn web_link(destination: &str) -> bool {
    url::Url::parse(destination)
        .is_ok_and(|url| matches!(url.scheme(), "https" | "http") && url.has_host())
}

/// The path and line that the destination of a link to a file names.
pub(super) fn linked_file(destination: &str) -> Option<(String, Option<usize>)> {
    let file = links::file(destination)?;
    Some((file.path, file.line.map(|line| line as usize)))
}

pub(super) fn file_icon(name: &str) -> Option<Arc<gpui::Image>> {
    links::file_mark(links::icon(name)).map(|mark| mark.image)
}

pub(super) fn images(blocks: &[Block]) -> Vec<(String, String)> {
    fn collect(blocks: &[Block], found: &mut Vec<(String, String)>) {
        for block in blocks {
            match &block.content {
                Content::Image { url, alt } if found.iter().all(|(seen, _)| seen != url) => {
                    found.push((url.clone(), alt.clone()));
                }
                Content::Fold(fold) => collect(fold.body(), found),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    collect(blocks, &mut found);
    found
}

/// The sound or video that a message shows as if it were an image.
fn clip(source: &str, alt: &str) -> Option<Clip> {
    let web = url::Url::parse(source)
        .ok()
        .filter(crate::net::remote_image::allowed);
    let (key, path) = match web {
        Some(url) => (source.to_owned(), links::decode(url.path())),
        None => {
            let path = file_path(source)?;
            (Asset::File(path.clone()).key(), path)
        }
    };
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    let kind = super::clips::Kind::named(name)?;
    let name = if alt.trim().is_empty() { name } else { alt };
    Some(Clip {
        key,
        name: name.to_owned(),
        kind,
    })
}

/// How the app loads the image that a message shows, or None when it cannot.
fn image_source(source: &str) -> Option<String> {
    if web_image(source) {
        return Some(source.to_owned());
    }
    let path = source.split(['?', '#']).next()?;
    let path = path.strip_prefix("file://").unwrap_or(path);
    crate::net::activity::picture(&links::decode(path))
        .map(|path| Asset::File(path.to_owned()).key())
}

pub(super) fn web_image(source: &str) -> bool {
    url::Url::parse(source).is_ok_and(|url| crate::net::remote_image::allowed(&url))
}

fn html_image(tag: &str, embed: Embeds) -> Option<Content> {
    use std::sync::LazyLock;
    static ATTR: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"(?i)\s+([\w:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap()
    });
    let tag = tag.trim();
    if !tag.get(..4)?.eq_ignore_ascii_case("<img")
        || !tag[4..].starts_with(char::is_whitespace)
        || !tag.ends_with('>')
    {
        return None;
    }
    let mut url = String::new();
    let mut alt = String::new();
    for attr in ATTR.captures_iter(tag) {
        let value = attr
            .get(2)
            .or_else(|| attr.get(3))
            .or_else(|| attr.get(4))?
            .as_str()
            .replace("&amp;", "&");
        if attr[1].eq_ignore_ascii_case("src") {
            url = value;
        } else if attr[1].eq_ignore_ascii_case("alt") {
            alt = value;
        }
    }
    embed(&url, &alt)
}

#[cfg(test)]
fn parse(markdown: &str) -> Vec<Block> {
    parse_with_math(markdown, false)
}

fn user(markdown: &str, math: bool) -> Vec<Block> {
    let Some(parts) = review::split(markdown) else {
        return parse_with_math(markdown, math);
    };
    let mut blocks = Vec::new();
    for part in parts {
        match part {
            review::Part::Text(text) => blocks.extend(parse_with_math(text, math)),
            review::Part::Note(note) => blocks.push(Block::alone(Content::Review(*note))),
        }
    }
    blocks
}

fn closed_fence(raw: &str) -> bool {
    let Some(first) = raw.chars().next().filter(|c| matches!(c, '`' | '~')) else {
        return false;
    };
    let width = raw.chars().take_while(|c| *c == first).count();
    raw.trim_end().rsplit_once('\n').is_some_and(|(_, line)| {
        let close = line.trim().trim_start_matches('>').trim_start();
        close.len() >= width && close.chars().all(|c| c == first)
    })
}

/// What to show for an image with this source and description. None keeps it a link.
type Embeds<'a> = &'a dyn Fn(&str, &str) -> Option<Content>;

fn parse_with_math(markdown: &str, enabled: bool) -> Vec<Block> {
    parse_with(markdown, enabled, &|source, alt| {
        clip(source, alt).map(Content::Clip).or_else(|| {
            image_source(source).map(|url| Content::Image {
                url,
                alt: alt.to_owned(),
            })
        })
    })
}

fn parse_with(markdown: &str, enabled: bool, embed: Embeds) -> Vec<Block> {
    let mut doc = Document::default();
    let mut style = Style::default();
    let mut links = Vec::new();
    let mut table = Vec::new();
    let mut row = Vec::new();
    let mut options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    options.set(Options::ENABLE_MATH, enabled);
    let mut in_table = false;
    let mut align = Vec::new();
    let mut events = Parser::new_ext(markdown, options).into_offset_iter();
    while let Some((event, span)) = events.next() {
        match event {
            Event::Html(ref text) | Event::InlineHtml(ref text)
                if !in_table
                    && links.is_empty()
                    && let Some(image) = html_image(text, embed) =>
            {
                doc.flush();
                doc.add(image);
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                doc.text.push(&text, style)
            }
            Event::InlineMath(tex) => doc.text.equation(tex.into_string(), false),
            Event::DisplayMath(tex) if !in_table && links.is_empty() => {
                doc.flush();
                doc.text.equation(tex.into_string(), true);
                doc.flush();
            }
            Event::DisplayMath(tex) => doc.text.equation(tex.into_string(), true),
            Event::Code(code)
                if links.is_empty()
                    && let Some(file) = links::inline_file(&code) =>
            {
                doc.text.file(file, &code)
            }
            Event::Code(code) => doc.text.push(
                &code,
                Style {
                    code: true,
                    ..style
                },
            ),
            Event::HardBreak | Event::SoftBreak => doc.text.push("\n", style),
            Event::Start(Tag::Strong) => style.strong = true,
            Event::End(TagEnd::Strong) => style.strong = false,
            Event::Start(Tag::Emphasis) => style.emphasis = true,
            Event::End(TagEnd::Emphasis) => style.emphasis = false,
            Event::Start(Tag::Strikethrough) => style.strike = true,
            Event::End(TagEnd::Strikethrough) => style.strike = false,
            Event::Start(Tag::Image { dest_url, .. })
                if !in_table && links.is_empty() && embed(&dest_url, "").is_some() =>
            {
                let mut alt = String::new();
                let mut depth = 0usize;
                for (ev, _) in events.by_ref() {
                    match ev {
                        Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                        Event::SoftBreak | Event::HardBreak => alt.push(' '),
                        Event::Start(Tag::Image { .. }) => depth += 1,
                        Event::End(TagEnd::Image) if depth == 0 => break,
                        Event::End(TagEnd::Image) => depth -= 1,
                        _ => {}
                    }
                }
                if doc.text.body.trim().is_empty() {
                    doc.text = Text::default();
                }
                doc.flush();
                if let Some(content) = embed(&dest_url, &alt) {
                    doc.add(content);
                }
            }
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                let start = doc.text.body.len();
                let previous = style.link;
                style.link = previous || web_link(&dest_url);
                links.push((start, previous, dest_url));
            }
            Event::End(TagEnd::Link | TagEnd::Image) => {
                if let Some((start, previous, dest)) = links.pop() {
                    if !style.link
                        && let Some(file) = links::file(&dest)
                    {
                        doc.text.cut(start);
                        doc.text.file(file, &dest);
                    } else if let Some((look, label)) = chip(&dest) {
                        if let Some(label) = label {
                            doc.text.cut(start);
                            doc.text.push(&label, style);
                        } else if doc.text.body.len() == start {
                            doc.text.push("Attachment", style);
                        }
                        let range = start..doc.text.body.len();
                        let boxed = matches!(&*look, "image" | "video" | "file" | "citation");
                        let chip = Badge::Chip { look, boxed };
                        doc.text.marks.push((range.clone(), chip));
                        doc.text.links.push((range, dest.to_string()));
                        style.link = previous;
                        continue;
                    } else if doc.text.body.len() == start {
                        let host = url::Url::parse(&dest)
                            .ok()
                            .and_then(|url| url.host_str().map(str::to_owned));
                        doc.text.push(host.as_deref().unwrap_or("Link"), style);
                    }
                    if !previous && style.link {
                        doc.text
                            .links
                            .push((start..doc.text.body.len(), dest.to_string()));
                        if let Some(host) = url::Url::parse(&dest)
                            .ok()
                            .and_then(|url| url.host_str().map(str::to_owned))
                            .filter(|host| links::host_mark(host, 0).is_some())
                        {
                            doc.text
                                .marks
                                .push((start..doc.text.body.len(), Badge::Host(host)));
                        }
                    }
                    style.link = previous;
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                doc.flush();
                doc.heading = Some(level as usize);
            }
            Event::End(TagEnd::Heading(_)) => {
                doc.flush();
                doc.heading = None;
            }
            Event::Start(Tag::BlockQuote(_)) => {
                doc.flush();
                doc.quotes += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                doc.flush();
                doc.quotes -= 1;
            }
            Event::Start(Tag::List(start)) => {
                doc.close_item();
                doc.lists.push(List {
                    next: start,
                    kind: Marker::Bullet,
                    first: doc.blocks.len(),
                });
            }
            Event::End(TagEnd::List(_)) => doc.close_list(),
            Event::Start(Tag::Item) => {
                doc.flush();
                let next = doc.lists.last_mut().and_then(|list| list.next.as_mut());
                let marker = next.map_or(Marker::Bullet, |next| {
                    let number = *next;
                    *next = number.saturating_add(1);
                    Marker::Number(number)
                });
                doc.mark(marker);
            }
            Event::TaskListMarker(done) => doc.mark(Marker::Task(done)),
            Event::End(TagEnd::Item) => doc.close_item(),
            Event::End(TagEnd::Paragraph | TagEnd::HtmlBlock) => doc.flush(),
            Event::Start(Tag::CodeBlock(kind)) => {
                doc.flush();
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                let mut source = String::new();
                for (ev, _) in events.by_ref() {
                    match ev {
                        Event::Text(text) => source.push_str(&text),
                        Event::End(TagEnd::CodeBlock) => break,
                        _ => {}
                    }
                }
                if source.ends_with('\n') {
                    source.pop();
                }
                if enabled && language == "math" && closed_fence(&markdown[span]) {
                    doc.text.equation(source, true);
                    doc.flush();
                    continue;
                }
                doc.add(Content::Code(code::Fence {
                    language,
                    source,
                    syntax: Source::default(),
                    wrap: Rc::default(),
                    seat: 0,
                }));
            }
            Event::Rule => {
                doc.flush();
                doc.add(Content::Divider);
            }
            Event::Start(Tag::Table(columns)) => {
                doc.flush();
                align = columns;
                in_table = true;
            }
            Event::End(TagEnd::TableCell) => row.push(std::mem::take(&mut doc.text)),
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                table.push(std::mem::take(&mut row))
            }
            Event::End(TagEnd::Table) => {
                in_table = false;
                doc.add(Content::Table(
                    std::mem::take(&mut table),
                    std::mem::take(&mut align),
                ));
            }
            _ => {}
        }
    }
    doc.flush();
    if doc.blocks.is_empty() && !markdown.is_empty() {
        doc.text.push(markdown, style);
        doc.flush();
    }
    doc.blocks
}

pub(super) fn has_notes(blocks: &[Block]) -> bool {
    let note = |block: &Block| matches!(block.content, Content::Review(_));
    blocks.iter().any(note)
}

pub(super) fn blocks(markdown: &str) -> Rc<[Block]> {
    parse_with_math(markdown, false).into()
}

/// The text of a file, whose pictures can be files beside it.
pub(super) fn file_blocks(
    markdown: &str,
    math: bool,
    picture: &dyn Fn(&str) -> Option<String>,
) -> Rc<[Block]> {
    parse_with(markdown, math, &|source, alt| {
        picture(source).map(|url| Content::Image {
            url,
            alt: alt.to_owned(),
        })
    })
    .into()
}

// `width` is the space the text itself has.
pub(super) fn message(
    blocks: &[Block],
    app: &mut App,
    row: &SharedString,
    user: bool,
    width: f32,
    cx: &Context<App>,
) -> Div {
    let prefs = &app.settings.prefs.appearance;
    let ink = Ink::new(prefs.palette(), user, prefs.mono());
    lay_out(blocks, app, row, ink, width, cx)
}

/// A part of a Markdown file, where code in a sentence is as dark as the rest.
pub(super) fn file_part(
    blocks: &[Block],
    app: &mut App,
    row: &SharedString,
    width: f32,
    cx: &Context<App>,
) -> Div {
    let prefs = &app.settings.prefs.appearance;
    let p = prefs.palette();
    let ink = Ink {
        code: rgb(p.code_text),
        ..Ink::new(p, false, prefs.mono())
    };
    lay_out(blocks, app, row, ink, width, cx)
}

fn lay_out(
    blocks: &[Block],
    app: &mut App,
    row: &SharedString,
    ink: Ink,
    width: f32,
    cx: &Context<App>,
) -> Div {
    let prefs = &app.settings.prefs.appearance;
    let p = prefs.palette();
    let user = ink.user;
    let size = prefs.text_size();
    let scale = size / 16.;
    let mono = prefs.mono();
    let (fence, border) = if user {
        (tint(0, 0.16), tint(p.bubble_text, 0.3))
    } else {
        (rgb(p.code_bg), rgb(p.line))
    };
    let mut ink = Ink::new(p, user, mono);
    let reading = if user { None } else { app.reading(row) };
    ink.reading = reading.map(|lit| spotlight::Reading {
        lit,
        light: prefs.is_light(),
    });
    let look = Look {
        ink,
        fence,
        border,
        code_text: if user { p.bubble_text } else { p.code_text },
        code_size: prefs.transcript_code_size(),
        size,
        line_height: (23. * scale).round().max(18.),
        mono,
        light: prefs.is_light(),
    };
    let font = gpui::font(prefs.font());
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .line_height(px(look.line_height))
        .children(blocks.iter().enumerate().map(|(i, block)| {
            let indent = block
                .place
                .map_or(0., |place| place.indent(&font, size, cx));
            let inner = width - indent - if block.quote { 14. } else { 0. };
            let mut lead = look.line_height;
            let body =
                match &block.content {
                    Content::Image { url, alt } => {
                        app.remote_picture(row, ("markdown-image", i), url, alt, inner, cx)
                    }
                    Content::Clip(clip) => {
                        app.linked_clip(row, clip, if user { 20. } else { 10. }, inner, cx)
                    }
                    Content::Prose(text, heading) => {
                        let heading = heading.map(|level| {
                            let (base, minimum) = match level {
                                1 => (21., 16.),
                                2 => (19., 14.),
                                3 => (17., 13.),
                                _ => (15., 12.),
                            };
                            (base * scale).round().max(minimum)
                        });
                        if let Some(size) = heading {
                            lead = size * 1.35;
                        }
                        div()
                            .min_h(px(lead))
                            .when_some(heading, |d, size| {
                                d.font_weight(FontWeight::BOLD)
                                    .text_size(px(size))
                                    .line_height(px(lead))
                            })
                            .child(text.rich(look.ink, row, size, cx))
                    }
                    Content::Code(fence) => {
                        code::view(fence, &look, app, row, cx).relative().children(
                            spotlight::over_box(fence.seat..fence.seat + 1, ink.reading, cx),
                        )
                    }
                    Content::Table(rows, align) => {
                        let mut cells = rows.iter().flatten().map(|cell| cell.seat);
                        let first = cells.next().unwrap_or_default();
                        let seats = first..cells.next_back().unwrap_or(first) + 1;
                        // A cell only answers to taps; the table is tinted whole.
                        let mut look = look;
                        look.ink.reading = ink
                            .reading
                            .map(|own| spotlight::Reading { lit: None, ..own });
                        table::view(rows, align, &look, row, cx)
                            .relative()
                            .children(spotlight::over_box(seats, ink.reading, cx))
                    }
                    Content::Divider => div().h(px(1.)).bg(border),
                    Content::Fold(fold) => fold::view(fold, app, row, user, inner, cx),
                    Content::Template(template) => fold::template(template, app, row, cx),
                    Content::Review(note) => {
                        let id = format!("{row}-{i}");
                        app.comment_card(&note.comment, &id, row, note.own, (1., inner), cx)
                    }
                };
            let previous = i.checked_sub(1).and_then(|i| blocks.get(i));
            let gap = px(block.gap(previous));
            let joined = block.quote && previous.is_some_and(|previous| previous.quote);
            div()
                .id(("block", i))
                .min_w_0()
                .map(|d| if joined { d.pt(gap) } else { d.mt(gap) })
                .when(block.quote, |d| {
                    d.pl(px(12.)).border_l_2().border_color(if user {
                        rgb(p.bubble_text)
                    } else {
                        border
                    })
                })
                .child(
                    div()
                        .relative()
                        .min_w_0()
                        .pl(px(indent))
                        .when_some(block.place.zip(block.marker), |d, (place, marker)| {
                            d.child(place.marker(marker, indent, lead, look.ink))
                        })
                        .child(body),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread::Kind;

    #[test]
    fn image_gallery_preserves_source_order_and_ignores_code_and_local_files() {
        let blocks = parse(
            r#"Caption ![**one** 🐦](https://example.com/a "title")
![repeat](https://example.com/a)
<img alt='two' src="https://example.com/b">

`![code](https://example.com/c)` ![private](http://127.0.0.1/image) ![local](file:///photo)

~~~md
![sample](https://example.com/d)
~~~"#,
        );
        assert_eq!(
            images(&blocks),
            vec![
                ("https://example.com/a".into(), "one 🐦".into()),
                ("https://example.com/b".into(), "two".into())
            ]
        );
        assert!(matches!(&blocks[0].content, Content::Prose(t, _) if t.body.trim()=="Caption"));
    }

    #[test]
    fn math_follows_preference_and_keeps_incomplete_fences_as_code() {
        let input = "Solve $x^2$ now.\n\n~~~math\nx^2\n~~~\n\n~~~math\ny^2";
        let on = parse_with_math(input, true);
        assert!(matches!(&on[0].content,Content::Prose(t,_) if t.equations.len()==1));
        assert!(matches!(&on[1].content,Content::Prose(t,_) if t.equations.len()==1));
        assert!(matches!(&on[2].content, Content::Code(_)));
        let off = parse(input);
        assert!(
            matches!(&off[0].content,Content::Prose(t,_) if t.equations.is_empty() && t.body.contains("$x^2$"))
        );
        assert!(matches!(&off[1].content, Content::Code(_)));
    }

    #[gpui::test]
    fn code_actions_copy_source_and_remeasure_wrapped_row(cx: &mut gpui::TestAppContext) {
        use crate::app::{
            Environment, Update,
            tests::{draw, tap},
        };
        let (commands, _) = async_channel::unbounded();
        let source = "let label = \"hello world\"; ".repeat(5);
        let (_, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(640.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.open(1, "a".into(), "Thread".into(), cx);
            app.apply(
                1,
                Update::Transcript(
                    "a".into(),
                    vec![Entry {
                        id: "code".into(),
                        kind: Kind::Assistant,
                        text: format!("## Example\n\n~~~rust\n{source}\n~~~").into(),
                    }],
                ),
                cx,
            );
            app
        });
        draw(cx);
        let height = cx.debug_bounds("message-code").unwrap().size.height;
        tap(cx, "copy-code");
        assert_eq!(
            cx.read(|app| app.read_clipboard(gpui::ClipboardKind::Standard))
                .unwrap()
                .text(),
            Some(source)
        );
        tap(cx, "wrap-code");
        assert!(cx.debug_bounds("message-code").unwrap().size.height > height);
    }

    #[test]
    fn markdown_preserves_unicode_link_offsets_nested_styles_and_inert_markup() {
        let blocks = parse(
            "# Title\n\n> 😀 **[café](https://example.org)** and [local](file:///tmp/test) <b>literal</b>\n\n- [x] done\n- [ ] wait",
        );
        assert!(matches!(blocks[0].content, Content::Prose(_, Some(1))));
        assert!(blocks[1].quote);
        let Content::Prose(text, _) = &blocks[1].content else {
            panic!()
        };
        assert_eq!(text.links.len(), 2);
        assert_eq!(&text.body[text.links[0].0.clone()], "café");
        assert_eq!(
            linked_file(&text.links[1].1),
            Some(("/tmp/test".into(), None))
        );
        assert!(
            text.spans
                .iter()
                .any(|(_, style)| style.strong && style.link)
        );
        assert!(text.body.contains("test <b>literal</b>"));
        let Content::Prose(done, _) = &blocks[2].content else {
            panic!()
        };
        assert_eq!(done.body, "done");
        assert_eq!(blocks[2].marker, Some(Marker::Task(true)));
    }

    #[test]
    fn streaming_fence_replaces_only_changed_cached_message_and_keeps_table_cells() {
        let mut cache = Cache::default();
        let mut entry = Entry {
            id: "answer".into(),
            kind: Kind::Assistant,
            text: "~~~rust\nfn main".into(),
        };
        let old = cache.blocks(&entry, false);
        assert!(Rc::ptr_eq(&old, &cache.blocks(&entry, false)));
        entry.text = "~~~rust\nfn main() {}\n~~~\n\n| a | b |\n|---|---|\n| α | β |".into();
        let current = cache.blocks(&entry, false);
        assert!(!Rc::ptr_eq(&current, &old));
        let Content::Code(code::Fence {
            language, source, ..
        }) = &current[0].content
        else {
            panic!()
        };
        assert_eq!(language, "rust");
        assert_eq!(source, "fn main() {}");
        let Content::Table(rows, _) = &current[1].content else {
            panic!()
        };
        assert_eq!(rows[1][1].body, "β");
        cache.clear();
        assert!(!Rc::ptr_eq(&current, &cache.blocks(&entry, false)));
    }
}
