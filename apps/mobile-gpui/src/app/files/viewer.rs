//! One open file: what is read for it, and its text on screen.
use super::held::Held;
use super::markdown::{self, Document};
use super::native;
use super::preview::{File, Job, Kind, Shown, Want};
use super::source::{Lines, Source};
use super::table::{Rows, Table};
use super::*;
use crate::net::inspect::{Operation, WHOLE_LIMIT, absolute, join};
use gpui::{Pixels, ScrollEvent, Task};
use std::sync::Arc;

/// Longer text is too slow to select in one piece.
const SELECTABLE: usize = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Needed,
    Sent(u64),
    Done,
}

#[derive(Clone, Copy)]
pub(super) enum Part {
    Entry,
    Text,
    Whole,
    Link,
    File,
}

struct Text {
    contents: Arc<str>,
    truncated: bool,
}

/// The text laid out for every way to show it.
struct Read {
    lines: Lines,
    rows: Option<Rows>,
    parts: Option<Vec<String>>,
}

impl Read {
    fn new(kind: Kind, path: &str, contents: &str, truncated: bool) -> Self {
        Self {
            lines: Lines::read(path, contents),
            rows: (kind == Kind::Table).then(|| Rows::read(path, contents, truncated)),
            parts: match kind {
                Kind::Markdown => markdown::split(contents),
                _ => None,
            },
        }
    }
}

pub(super) struct Viewer {
    pub(super) path: String,
    pub(super) kind: Kind,
    /// Shows the preview, not the source.
    pub(super) preview: bool,
    /// The path turned out to name a folder.
    folder: bool,
    line: Option<usize>,
    thread: bool,
    place: Option<Place>,
    entry: Ask,
    read: Ask,
    whole: Ask,
    link: Ask,
    file: Ask,
    pub(super) url: Option<reqwest::Url>,
    pub(super) picked: Option<File>,
    pub(super) shown: Option<Shown>,
    pub(super) job: Option<Job>,
    pub(super) saved: Option<(u64, Task<()>)>,
    /// The preview has nothing to load the file from.
    pub(super) lost: bool,
    revision: u32,
    text: Option<Text>,
    /// The start of a refreshed file whose old contents stay until the rest is here.
    start: Option<Text>,
    source: Option<Source>,
    table: Option<Table>,
    pub(super) document: Option<Document>,
    preparing: Option<Task<()>>,
    version: u64,
    problem: Option<String>,
    refreshing: bool,
    selecting: Option<Rc<native::Text>>,
    pull: pull::Pull,
    /// Set for a file that does not come from the workspace.
    pub(super) held: Option<Box<Held>>,
}

impl Viewer {
    pub(super) fn new(path: String, line: Option<usize>, known: bool, thread: bool) -> Self {
        let kind = Kind::of(&path);
        Self::of_kind(path, kind, line, known, thread)
    }

