mod math;
use super::{
    App, Entry,
    appearance::{Palette, tint},
    draft::syntax::Source,
};
use gpui::{
    ClipboardItem, Context, Div, FontStyle, FontWeight, HighlightStyle, InteractiveText,
    SharedString, StrikethroughStyle, StyledText, div, prelude::*, px, rgb,
};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::{cell::Cell, collections::VecDeque, ops::Range, rc::Rc, sync::Arc};

#[derive(Default)]
pub(super) struct Cache(VecDeque<Cached>);

struct Cached {
    index: usize,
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
    pub(super) fn blocks(&mut self, index: usize, entry: &Entry, math: bool) -> Rc<[Block]> {
        if let Some(pos) = self.0.iter().position(|row| row.index == index) {
            let row = self.0.remove(pos).unwrap();
            if row.math == math && (Arc::ptr_eq(&row.text, &entry.text) || row.text == entry.text) {
                let blocks = row.blocks.clone();
                self.0.push_front(row);
                return blocks;
            }
        }
        let blocks: Rc<[Block]> = parse_with_math(&entry.text, math).into();
        self.0.truncate(47);
        self.0.push_front(Cached {
            index,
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
}

#[derive(Clone, Copy)]
struct Ink {
    text: u32,
    link: u32,
    code: gpui::Rgba,
    mono: &'static str,
}

impl Ink {
    fn new(p: Palette, user: bool, mono: &'static str) -> Self {
        if user {
            Self {
                text: p.bubble_text,
                link: p.link,
                code: tint(p.bubble_text, 0.78),
                mono,
            }
        } else {
            Self {
                text: p.text,
                link: p.link,
                code: rgb(p.muted),
                mono,
            }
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

    fn equation(&mut self, tex: String, display: bool) {
        let start = self.body.len();
        self.body.push_str(&tex);
        if self.equations.len() < 32 && !tex.is_empty() {
            self.equations
                .push((start..self.body.len(), math::Equation::new(tex, display)));
        }
    }

    fn rich(&self, ink: Ink, index: usize, size: f32, cx: &Context<App>) -> gpui::AnyElement {
        if self.equations.is_empty() {
            return self.view(ink);
        }
        let mut line = div().flex().flex_wrap().items_center().min_w_0();
        let mut start = 0;
        for (i, (range, eq)) in self.equations.iter().enumerate() {
            if start < range.start {
                line = line.child(
                    div()
                        .id(("before", i))
                        .min_w_0()
                        .child(self.part(start..range.start).view(ink)),
                );
            }
            line = line.child(
                div()
                    .id(("math", i))
                    .min_w_0()
                    .max_w_full()
                    .child(eq.view(index, size, ink.text, cx)),
            );
            start = range.end;
        }
        if start < self.body.len() {
            line = line.child(
                div()
                    .min_w_0()
                    .child(self.part(start..self.body.len()).view(ink)),
            );
        }
        line.into_any_element()
    }

    fn part(&self, part: Range<usize>) -> Self {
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
            ..Default::default()
        }
    }

    fn view(&self, ink: Ink) -> gpui::AnyElement {
        let text = StyledText::new(self.body.clone())
            .with_highlights(self.spans.iter().map(|(range, style)| {
                let color = if style.link {
                    Some(rgb(ink.link).into())
                } else {
                    style.code.then(|| ink.code.into())
                };
                (
                    range.clone(),
                    HighlightStyle {
                        color,
                        font_weight: style.strong.then_some(FontWeight::BOLD),
                        font_style: style.emphasis.then_some(FontStyle::Italic),
                        strikethrough: style.strike.then_some(StrikethroughStyle {
                            thickness: px(1.),
                            color: None,
                        }),
                        ..Default::default()
                    },
                )
            }))
            .with_font_family_overrides(
                self.spans
                    .iter()
                    .filter(|(_, style)| style.code)
                    .map(|(range, _)| (range.clone(), SharedString::from(ink.mono))),
            );
        if self.links.is_empty() {
            return text.into_any_element();
        }
        let (ranges, urls): (Vec<_>, Vec<_>) = self.links.iter().cloned().unzip();
        InteractiveText::new("links", text)
            .on_click(ranges, move |i, _, cx| cx.open_url(&urls[i]))
            .into_any_element()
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
    gutter: f32,
    marker: Option<(Marker, f32)>,
    content: Content,
}

impl Block {
    fn space_before(&self) -> f32 {
        match self.content {
            Content::Prose(_, Some(_)) | Content::Divider => 8.,
            Content::Code { .. } | Content::Table(_) | Content::Image { .. } => 4.,
            Content::Prose(..) => 0.,
        }
    }

    fn space_after(&self) -> f32 {
        match self.content {
            Content::Code { .. } | Content::Table(_) | Content::Image { .. } => 12.,
            _ => 8.,
        }
    }

    fn gap(&self, previous: Option<&Self>) -> f32 {
        let Some(previous) = previous else {
            return 0.;
        };
        let tight = previous.gutter > 0.
            && self.marker.is_some()
            && matches!(previous.content, Content::Prose(_, None))
            && matches!(self.content, Content::Prose(_, None));
        if tight {
            0.
        } else {
            previous.space_after() + self.space_before()
        }
    }
}

enum Content {
    Image {
        url: String,
        alt: String,
    },
    Prose(Text, Option<usize>),
    Code {
        language: String,
        source: String,
        syntax: Source,
        wrap: Rc<Cell<Option<bool>>>,
    },
    Table(Vec<Vec<Text>>),
    Divider,
}

struct List {
    next: Option<u64>,
    column: f32,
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
        let marker = self.marker.take();
        self.blocks.push(Block {
            quote: self.quotes > 0,
            gutter: self.lists.iter().take(5).map(|list| list.column).sum(),
            marker: marker.zip(self.lists.last().map(|list| list.column)),
            content,
        });
    }

    fn mark(&mut self, marker: Marker) {
        let Some(list) = self.lists.last_mut() else {
            return;
        };
        list.column = match marker {
            Marker::Bullet => 15.,
            Marker::Number(n) => (n.checked_ilog10().unwrap_or(0) as f32 * 9. + 20.).max(27.),
            Marker::Task(_) => 26.,
        };
        self.marker = Some(marker);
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

fn web_link(destination: &str) -> bool {
    url::Url::parse(destination)
        .is_ok_and(|url| matches!(url.scheme(), "https" | "http") && url.has_host())
}

pub(super) fn images(blocks: &[Block]) -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    blocks
        .iter()
        .filter_map(|block| match &block.content {
            Content::Image { url, alt } if seen.insert(url) => Some((url.clone(), alt.clone())),
            _ => None,
        })
        .collect()
}

fn web_image(source: &str) -> bool {
    url::Url::parse(source).is_ok_and(|url| crate::net::remote_image::allowed(&url))
}

fn html_image(tag: &str) -> Option<Content> {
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
    web_image(&url).then_some(Content::Image { url, alt })
}

#[cfg(test)]
fn parse(markdown: &str) -> Vec<Block> {
    parse_with_math(markdown, false)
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

fn parse_with_math(markdown: &str, enabled: bool) -> Vec<Block> {
    let mut doc = Document::default();
    let mut style = Style::default();
    let mut links = Vec::new();
    let mut table = Vec::new();
    let mut row = Vec::new();
    let mut options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    options.set(Options::ENABLE_MATH, enabled);
    let mut in_table = false;
    let mut events = Parser::new_ext(markdown, options).into_offset_iter();
    while let Some((event, span)) = events.next() {
        match event {
            Event::Html(ref text) | Event::InlineHtml(ref text)
                if !in_table
                    && links.is_empty()
                    && let Some(image) = html_image(text) =>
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
                if !in_table && links.is_empty() && web_image(&dest_url) =>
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
                doc.add(Content::Image {
                    url: dest_url.into_string(),
                    alt,
                });
            }
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                links.push((doc.text.body.len(), style.link, dest_url));
                style.link = style.link || web_link(&links.last().unwrap().2);
            }
            Event::End(TagEnd::Link | TagEnd::Image) => {
                if let Some((start, previous, dest)) = links.pop() {
                    if dest.starts_with("t3-context://v1/") {
                        if doc.text.body.len() == start {
                            doc.text.push("Attachment", style);
                        }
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
                    column: 0.,
                });
            }
            Event::End(TagEnd::List(_)) => {
                doc.flush();
                doc.lists.pop();
            }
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
                doc.add(Content::Code {
                    language,
                    source,
                    syntax: Source::default(),
                    wrap: Rc::default(),
                });
            }
            Event::Rule => {
                doc.flush();
                doc.add(Content::Divider);
            }
            Event::Start(Tag::Table(_)) => {
                doc.flush();
                in_table = true;
            }
            Event::End(TagEnd::TableCell) => row.push(std::mem::take(&mut doc.text)),
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                table.push(std::mem::take(&mut row))
            }
            Event::End(TagEnd::Table) => {
                in_table = false;
                doc.add(Content::Table(std::mem::take(&mut table)));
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

pub(super) fn blocks(markdown: &str) -> Rc<[Block]> {
    parse_with_math(markdown, false).into()
}

const WRAP_GLYPH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round"><path d="M4 6h16M4 10h10M4 14h16M4 18h10"/></svg>"#;
const CHECKED_GLYPH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="3"/><path d="m8 12 3 3 5-6"/></svg>"#;
const UNCHECKED_GLYPH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7"><rect x="4" y="4" width="16" height="16" rx="3"/></svg>"#;

fn bullet(marker: Marker, column: f32, line: f32, scale: f32, ink: Ink) -> Div {
    let slot = div()
        .absolute()
        .top_0()
        .w(px(column))
        .h(px(line))
        .flex()
        .items_center();
    match marker {
        Marker::Bullet => slot.child(div().size(px(6. * scale)).rounded_full().bg(rgb(ink.text))),
        Marker::Number(n) => slot
            .justify_end()
            .pr(px(6. * scale))
            .whitespace_nowrap()
            .child(format!("{n}.")),
        Marker::Task(done) => {
            let (name, color, glyph) = if done {
                ("checkmark.square.fill", ink.link, CHECKED_GLYPH)
            } else {
                ("square", ink.text, UNCHECKED_GLYPH)
            };
            slot.child(crate::icons::symbol(name, 17. * scale, false, color, glyph))
        }
    }
}

// `width` is the space the text itself has.
pub(super) fn message(
    blocks: &[Block],
    app: &mut App,
    index: usize,
    user: bool,
    width: f32,
    cx: &Context<App>,
) -> Div {
    let prefs = &app.settings.prefs.appearance;
    let p = prefs.palette();
    let text_size = prefs.text_size();
    let size = prefs.transcript_code_size();
    let mono = prefs.mono();
    let light = prefs.is_light();
    let default_wrap = prefs.wrap_code();
    let scale = text_size / 16.;
    let line_height = (23. * scale).round().max(18.);
    let ink = Ink::new(p, user, mono);
    let (fence, border) = if user {
        (tint(0, 0.16), tint(p.bubble_text, 0.3))
    } else {
        (rgb(p.code_bg), rgb(p.line))
    };
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .line_height(px(line_height))
        .children(blocks.iter().enumerate().map(|(i, block)| {
            let gutter = block.gutter * scale;
            let inner = width - gutter - if block.quote { 14. } else { 0. };
            let mut lead = line_height;
            let body = match &block.content {
                Content::Image { url, alt } => app.markdown_image(index, i, url, alt, inner, cx),
                Content::Prose(text, heading) => {
                    let heading = heading.map(|level| {
                        let base: f32 = [21., 19., 17., 15., 15., 15.][level - 1];
                        let minimum: f32 = [16., 14., 13., 12., 12., 12.][level - 1];
                        (base * scale).round().max(minimum)
                    });
                    if let Some(size) = heading {
                        lead = (size * 1.35).round();
                    }
                    div()
                        .min_h(px(lead))
                        .when_some(heading, |d, size| {
                            d.font_weight(FontWeight::BOLD)
                                .text_size(px(size))
                                .line_height(px(lead))
                        })
                        .child(text.rich(ink, index, text_size, cx))
                }
                Content::Code {
                    language,
                    source,
                    syntax,
                    wrap,
                } => {
                    let wrapped = wrap.get().unwrap_or(default_wrap);
                    let wrap = wrap.clone();
                    let copy = source.clone();
                    let code = div()
                        .p_3()
                        .font_family(mono)
                        .text_size(px(size))
                        .line_height(px((size * 1.6).round()))
                        .when(!wrapped, |d| d.whitespace_nowrap())
                        .child(syntax.highlight(language, source.clone(), light, cx));
                    div()
                        .min_w_0()
                        .rounded(px(8.))
                        .border(px(0.5))
                        .border_color(border)
                        .overflow_hidden()
                        .bg(fence)
                        .text_color(rgb(if user { p.bubble_text } else { p.code_text }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .min_h(px(32.))
                                .pl(px(12.))
                                .pr(px(5.))
                                .text_size(px(size * 0.85))
                                .text_color(tint(ink.text, 0.6))
                                .font_weight(crate::MEDIUM)
                                .border_b(px(0.5))
                                .border_color(tint(ink.text, 0.2))
                                .child(div().flex_1().min_w_0().truncate().child(language.clone()))
                                .child(
                                    div()
                                        .id("wrap")
                                        .debug_selector(|| "wrap-code".into())
                                        .role(gpui::Role::Button)
                                        .aria_label(app.local(if wrapped {
                                            "Disable line wrap"
                                        } else {
                                            "Wrap lines"
                                        }))
                                        .px(px(7.))
                                        .py(px(9.))
                                        .opacity(if wrapped { 1. } else { 0.6 })
                                        .child(crate::icons::symbol(
                                            "text.alignleft",
                                            14.,
                                            false,
                                            ink.text,
                                            WRAP_GLYPH,
                                        ))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            wrap.set(Some(!wrapped));
                                            if app
                                                .transcript
                                                .as_ref()
                                                .is_some_and(|rows| index < rows.len())
                                            {
                                                app.scroll.remeasure_items(index..index + 1);
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("copy")
                                        .debug_selector(|| "copy-code".into())
                                        .role(gpui::Role::Button)
                                        .aria_label(app.local("Copy"))
                                        .px(px(7.))
                                        .py(px(9.))
                                        .opacity(0.6)
                                        .child(crate::icons::copy(14., ink.text))
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy.clone(),
                                            ))
                                        }),
                                ),
                        )
                        .child(if wrapped {
                            code.into_any_element()
                        } else {
                            div()
                                .id("source")
                                .overflow_x_scroll()
                                .child(code)
                                .into_any_element()
                        })
                }
                Content::Table(rows) => {
                    let columns = rows.first().map_or(0, Vec::len);
                    let mut widths: Vec<_> = (0..columns)
                        .map(|column| {
                            let length = rows
                                .iter()
                                .filter_map(|r| r.get(column))
                                .map(|cell| cell.body.chars().take(26).count())
                                .max()
                                .unwrap_or(0);
                            (length as f32 * 8. * scale + 20.).clamp(60., 240.)
                        })
                        .collect();
                    let spare = inner - 1. - widths.iter().sum::<f32>();
                    if spare > 0. {
                        for column in &mut widths {
                            *column += spare / columns as f32;
                        }
                    }
                    div()
                        .rounded(px(8.))
                        .border(px(0.5))
                        .border_color(border)
                        .overflow_hidden()
                        .child(div().id("table").overflow_x_scroll().child(
                            div().w(px(widths.iter().sum())).flex().flex_col().children(
                                rows.iter().enumerate().map(|(r, row)| {
                                    div()
                                        .id(("row", r))
                                        .flex()
                                        .when(r == 0, |d| d.bg(fence).font_weight(FontWeight::BOLD))
                                        .when(r > 0, |d| d.border_t(px(0.5)).border_color(border))
                                        .children(row.iter().zip(&widths).enumerate().map(
                                            |(c, (cell, width))| {
                                                div()
                                                    .id(("cell", c))
                                                    .w(px(*width))
                                                    .flex_none()
                                                    .px(px(10.))
                                                    .py(px(7.))
                                                    .child(cell.rich(ink, index, text_size, cx))
                                            },
                                        ))
                                }),
                            ),
                        ))
                }
                Content::Divider => div().h(px(1.)).bg(border),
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
                        .pl(px(gutter))
                        .when_some(block.marker, |d, (marker, column)| {
                            d.child(
                                bullet(marker, column * scale, lead, scale, ink)
                                    .left(px(gutter - column * scale)),
                            )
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
        assert!(matches!(&on[2].content, Content::Code { .. }));
        let off = parse(input);
        assert!(
            matches!(&off[0].content,Content::Prose(t,_) if t.equations.is_empty() && t.body.contains("$x^2$"))
        );
        assert!(matches!(&off[1].content, Content::Code { .. }));
    }

    #[gpui::test]
    fn code_actions_copy_source_and_remeasure_wrapped_row(cx: &mut gpui::TestAppContext) {
        use crate::app::{
            Environment, Update,
            tests::{draw, tap},
        };
        let (commands, _) = async_channel::unbounded();
        let source = "let label = \"hello world\"; ".repeat(5);
        let (_, cx) = cx.add_window_view(|window, cx| {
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
        assert_eq!(cx.read_from_clipboard().unwrap().text(), Some(source));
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
        assert_eq!(text.links.len(), 1);
        assert_eq!(&text.body[text.links[0].0.clone()], "café");
        assert!(
            text.spans
                .iter()
                .any(|(_, style)| style.strong && style.link)
        );
        assert!(text.body.contains("local <b>literal</b>"));
        let Content::Prose(done, _) = &blocks[2].content else {
            panic!()
        };
        assert_eq!(done.body, "done");
        assert!(matches!(blocks[2].marker, Some((Marker::Task(true), _))));
    }

    #[test]
    fn streaming_fence_replaces_only_changed_cached_message_and_keeps_table_cells() {
        let mut cache = Cache::default();
        let mut entry = Entry {
            id: "answer".into(),
            kind: Kind::Assistant,
            text: "~~~rust\nfn main".into(),
        };
        let old = cache.blocks(0, &entry, false);
        assert!(Rc::ptr_eq(&old, &cache.blocks(0, &entry, false)));
        entry.text = "~~~rust\nfn main() {}\n~~~\n\n| a | b |\n|---|---|\n| α | β |".into();
        let current = cache.blocks(0, &entry, false);
        assert!(!Rc::ptr_eq(&current, &old));
        let Content::Code {
            language, source, ..
        } = &current[0].content
        else {
            panic!()
        };
        assert_eq!(language, "rust");
        assert_eq!(source, "fn main() {}");
        let Content::Table(rows) = &current[1].content else {
            panic!()
        };
        assert_eq!(rows[1][1].body, "β");
        cache.clear();
        assert!(!Rc::ptr_eq(&current, &cache.blocks(0, &entry, false)));
    }
}
