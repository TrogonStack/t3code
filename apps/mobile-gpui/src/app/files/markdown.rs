//! Markdown files, laid out in parts so a long one opens at once.
use super::super::transcript::{self, Block};
use super::*;
use crate::net::inspect::absolute;
use gpui::{ListAlignment, ListOffset, ListState, Pixels, list};
use pulldown_cmark::{Event, Options, Parser};
use std::ops::Range;

/// Bytes after which a part ends with its block.
const PART: usize = 4 * 1024;
/// One block longer than this is too slow to lay out, so the source is shown instead.
const LONGEST: usize = 128 * 1024;
const EDGE: f32 = 18.;
const GAP: f32 = 17.5;
const WIDEST: f32 = 760.;
/// Marks the address of a picture that is a file of the workspace.
pub(in crate::app) const PICTURE: &str = "t3-file:";

/// The text after the settings block that some files start with.
fn body(text: &str) -> &str {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next().filter(|line| line.trim_end() == "---") else {
        return text;
    };
    let mut at = first.len();
    for line in lines {
        at += line.len();
        if matches!(line.trim_end(), "---" | "...") {
            return &text[at..];
        }
    }
    text
}

/// Cuts a file between its blocks. None when it is better read as source.
pub(super) fn split(contents: &str) -> Option<Vec<String>> {
    let text = body(contents);
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let parser = Parser::new_ext(text, options);
    let mut definitions = String::new();
    let mut spans: Vec<_> = parser
        .reference_definitions()
        .iter()
        .map(|(_, definition)| definition.span.clone())
        .collect();
    spans.sort_by_key(|span| span.start);
    for span in spans {
        definitions.push_str(text.get(span).unwrap_or_default());
        definitions.push('\n');
    }
    let mut parts: Vec<Range<usize>> = vec![];
    let mut depth = 0usize;
    for (event, span) in parser.into_offset_iter() {
        let outside = depth == 0;
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        if !outside || matches!(event, Event::End(_)) {
            continue;
        }
        match parts.last_mut() {
            Some(part) if part.len() < PART => part.end = part.end.max(span.end),
            _ => parts.push(span),
        }
    }
    parts
        .into_iter()
        .map(|part| {
            let part = text.get(part)?;
            (part.len() <= LONGEST).then(|| format!("{part}\n\n{definitions}"))
        })
        .collect()
}

pub(super) struct Document {
    parts: Vec<String>,
    blocks: Vec<Option<Rc<[Block]>>>,
    list: ListState,
}

impl Document {
    pub(super) fn new(parts: Vec<String>) -> Self {
        Self {
            blocks: vec![None; parts.len()],
            list: ListState::new(parts.len() + 1, ListAlignment::Top, px(400.)),
            parts,
        }
    }

    pub(super) fn replace(&mut self, parts: Vec<String>) {
        let top = self.list.logical_scroll_top();
        *self = Self::new(parts);
        self.list.scroll_to(ListOffset {
            item_ix: top.item_ix.min(self.parts.len()),
            offset_in_item: top.offset_in_item,
        });
    }

    pub(super) fn scrolled(&self) -> bool {
        let top = self.list.logical_scroll_top();
        top.item_ix > 0 || top.offset_in_item > px(1.)
    }

    /// The part as it is on screen.
    pub(super) fn laid_out(&self, part: usize) -> Option<Rc<[Block]>> {
        self.blocks.get(part)?.clone()
    }

    fn blocks(&mut self, part: usize, file: &str, web: bool, math: bool) -> Option<Rc<[Block]>> {
        let kept = self.blocks.get_mut(part)?;
        if kept.is_none() {
            let picture = |source: &str| picture(file, source, web);
            let blocks = transcript::file_blocks(self.parts.get(part)?, math, &picture);
            *kept = Some(blocks);
        }
        kept.clone()
    }
}

/// The path a link in the file `file` names, from the folder of the workspace.
pub(super) fn beside(file: &str, link: &str) -> String {
    if absolute(link) || link.starts_with("~/") || link.starts_with("~\\") {
        return link.to_owned();
    }
    match file.rfind(['/', '\\']) {
        Some(end) => format!("{}/{link}", &file[..end]),
        None => link.to_owned(),
    }
}

/// The address to load an embedded picture from. None for anything else, which becomes a link.
fn picture(file: &str, source: &str, web: bool) -> Option<String> {
    if transcript::web_image(source) {
        return web.then(|| source.to_owned());
    }
    let (path, line) = transcript::linked_file(source)?;
    let shown = preview::Kind::of(&path) == preview::Kind::Image;
    (shown && line.is_none()).then(|| format!("{PICTURE}{}", beside(file, &path)))
}

impl App {
    fn markdown_part(
        &mut self,
        index: usize,
        part: usize,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let math = self.settings.prefs.appearance.math;
        let web = matches!(self.screen, Screen::Thread { .. });
        let Some(Page::File(viewer)) = self.files.stack.get_mut(index) else {
            return div().into_any_element();
        };
        let row = SharedString::from(format!("file-{}-{part}", viewer.version()));
        let path = viewer.path.clone();
        let blocks = viewer
            .document
            .as_mut()
            .and_then(|document| document.blocks(part, &path, web, math));
        let Some(blocks) = blocks else {
            return div().into_any_element();
        };
        let column = (width - 2. * EDGE).clamp(1., WIDEST);
        div()
            .w_full()
            .flex()
            .justify_center()
            .pb(px(GAP))
            .child(
                div()
                    .w(px(column))
                    .child(transcript::message(&blocks, self, &row, false, column, cx)),
            )
            .into_any_element()
    }

    pub(super) fn markdown_view(
        &mut self,
        index: usize,
        top: Pixels,
        bottom: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(Page::File(viewer)) = self.files.stack.get(index) else {
            return div().into_any_element();
        };
        let Some(document) = &viewer.document else {
            return div().into_any_element();
        };
        let width = f32::from(window.viewport_size().width);
        list(
            document.list.clone(),
            cx.processor(move |app, item: usize, _, cx| match item.checked_sub(1) {
                Some(part) => app.markdown_part(index, part, width, cx),
                None => div().h(top + px(EDGE)).into_any_element(),
            }),
        )
        .size_full()
        .pb(px(bottom))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_cut_between_blocks_and_every_part_knows_the_links() {
        let list = "- item\n\n  more\n".repeat(500);
        let text = format!("---\ntitle: a\n---\n# Head\n\n{list}\n[a][b]\n\n[b]: https://e.test\n");
        let parts = split(&text).unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts[0].starts_with("# Head") && !parts[0].contains("title"));
        assert!(parts[1].starts_with("[a][b]") && parts[0].contains("[b]: https://e.test"));
        let fence = format!("~~~\n{}\n~~~", "x".repeat(LONGEST));
        assert!(split(&fence).is_none());
        assert_eq!(split("").unwrap().len(), 0);
        assert_eq!(body("---\nno end"), "---\nno end");
    }

    #[test]
    fn pictures_load_from_beside_the_file() {
        let find = |source| picture("docs/guide.md", source, true);
        assert_eq!(find("img/a%20b.png").unwrap(), "t3-file:docs/img/a b.png");
        assert_eq!(find("/tmp/a.gif").unwrap(), "t3-file:/tmp/a.gif");
        assert_eq!(find("../clip.mp4"), None);
        assert!(find("https://e.test/a").is_some());
        assert_eq!(picture("a.md", "https://e.test/a", false), None);
    }
}