    pub(super) fn of_kind(
        path: String,
        kind: Kind,
        line: Option<usize>,
        known: bool,
        thread: bool,
    ) -> Self {
        let ask = |needed| if needed { Ask::Needed } else { Ask::Done };
        Self {
            kind,
            preview: kind.starts_shown(line),
            path,
            folder: false,
            line,
            thread,
            place: None,
            entry: ask(!known),
            read: Ask::Needed,
            whole: Ask::Done,
            link: ask(kind.streams()),
            file: ask(kind == Kind::Image),
            url: None,
            picked: None,
            shown: None,
            job: None,
            saved: None,
            lost: false,
            revision: 0,
            text: None,
            start: None,
            source: None,
            table: None,
            document: None,
            preparing: None,
            version: 0,
            problem: None,
            refreshing: false,
            selecting: None,
            pull: Default::default(),
            held: None,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.text.is_none() && self.shown.is_none()
    }

    pub(super) fn version(&self) -> u64 {
        self.version
    }

    /// Where a view loads the file from, new for every reload.
    pub(super) fn address(&self) -> Option<reqwest::Url> {
        let mut url = self.url.clone()?;
        if self.revision > 0 {
            url.query_pairs_mut()
                .append_pair("revision", &self.revision.to_string());
        }
        Some(url)
    }

    /// Downloads the file unless it is on the phone or on its way.
    pub(super) fn want_file(&mut self) {
        if self.picked.is_none() && self.file == Ask::Done {
            self.file = Ask::Needed;
        }
    }

    /// The file is here for the action that waits for it.
    pub(super) fn hands_over(&self) -> bool {
        self.picked.is_some() && self.job.as_ref().is_some_and(|job| job.want != Want::Save)
    }

    pub(super) fn reload(&mut self) {
        if self.held.is_some() {
            return self.hold_again();
        }
        self.lost = false;
        self.shown = None;
        self.revision += 1;
        if self.kind == Kind::Image {
            self.picked = None;
            self.want_file();
        } else {
            self.url = None;
            self.link = Ask::Needed;
        }
    }

    fn reads_text(&self) -> bool {
        self.kind.reads_text(self.preview)
    }

    fn table(&self) -> Option<&Table> {
        self.table.as_ref().filter(|_| self.preview)
    }

    fn document(&self) -> Option<&Document> {
        self.document.as_ref().filter(|_| self.preview)
    }

    pub(super) fn opening(&self) -> bool {
        self.entry != Ask::Done
    }

    pub(super) fn names_folder(&self) -> Option<String> {
        self.folder.then(|| self.path.clone())
    }

    pub(super) fn scrolled(&self) -> bool {
        let noted = self.truncated() || self.table().is_some_and(Table::partial);
        self.selecting.is_none() && self.reads_text() && !noted && !self.at_top()
    }

    fn at_top(&self) -> bool {
        let scrolled = if let Some(table) = self.table() {
            table.scrolled()
        } else if let Some(document) = self.document() {
            document.scrolled()
        } else {
            self.source.as_ref().is_some_and(Source::scrolled)
        };
        !scrolled
    }

    fn truncated(&self) -> bool {
        self.text.as_ref().is_some_and(|text| text.truncated)
    }

    pub(super) fn settle(&mut self, place: Option<&Place>, reconnected: bool) {
        if self.held.is_some() {
            return;
        }
        if self.place.as_ref() != place {
            let moved = self.place.is_some();
            self.place = place.cloned();
            if moved {
                *self = Self {
                    place: self.place.take(),
                    preview: self.preview,
                    entry: self.entry,
                    folder: self.folder,
                    ..Self::new(self.path.clone(), self.line, true, self.thread)
                };
            }
        }
        if reconnected && self.lost {
            self.reload();
        }
        if reconnected && self.text.is_none() && self.problem.is_some() {
            self.read = Ask::Needed;
        }
        if self.read == Ask::Needed {
            self.problem = None;
        }
    }

    pub(super) fn disconnected(&mut self) {
        if self.held.is_some() {
            return;
        }
        for ask in [
            &mut self.entry,
            &mut self.read,
            &mut self.whole,
            &mut self.link,
            &mut self.file,
        ] {
            if matches!(ask, Ask::Sent(_)) {
                *ask = Ask::Needed;
            }
        }
    }

    pub(super) fn part(&self, sequence: u64) -> Option<Part> {
        let sent = Ask::Sent(sequence);
        if self.entry == sent {
            Some(Part::Entry)
        } else if self.read == sent {
            Some(Part::Text)
        } else if self.whole == sent {
            Some(Part::Whole)
        } else if self.link == sent {
            Some(Part::Link)
        } else {
            (self.file == sent).then_some(Part::File)
        }
    }

    pub(super) fn waits_for(&self, sequence: u64) -> bool {
        self.part(sequence).is_some()
    }

    pub(super) fn next(&self) -> Option<(Part, Operation)> {
        if self.folder {
            return None;
        }
        let path = || self.path.clone();
        if self.entry == Ask::Needed {
            Some((Part::Entry, Operation::Metadata(path())))
        } else if self.reads_text() && self.read == Ask::Needed {
            Some((Part::Text, Operation::Read(path())))
        } else if self.whole == Ask::Needed {
            Some((Part::Whole, Operation::Whole(path())))
        } else if self.entry != Ask::Done {
            None
        } else if self.link == Ask::Needed {
            Some((Part::Link, Operation::Asset(path())))
        } else {
            (self.file == Ask::Needed).then(|| (Part::File, Operation::Download(path())))
        }
    }

    pub(super) fn sent(&mut self, part: Part, sequence: u64) {
        *match part {
            Part::Entry => &mut self.entry,
            Part::Text => &mut self.read,
            Part::Whole => &mut self.whole,
            Part::Link => &mut self.link,
            Part::File => &mut self.file,
        } = Ask::Sent(sequence);
    }

    /// The request is over without a reply to show.
    pub(super) fn settled(&mut self, sequence: u64) {
        for ask in [&mut self.read, &mut self.link, &mut self.file] {
            if *ask == Ask::Sent(sequence) {
                *ask = Ask::Done;
            }
        }
    }

    /// Whether the text on screen is only the start of the file. None without text.
    pub(super) fn has_text(&self) -> Option<bool> {
        self.text.as_ref().map(|text| text.truncated)
    }

    fn refresh(&mut self) -> bool {
        let busy = [self.read, self.whole]
            .iter()
            .any(|ask| matches!(ask, Ask::Sent(_)));
        if busy || !self.reads_text() {
            return false;
        }
        self.read = Ask::Needed;
        self.refreshing = true;
        true
    }

    /// Takes a reply. True when there is new text to lay out.
    fn receive(&mut self, sequence: u64, reply: Result<Data, String>) -> bool {
        let Some(part) = self.part(sequence) else {
            return false;
        };
        let new = match (part, reply) {
            (Part::Entry, reply) => {
                self.entry = Ask::Done;
                self.folder = matches!(reply, Ok(Data::Metadata { directory: true }));
                false
            }
            (
                Part::Text,
                Ok(Data::Contents {
                    text,
                    truncated,
                    size,
                }),
            ) => {
                self.read = Ask::Done;
                self.problem = None;
                let text = Text {
                    contents: text,
                    truncated,
                };
                if truncated && self.thread && size <= WHOLE_LIMIT {
                    self.whole = Ask::Needed;
                }
                if self.whole == Ask::Needed
                    && self.text.as_ref().is_some_and(|text| !text.truncated)
                {
                    self.start = Some(text);
                    false
                } else {
                    self.show(text, sequence)
                }
            }
            (Part::Text, reply) => {
                self.read = Ask::Done;
                self.problem = Some(reply.err().unwrap_or_default());
                false
            }
            (Part::Whole, reply) => {
                self.whole = Ask::Done;
                let whole = match reply {
                    Ok(Data::Contents {
                        text, truncated, ..
                    }) => Some(Text {
                        contents: text,
                        truncated,
                    }),
                    _ => None,
                };
                match whole.or(self.start.take()) {
                    Some(text) => self.show(text, sequence),
                    None => false,
                }
            }
            (Part::Link, reply) => {
                self.link = Ask::Done;
                match reply {
                    Ok(Data::Asset(url)) => self.url = Some(url),
                    _ => self.lost = true,
                }
                false
            }
            (Part::File, reply) => {
                self.file = Ask::Done;
                match reply {
                    Ok(Data::File(file)) => self.picked = Some(Arc::new(file)),
                    _ => self.lost |= self.kind == Kind::Image,
                }
                false
            }
        };
        self.rest();
        new
    }

    fn show(&mut self, text: Text, version: u64) -> bool {
        self.start = None;
        let same = self
            .text
            .as_ref()
            .is_some_and(|old| old.contents == text.contents);
        self.text = Some(text);
        if !same {
            self.version = version;
            if self.selecting.is_some() {
                self.select();
            }
        }
        !same
    }

    fn rest(&mut self) {
        self.refreshing &=
            self.read != Ask::Done || self.whole != Ask::Done || self.preparing.is_some();
    }

    fn select(&mut self) {
        self.selecting = self
            .text
            .as_ref()
            .map(|text| Rc::new(native::Text::new(&self.path, text.contents.clone())));
    }

    fn selectable(&self) -> bool {
        cfg!(target_os = "ios")
            && self
                .text
                .as_ref()
                .is_some_and(|text| text.contents.len() <= SELECTABLE)
    }

    pub(super) fn heading(&self, project: &str) -> (String, String) {
        let name = self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path);
        (name.to_owned(), place(&self.path, project))
    }

    /// A file of the workspace that turned out to be an archive.
    pub(super) fn is_workspace_zip(&self) -> bool {
        self.held.is_none()
            && self.kind == Kind::Zip
            && !self.opening()
            && self.names_folder().is_none()
    }
}

/// Where a file of the workspace is, for the line under its name.
pub(super) fn place(path: &str, project: &str) -> String {
    let folder = path.rfind(['/', '\\']).map_or("", |end| &path[..end]);
    if absolute(path) {
        return folder.to_owned();
    }
    [project, folder]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

impl App {
    /// Asks for whatever the open files still miss.
    pub(super) fn read_viewers(&mut self) {
        for index in 0..self.files.stack.len() {
            while let Some(Page::File(viewer)) = self.files.stack.get(index)
                && viewer.held.is_none()
                && let Some((part, operation)) = viewer.next()
            {
                let Some(sequence) = self.ask_workspace(operation, None) else {
                    return;
                };
                if let Some(Page::File(viewer)) = self.files.stack.get_mut(index) {
                    viewer.sent(part, sequence);
                }
            }
        }
    }

    pub(super) fn receive_viewer(
        &mut self,
        index: usize,
        sequence: u64,
        reply: Result<Data, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(Page::File(viewer)) = self.files.stack.get_mut(index) else {
            return;
        };
        if viewer.receive(sequence, reply)
            && let Some(text) = &viewer.text
        {
            let (path, contents, version) =
                (viewer.path.clone(), text.contents.clone(), viewer.version);
            let (kind, truncated) = (viewer.kind, text.truncated);
            let read =
                cx.background_spawn(async move { Read::new(kind, &path, &contents, truncated) });
            viewer.preparing = Some(cx.spawn(async move |app, cx| {
                let read = read.await;
                app.update(cx, |app, cx| app.show_text(version, read, cx))
                    .ok();
            }));
        }
        let failed = viewer.picked.is_none() && viewer.file == Ask::Done;
        if let Some(job) = viewer.job.take_if(|_| failed) {
            let problem = "The file could not be loaded. Reconnect and try again.";
            self.file_job_failed(job.want, &self.local(problem), cx);
        }
        self.read_viewers();
        self.show_preview(index, cx);
        self.save_file(index);
        cx.notify();
    }

    fn show_text(&mut self, version: u64, read: Read, cx: &mut Context<Self>) {
        let viewer = self
            .files
            .viewers()
            .find(|viewer| viewer.version == version);
        let Some(viewer) = viewer else {
            return;
        };
        match &mut viewer.source {
            Some(source) => source.replace(read.lines),
            None => viewer.source = Some(Source::new(read.lines, viewer.line)),
        }
        match (&mut viewer.table, read.rows) {
            (Some(table), Some(rows)) => table.replace(rows),
            (table, rows) => *table = rows.map(Table::new),
        }
        match (&mut viewer.document, read.parts) {
            (Some(document), Some(parts)) => document.replace(parts),
            (document, parts) => *document = parts.map(Document::new),
        }
        viewer.preparing = None;
        viewer.rest();
        cx.notify();
    }

    fn refresh_viewer(&mut self, cx: &mut Context<Self>) {
        if self.files.viewer().is_some_and(Viewer::refresh) {
            self.sync_files();
            cx.notify();
        }
    }

    fn follow_viewer(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(viewer) = self.files.viewer() else {
            return;
        };
        if viewer.source.is_none() || viewer.table().is_some() || viewer.selecting.is_some() {
            return;
        }
        let at_top = viewer.at_top();
        let ready = at_top && !viewer.refreshing && viewer.held.is_none();
        if viewer
            .pull
            .follow(event, window.viewport_size(), at_top, ready)
        {
            crate::phone::selection_tick();
            self.refresh_viewer(cx);
        }
        cx.notify();
    }

    pub(super) fn viewer_view(
        &mut self,
        index: usize,
        top: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = self.settings.prefs.appearance.clone();
        let bottom = f32::from(motion::bottom_inset(window, cx)) + 8.;
        let Some(Page::File(viewer)) = self.files.stack.get_mut(index) else {
            return div().into_any_element();
        };
        let held = viewer.held.is_some();
        if held
            && let Some(Page::File(viewer)) = self.files.stack.get(index)
            && let Some(view) = self.held_view(viewer, cx)
        {
            return view;
        }
        let Some(Page::File(viewer)) = self.files.stack.get_mut(index) else {
            return div().into_any_element();
        };
        if !viewer.reads_text() {
            return self.preview_view(index, top, window, cx);
        }
        if let (None, Some(problem)) = (&viewer.text, &viewer.problem) {
            let problem = if problem.trim().is_empty() {
                self.local("The file could not be loaded.")
            } else {
                problem.clone()
            };
            return self
                .notice_view(Notice::Unavailable("File unavailable", problem), cx)
                .into_any_element();
        }
        let truncated = viewer.truncated();
        let partial = viewer.table().is_some_and(Table::partial);
        let above = if truncated || partial { px(0.) } else { top };
        let (mut hold, mut refreshing) = (0., false);
        if viewer.selecting.is_none() && viewer.table().is_none() {
            refreshing = viewer.refreshing;
            hold = viewer.pull.offset(refreshing, window, cx);
        }
        let mut back = look.palette().bg;
        let body = if let Some(text) = &viewer.selecting {
            let body = text.element(&look, bottom);
            div().size_full().pt(above).child(body).into_any_element()
        } else if let Some(table) = viewer.table() {
            table.element(above, bottom, &look.palette())
        } else if viewer.document().is_some() {
            self.markdown_view(index, above, bottom, window, cx)
        } else if let Some(source) = &mut viewer.source {
            let insets = (f32::from(above), bottom);
            back = look.palette().code_bg;
            source.element(look.wrap_code(), insets, &look, window)
        } else {
            return self.file_loading("Loading file...", cx);
        };
        div()
            .size_full()
            .bg(rgb(back))
            .flex()
            .flex_col()
            .when(truncated || partial, |d| d.pt(top))
            .when(truncated, |d| {
                d.child(self.file_note(
                    Some("Partial file"),
                    if held {
                        "Preview limited to the first 1 MB. Save or share the file to read it in full."
                    } else {
                        "Preview limited to the first 1 MB of a truncated file."
                    },
                ))
            })
            .when(partial, |d| {
                d.child(self.file_note(
                    None,
                    "Table limited to the first 100 rows and 30 columns. Source shows the rest.",
                ))
            })
            .child(
                div()
                    .id("file-page")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .on_scroll(cx.listener(Self::follow_viewer))
                    .child(div().relative().size_full().top(px(hold)).child(body))
                    .children(self.pull_mark(hold, refreshing, above, cx)),
            )
            .into_any_element()
    }

    pub(super) fn file_note(&self, title: Option<&str>, detail: &str) -> Div {
        let p = self.settings.prefs.appearance.palette();
        div()
            .flex_none()
            .w_full()
            .px(px(14.))
            .py(px(7.))
            .bg(rgb(p.warning_bg))
            .border_b_1()
            .border_color(rgb(p.warning_border))
            .children(title.map(|title| {
                text(10., 14., p.warning)
                    .font_weight(FontWeight::BOLD)
                    .child(self.local(title).to_uppercase())
            }))
            .child(text(11., 15., p.warning).child(self.local(detail)))
    }

    pub(in crate::app) fn file_items(&self) -> Vec<popup::Item> {
        let Some(Page::File(viewer)) = self.files.stack.last() else {
            return match self.files.stack.last() {
                Some(Page::Zip(_)) => vec![self.remove_item()],
                _ => vec![],
            };
        };
        if let Some(held) = &viewer.held {
            return self.held_items(viewer, held);
        }
        let item = |id: &str, label: &str, icon| popup::Item {
            icon: Some(icon),
            ..popup::Item::choice(id, self.local(label), false)
        };
        let mut items = vec![];
        if viewer.kind.switches() {
            let (label, icon) = match viewer.kind {
                Kind::Table => ("Table", "tablecells"),
                _ => ("Preview", "eye"),
            };
            let mode = |id: &str, label: &str, icon, preview| popup::Item {
                selected: viewer.preview == preview,
                ..item(id, label, icon)
            };
            items.push(popup::Item::group(vec![
                mode("file-preview", label, icon, true),
                mode("file-source", "Source", "doc.text", false),
            ]));
        }
        if !viewer.preview {
            let wraps = self.settings.prefs.appearance.wrap_code();
            let label = if wraps {
                "Disable word wrap"
            } else {
                "Enable word wrap"
            };
            items.push(item("file-wrap", label, "text.alignleft"));
            if viewer.selectable() {
                let label = if viewer.selecting.is_some() {
                    "Done selecting"
                } else {
                    "Select text"
                };
                items.push(item("file-select", label, "character.cursor.ibeam"));
            }
        }
        if viewer.kind.media() {
            items.extend(self.media_items());
        } else {
            items.push(item("file-copy-path", "Copy path", "doc.on.doc"));
        }
        if viewer.text.is_some() {
            let label = if viewer.truncated() {
                "Copy preview"
            } else {
                "Copy contents"
            };
            items.push(item("file-copy", label, "doc.on.doc"));
        }
        if viewer.url.is_some() {
            if viewer.kind == Kind::Pdf {
                items.push(popup::Item {
                    disabled: viewer.job.is_some(),
                    ..item(
                        "file-open",
                        "Open PDF",
                        "arrow.up.left.and.arrow.down.right",
                    )
                });
            }
            if matches!(viewer.kind, Kind::Html | Kind::Pdf) {
                items.push(item("file-safari", "Open in Safari", "safari"));
            }
        }
        if !viewer.reads_text() {
            items.push(item("file-refresh", "Refresh", "arrow.clockwise"));
        }
        items
    }

    pub(in crate::app) fn choose_file(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if id == "file-remove" {
            return self.remove_held(window, cx);
        }
        let cwd = self
            .files_place()
            .map(|place| place.worktree.unwrap_or(place.root));
        let index = self.files.stack.len().saturating_sub(1);
        let Some(viewer) = self.files.viewer() else {
            return;
        };
        let copied = match id {
            "file-preview" | "file-source" => {
                viewer.preview = id == "file-preview";
                viewer.shown = None;
                viewer.selecting = None;
                self.sync_files();
                self.show_preview(index, cx);
                None
            }
            "file-save" | "file-share" | "file-open" | "file-attach" => {
                let want = match id {
                    "file-save" => Want::Save,
                    "file-share" => Want::Share,
                    "file-attach" => Want::Attach,
                    _ => Want::Open,
                };
                self.start_file_job(want, cx);
                None
            }
            "file-refresh" => {
                self.retry_preview(cx);
                None
            }
            "file-safari" => {
                if let Some(url) = &viewer.url {
                    cx.open_url(url.as_str());
                }
                None
            }
            "file-copy-full" => Some(join(cwd.as_deref().unwrap_or_default(), &viewer.path)),
            "file-wrap" => {
                self.appearance_change(cx, |look| look.word_break = !look.word_break);
                None
            }
            "file-select" => {
                if viewer.selecting.take().is_none() {
                    viewer.select();
                }
                None
            }
            "file-copy-path" => {
                let there = join(cwd.as_deref().unwrap_or_default(), &viewer.path);
                Some(if absolute(&there) && !there.starts_with('/') {
                    viewer.path.replace('/', "\\")
                } else {
                    viewer.path.clone()
                })
            }
            "file-copy" => viewer.text.as_ref().map(|text| text.contents.to_string()),
            _ => None,
        };
        if let Some(text) = copied {
            cx.write_clipboard(
                gpui::ClipboardKind::Standard,
                gpui::ClipboardItem::new_string(text),
            );
            crate::phone::selection_tick();
        }
        cx.notify();
    }

    /// Opens a file by the path a link names, or the folder found there.
    pub(in crate::app) fn open_file(
        &mut self,
        path: &str,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The links of an attachment do not lead into the workspace.
        if self
            .files
            .viewer()
            .is_some_and(|viewer| viewer.held.is_some())
        {
            return;
        }
        let root = self
            .files_place()
            .map(|place| place.worktree.unwrap_or(place.root));
        let path = match self.files.viewer() {
            Some(viewer) => markdown::beside(&viewer.path, path),
            None => path.to_owned(),
        };
        let path = match root {
            Some(root) => within(&root, &path),
            None => Some(path),
        };
        let Some(path) = path else {
            return;
        };
        self.push_viewer(path, line, false, window, cx);
    }

    /// Shows the folder that the path of the page turned out to name.
    pub(super) fn show_folder(
        &mut self,
        index: usize,
        folder: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there =
            matches!(self.files.stack.get(index), Some(Page::File(viewer)) if viewer.folder);
        let Some(place) = self.files_place().filter(|_| there) else {
            return;
        };
        let root = place.worktree.unwrap_or(place.root);
        let tree = self.new_tree(Some(join(&root, &folder)), window, cx);
        self.files.stack[index] = Page::Tree(Box::new(tree));
        self.sync_files();
        cx.notify();
    }

    pub(super) fn push_viewer(
        &mut self,
        path: String,
        line: Option<usize>,
        known: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let thread = matches!(self.screen, Screen::Thread { .. });
        let page = if known && Kind::of(&path) == Kind::Zip {
            self.new_zip(zip::Origin::Workspace(path), window, cx)
        } else {
            Page::File(Box::new(Viewer::new(path, line, known, thread)))
        };
        self.push_files(page, window, cx);
        self.sync_files();
    }
}

/// Where a link's path leads from the folder `root`. None when it climbs out of it.
pub(super) fn within(root: &str, path: &str) -> Option<String> {
    let slashed = |path: &str| path.replace('\\', "/");
    let path = match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => join(&home(root)?, rest),
        None => path.to_owned(),
    };
    let rest = if absolute(&path) {
        let (whole, base) = (slashed(&path), slashed(root));
        let base = base.trim_end_matches('/');
        let same = |a: &str| {
            a == base || !base.starts_with('/') && a.to_lowercase() == base.to_lowercase()
        };
        let inside = whole
            .get(..base.len())
            .filter(|start| same(start))
            .and_then(|_| whole[base.len()..].strip_prefix('/'))
            .filter(|rest| !rest.split('/').any(|part| part == ".."));
        match inside {
            Some(rest) => rest.to_owned(),
            None => return Some(path),
        }
    } else {
        slashed(&path)
    };
    let mut parts: Vec<&str> = vec![];
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    if parts.is_empty() {
        return absolute(&path).then_some(path);
    }
    Some(parts.join("/"))
}

/// The home folder that `root` is in.
fn home(root: &str) -> Option<String> {
    let cut = |separator: char, skip: usize| {
        let mut ends = root.match_indices(separator).map(|(at, _)| at).skip(skip);
        let start = ends.next()?;
        let name = root.get(start + 1..)?.split(separator).next()?;
        (!name.is_empty()).then(|| root[..start + 1 + name.len()].to_owned())
    };
    if root.starts_with("/Users/") || root.starts_with("/home/") {
        cut('/', 1)
    } else if root == "/root" || root.starts_with("/root/") {
        Some("/root".into())
    } else if root
        .get(1..9)
        .is_some_and(|start| start.eq_ignore_ascii_case(":\\Users\\"))
    {
        cut('\\', 1)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contents(text: &str, truncated: bool) -> Result<Data, String> {
        Ok(Data::Contents {
            text: text.into(),
            truncated,
            size: 2_000_000,
        })
    }

    #[test]
    fn a_refreshed_large_file_keeps_its_text_until_all_of_it_arrives() {
        let mut viewer = Viewer::new("big.log".into(), None, true, true);
        let ask = |viewer: &mut Viewer, sequence| {
            let (part, _) = viewer.next().unwrap();
            viewer.sent(part, sequence);
        };
        ask(&mut viewer, 1);
        assert!(viewer.receive(1, contents("start", true)));
        assert!(viewer.truncated());
        ask(&mut viewer, 2);
        assert!(viewer.receive(2, contents("start and end", false)));
        assert!(!viewer.truncated() && viewer.next().is_none());
        assert!(viewer.refresh());
        ask(&mut viewer, 3);
        assert!(!viewer.receive(3, contents("start", true)));
        assert!(!viewer.truncated() && viewer.refreshing);
        ask(&mut viewer, 4);
        assert!(viewer.receive(4, Err("gone".into())));
        assert!(viewer.truncated() && viewer.problem.is_none());
    }

    #[test]
    fn links_open_from_the_folder_and_never_climb_out_of_it_by_name() {
        let root = "/Users/me/repo";
        let cases = [
            ("src/./a.rs", Some("src/a.rs")),
            ("../a.rs", None),
            ("/Users/me/repo/src/a.rs", Some("src/a.rs")),
            (
                "/Users/me/repository/a.rs",
                Some("/Users/me/repository/a.rs"),
            ),
            ("/Users/me/repo", Some("/Users/me/repo")),
            ("~/repo/a.rs", Some("a.rs")),
            ("~/notes.md", Some("/Users/me/notes.md")),
        ];
        for (path, opened) in cases {
            assert_eq!(within(root, path).as_deref(), opened, "{path}");
        }
        let opened = within("C:\\Work\\Repo", "c:/work/repo/src/A.cs");
        assert_eq!(opened.as_deref(), Some("src/A.cs"));
    }
}
