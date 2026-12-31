//! The tree of a folder, with its search field.
use super::super::*;
use super::pull::Pull;
use super::{Page, Place, name, parent, text};
use crate::icons::{self, Icon};
use crate::net::inspect::{Entry, Operation, join};
use gpui::{AnyElement, Div, Pixels, Task, UniformListScrollHandle, uniform_list};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::time::Duration;

const SEARCH_DELAY: Duration = Duration::from_millis(200);
const SEARCH_BAR: f32 = 47.;
const SEARCH_GAP: f32 = 27.;
const ROW: f32 = 46.;
/// How many folders may load at once.
const AT_ONCE: usize = 4;

pub(super) struct Tree {
    place: Option<Place>,
    /// The folder this tree shows when it is not the thread's own.
    pub(super) folder: Option<String>,
    open: HashSet<String>,
    folders: HashMap<String, Folder>,
    queue: VecDeque<String>,
    search: Entity<TextInput>,
    query: String,
    found: Option<Found>,
    wait: Option<Task<()>>,
    selected: Option<String>,
    refreshing: bool,
    rows: Rc<[Row]>,
    scroll: UniformListScrollHandle,
    pull: Pull,
}

#[derive(Default)]
struct Folder {
    entries: Vec<Entry>,
    ask: Ask,
    /// Read since the tree opened.
    fresh: bool,
    problem: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Ask {
    #[default]
    None,
    Queued,
    Sent(u64),
}

#[derive(Default)]
struct Found {
    folders: HashMap<String, Vec<Entry>>,
    asked: Option<u64>,
    problem: Option<String>,
    truncated: bool,
}

enum Row {
    Note(Note),
    Entry {
        depth: usize,
        entry: Entry,
        open: bool,
        loading: bool,
    },
}

enum Note {
    Problem(String),
    Truncated,
}

impl Tree {
    pub(super) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn offset(&self) -> Pixels {
        self.scroll.0.borrow().base_handle.offset().y
    }

    pub(super) fn scrolled(&self) -> bool {
        !self.is_empty() && self.offset() < px(-1.)
    }

    fn pending(&self) -> bool {
        let root = self
            .folders
            .get("")
            .is_some_and(|root| root.ask != Ask::None);
        self.wait.is_some()
            || match &self.found {
                Some(found) => found.asked.is_some(),
                None => root,
            }
    }

    fn list(&mut self, path: &str) {
        let folder = self.folders.entry(path.to_owned()).or_default();
        if folder.ask == Ask::None {
            folder.ask = Ask::Queued;
            self.queue.push_back(path.to_owned());
        }
    }

    /// The folders on screen, from the root down.
    fn reachable(&self) -> Vec<String> {
        let mut paths = vec![String::new()];
        let shown = rows(|path| self.listing(path), |path| self.open.contains(path));
        paths.extend(
            shown
                .into_iter()
                .filter(|(_, entry)| entry.directory && self.open.contains(&entry.path))
                .map(|(_, entry)| entry.path.clone()),
        );
        paths
    }

    fn listing(&self, path: &str) -> Option<&[Entry]> {
        self.folders
            .get(path)
            .map(|folder| folder.entries.as_slice())
    }

    /// Starts over in a folder it did not show yet, or asks again for what failed.
    pub(super) fn settle(&mut self, place: Option<&Place>, reconnected: bool) {
        if self.place.as_ref() != place {
            self.place = place.cloned();
            self.open.clear();
            self.folders.clear();
            self.queue.clear();
            self.list("");
        } else {
            for path in self.reachable() {
                if self
                    .folders
                    .get(&path)
                    .is_none_or(|folder| reconnected && folder.problem.is_some())
                {
                    self.list(&path);
                }
            }
        }
        self.arrange_rows();
    }

    pub(super) fn disconnected(&mut self, message: &str) {
        self.queue.clear();
        for folder in self.folders.values_mut() {
            if std::mem::take(&mut folder.ask) != Ask::None {
                folder.problem = Some(message.to_owned());
            }
        }
        if let Some(found) = &mut self.found
            && found.asked.take().is_some()
        {
            found.problem = Some(message.to_owned());
        }
        self.arrange_rows();
    }

    pub(super) fn waits_for(&self, sequence: u64) -> bool {
        self.found
            .as_ref()
            .is_some_and(|found| found.asked == Some(sequence))
            || self
                .folders
                .values()
                .any(|folder| folder.ask == Ask::Sent(sequence))
    }

    /// The next folder to read, unless enough of them are on their way.
    fn next(&mut self) -> Option<String> {
        let sent = self
            .folders
            .values()
            .filter(|folder| matches!(folder.ask, Ask::Sent(_)))
            .count();
        (sent < AT_ONCE).then(|| self.queue.pop_front()).flatten()
    }

    pub(super) fn receive(&mut self, sequence: u64, result: Result<(Vec<Entry>, bool), String>) {
        if let Some(found) = &mut self.found
            && found.asked == Some(sequence)
        {
            *found = match result {
                Ok((entries, truncated)) => Found {
                    folders: group(entries),
                    truncated,
                    ..Default::default()
                },
                Err(problem) => Found {
                    problem: Some(problem),
                    ..Default::default()
                },
            };
        } else if let Some((path, folder)) = self
            .folders
            .iter_mut()
            .find(|(_, folder)| folder.ask == Ask::Sent(sequence))
        {
            folder.ask = Ask::None;
            match result {
                Err(problem) => folder.problem = Some(problem),
                Ok((mut entries, _)) => {
                    let path = path.clone();
                    entries.retain(|entry| parent(&entry.path) == path);
                    arrange(&mut entries);
                    let kept: HashSet<String> = entries
                        .iter()
                        .filter(|entry| entry.directory)
                        .map(|entry| entry.path.clone())
                        .collect();
                    folder.entries = entries;
                    folder.fresh = true;
                    folder.problem = None;
                    let stays = |other: &String| {
                        below(&path, other).is_none_or(|child| kept.contains(child))
                    };
                    self.open.retain(&stays);
                    self.folders.retain(|other, _| stays(other));
                    self.queue.retain(&stays);
                }
            }
        }
        self.arrange_rows();
    }

    fn problem(&self) -> Option<&String> {
        let root = self.folders.get("").and_then(|root| root.problem.as_ref());
        root.or_else(|| match &self.found {
            Some(found) => found.problem.as_ref(),
            None => self
                .reachable()
                .iter()
                .find_map(|path| self.folders.get(path)?.problem.as_ref()),
        })
    }

    fn arrange_rows(&mut self) {
        let asking = self.folders.values().any(|folder| folder.ask != Ask::None)
            || self
                .found
                .as_ref()
                .is_some_and(|found| found.asked.is_some());
        self.refreshing &= asking;
        let searching = self.found.is_some();
        let shown = match &self.found {
            Some(found) => rows(|path| found.folders.get(path).map(Vec::as_slice), |_| true),
            None => rows(|path| self.listing(path), |path| self.open.contains(path)),
        };
        if shown.is_empty() {
            self.rows = Rc::new([]);
            return;
        }
        let problem = self.problem().cloned().map(Note::Problem);
        let truncated = self.found.as_ref().is_some_and(|found| found.truncated);
        let notes = problem
            .into_iter()
            .chain(truncated.then_some(Note::Truncated));
        let entries = shown.into_iter().map(|(depth, entry)| {
            let open = entry.directory && (searching || self.open.contains(&entry.path));
            Row::Entry {
                depth,
                open,
                loading: open
                    && !searching
                    && self
                        .folders
                        .get(&entry.path)
                        .is_some_and(|folder| folder.ask != Ask::None),
                entry: entry.clone(),
            }
        });
        self.rows = notes.map(Row::Note).chain(entries).collect();
    }

    fn toggle(&mut self, path: &str) {
        if self.found.is_some() {
            return;
        }
        if !self.open.remove(path) {
            self.open.insert(path.to_owned());
            let folder = self.folders.get(path);
            if folder.is_none_or(|folder| !folder.fresh || folder.problem.is_some()) {
                self.list(path);
            }
        }
        self.arrange_rows();
    }
}

/// The child of `folder` that `path` is or lies in.
fn below<'a>(folder: &str, path: &'a str) -> Option<&'a str> {
    let start = if folder.is_empty() {
        0
    } else {
        path.strip_prefix(folder)?.strip_prefix('/')?;
        folder.len() + 1
    };
    if path.is_empty() {
        return None;
    }
    let end = path[start..]
        .find('/')
        .map_or(path.len(), |end| start + end);
    path.get(..end)
}

/// Letters without case, and runs of digits by their value.
pub(super) fn compare_names(left: &str, right: &str) -> Ordering {
    let (mut a, mut b) = (left.chars().peekable(), right.chars().peekable());
    loop {
        let (Some(x), Some(y)) = (a.peek().copied(), b.peek().copied()) else {
            return a.peek().is_some().cmp(&b.peek().is_some());
        };
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let run = |chars: &mut std::iter::Peekable<std::str::Chars>| {
                let mut digits = String::new();
                while let Some(digit) = chars.next_if(char::is_ascii_digit) {
                    digits.push(digit);
                }
                digits.trim_start_matches('0').to_owned()
            };
            let (x, y) = (run(&mut a), run(&mut b));
            match x.len().cmp(&y.len()).then_with(|| x.cmp(&y)) {
                Ordering::Equal => continue,
                order => return order,
            }
        }
        match x.to_lowercase().cmp(y.to_lowercase()) {
            Ordering::Equal => {
                a.next();
                b.next();
            }
            order => return order,
        }
    }
}

fn arrange(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| compare_names(name(&a.path), name(&b.path)))
    });
}

/// Search results by folder, with the folders on the way to each of them.
fn group(results: Vec<Entry>) -> HashMap<String, Vec<Entry>> {
    let mut nodes: HashMap<String, Entry> = HashMap::new();
    for entry in results {
        let mut above = parent(&entry.path);
        while !above.is_empty() {
            nodes.entry(above.to_owned()).or_insert_with(|| Entry {
                path: above.to_owned(),
                directory: true,
                ignored: false,
            });
            above = parent(above);
        }
        nodes.insert(entry.path.clone(), entry);
    }
    let mut folders: HashMap<String, Vec<Entry>> = HashMap::new();
    for entry in nodes.into_values() {
        let folder = parent(&entry.path).to_owned();
        folders.entry(folder).or_default().push(entry);
    }
    folders.values_mut().for_each(|entries| arrange(entries));
    folders
}

/// The rows from top to bottom, entering only the folders `open` accepts.
fn rows<'a>(
    list: impl Fn(&str) -> Option<&'a [Entry]>,
    open: impl Fn(&str) -> bool,
) -> Vec<(usize, &'a Entry)> {
    let mut rows = Vec::new();
    let mut waiting: Vec<_> = list("").unwrap_or_default().iter().rev().collect();
    while let Some(entry) = waiting.pop() {
        rows.push((entry.path.matches('/').count(), entry));
        if entry.directory && open(&entry.path) {
            waiting.extend(list(&entry.path).unwrap_or_default().iter().rev());
        }
    }
    rows
}

impl App {
    pub(super) fn new_tree(
        &self,
        folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Tree {
        let hint = self.local("Search files");
        let search = cx.new(|cx| TextInput::new(&hint, "", cx).search());
        cx.subscribe(&search, |app, input, _: &Edited, cx| {
            let query: String = input.read(cx).text().trim().chars().take(256).collect();
            app.search_files(query, cx);
        })
        .detach();
        cx.subscribe_in(&search, window, |_, _, _: &Submit, window, cx| {
            window.dismiss_virtual_keyboard();
            window.blur(cx);
        })
        .detach();
        Tree {
            place: None,
            folder,
            open: HashSet::new(),
            folders: HashMap::new(),
            queue: VecDeque::new(),
            search,
            query: String::new(),
            found: None,
            wait: None,
            selected: None,
            refreshing: false,
            rows: Rc::new([]),
            scroll: UniformListScrollHandle::new(),
            pull: Pull::default(),
        }
    }

    /// Asks for the folders the open trees still wait to read.
    pub(super) fn read_folders(&mut self) {
        for index in 0..self.files.stack.len() {
            while let Some(Page::Tree(tree)) = self.files.stack.get_mut(index)
                && let Some(path) = tree.next()
            {
                let folder = tree.folder.clone();
                let asked = self.ask_workspace(Operation::List(path.clone()), folder);
                let failed = self.local("Couldn't load files");
                let Some(Page::Tree(tree)) = self.files.stack.get_mut(index) else {
                    return;
                };
                if let Some(folder) = tree.folders.get_mut(&path) {
                    match asked {
                        Some(sequence) => folder.ask = Ask::Sent(sequence),
                        None => {
                            folder.ask = Ask::None;
                            folder.problem = Some(failed);
                        }
                    }
                }
                tree.arrange_rows();
            }
        }
    }

    fn search_files(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(tree) = self.files.tree().filter(|tree| tree.query != query) else {
            return;
        };
        tree.query = query;
        tree.wait = None;
        if tree.query.is_empty() {
            tree.found = None;
            tree.arrange_rows();
        } else {
            tree.wait = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SEARCH_DELAY).await;
                let _ = this.update(cx, |app, cx| {
                    app.find_files();
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    fn find_files(&mut self) {
        let Some(tree) = self.files.tree() else {
            return;
        };
        let (query, folder) = (tree.query.clone(), tree.folder.clone());
        let asked = self.ask_workspace(Operation::Search(query), folder);
        let failed = asked.is_none().then(|| self.local("Couldn't load files"));
        if let Some(tree) = self.files.tree() {
            tree.wait = None;
            let found = tree.found.get_or_insert_default();
            found.problem = failed;
            found.asked = asked;
            tree.arrange_rows();
        }
    }

    fn refresh_files(&mut self, cx: &mut Context<Self>) {
        let Some(tree) = self.files.tree() else {
            return;
        };
        tree.refreshing = true;
        for path in tree.reachable() {
            tree.list(&path);
        }
        let searching = tree.found.is_some();
        self.read_folders();
        if searching {
            self.find_files();
        }
        cx.notify();
    }

    fn follow_tree(
        &mut self,
        event: &gpui::ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.transition.is_some() {
            return;
        }
        let ready = self.files_notice().is_none();
        let Some(tree) = self.files.tree() else {
            return;
        };
        let at_top = tree.is_empty() || tree.offset() >= px(0.);
        let pulled = tree.pull.follow(
            event,
            tree.scroll.0.borrow().base_handle.bounds().size,
            at_top,
            ready && !tree.refreshing,
        );
        if event.touch_phase == gpui::TouchPhase::Started
            && tree.search.focus_handle(cx).is_focused(window)
        {
            window.dismiss_virtual_keyboard();
            window.blur(cx);
        }
        if pulled {
            self.refresh_files(cx);
        }
        cx.notify();
    }

    pub(super) fn tree_view(
        &mut self,
        index: usize,
        top: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let Some(Page::Tree(tree)) = self.files.stack.get_mut(index) else {
            return div().into_any_element();
        };
        let refreshing = tree.refreshing;
        let hold = tree.pull.offset(refreshing, window, cx);
        let rows = tree.rows.clone();
        let scroll = tree.scroll.clone();
        let list = if rows.is_empty() {
            self.no_files(index, cx).pt(top).into_any_element()
        } else {
            uniform_list(
                "thread-file-rows",
                rows.len(),
                cx.processor(
                    move |app: &mut Self, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|row| rows.get(row))
                            .map(|row| app.tree_row(index, row, cx))
                            .collect()
                    },
                ),
            )
            .track_scroll(&scroll)
            .size_full()
            .pt(top + px(8.))
            .pb(px(SEARCH_GAP + SEARCH_BAR + 20.))
            .into_any_element()
        };
        let fade = |from: f32, to: f32, share: f32| {
            div()
                .w_full()
                .h(gpui::relative(share))
                .bg(gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(rgb(p.bg).alpha(from), 0.),
                    gpui::linear_color_stop(rgb(p.bg).alpha(to), 1.),
                ))
        };
        div()
            .id("thread-files")
            .size_full()
            .on_scroll(cx.listener(Self::follow_tree))
            .child(div().relative().size_full().top(px(hold)).child(list))
            .children(self.pull_mark(hold, refreshing, top, cx))
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .w_full()
                    .h(px(98.))
                    .child(fade(0., 0.72, 0.58))
                    .child(fade(0.72, 0.96, 0.42)),
            )
            .children(self.tree_search(index, window, cx))
            .into_any_element()
    }

    fn no_files(&self, index: usize, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let body = div().size_full();
        let Some(Page::Tree(tree)) = self.files.stack.get(index) else {
            return body;
        };
        let words = |title: &str, message: String| {
            text(14., 21., p.text)
                .flex()
                .flex_col()
                .gap(px(3.5))
                .child(div().font_weight(FontWeight::BOLD).child(self.local(title)))
                .child(text(12., 17., p.muted).child(message))
        };
        let pending = tree.pending();
        let view = match tree.problem() {
            Some(problem) => words("Files unavailable", problem.clone()).child(
                div().mt(px(7.)).flex().child(
                    text(14., 19., p.text)
                        .id("thread-files-retry")
                        .debug_selector(|| "thread-files-retry".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Try again"))
                        .min_h(px(44.))
                        .px(px(17.5))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .bg(rgb(p.subtle))
                        .font_weight(FontWeight::BOLD)
                        .child(self.local("Try again"))
                        .when(pending, |d| d.opacity(0.5))
                        .when(!pending, |d| {
                            d.on_click(cx.listener(|app, _, _, cx| app.refresh_files(cx)))
                        }),
                ),
            ),
            None if pending || tree.place.is_none() => div().child(self.spinner(20., p.muted, cx)),
            None => words(
                "No files found",
                self.local(if tree.found.is_some() {
                    "Try a different search."
                } else {
                    "The workspace is empty."
                }),
            ),
        };
        body.child(view.px(px(14.)).py(px(17.5)))
    }

    fn tree_row(&self, index: usize, row: &Row, cx: &Context<Self>) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let (depth, entry, open, loading) = match row {
            Row::Note(note) => {
                let message = match note {
                    Note::Problem(message) => message.clone(),
                    Note::Truncated => {
                        self.local("More search results available. Refine your search to see them.")
                    }
                };
                return div()
                    .h(px(ROW))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .child(
                        text(12., 16., p.muted)
                            .w_full()
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(message),
                    )
                    .into_any_element();
            }
            Row::Entry {
                depth,
                entry,
                open,
                loading,
            } => (*depth, entry, *open, *loading),
        };
        let Entry {
            path,
            directory,
            ignored,
        } = entry.clone();
        let selected = matches!(self.files.stack.get(index), Some(Page::Tree(tree)) if tree.selected.as_ref() == Some(&path));
        let title = name(&path).to_owned();
        let mark = if directory {
            Some(icons::feed("folder", 17., p.tertiary).into_any_element())
        } else {
            transcript::file_icon(&title)
                .map(|icon| gpui::img(icon).size(px(17.)).into_any_element())
        };
        let key = format!("thread-file-{path}");
        let selector = key.clone();
        let ink = match (selected, ignored) {
            (true, _) => p.selected_text,
            (false, true) => p.tertiary,
            (false, false) => p.muted,
        };
        text(14., 21., ink)
            .id(key)
            .debug_selector(move || selector)
            .role(gpui::Role::Button)
            .aria_label(path.clone())
            .aria_selected(selected)
            .size_full()
            .pl(px(8. + depth as f32 * 18.))
            .pr(px(7.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(px(12.))
            .active(|d| d.bg(rgb(p.subtle)))
            .when(selected, |d| d.bg(rgb(p.selected)))
            .child(div().flex_none().w(px(12.)).when(directory, |d| {
                d.child(icons::feed(
                    if open {
                        "chevron.down"
                    } else {
                        "chevron.right"
                    },
                    12.,
                    p.tertiary,
                ))
            }))
            .child(div().flex_none().w(px(17.)).children(mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(if selected {
                        FontWeight::BOLD
                    } else {
                        crate::MEDIUM
                    })
                    .child(title),
            )
            .when(loading, |d| d.child(self.spinner(16., p.tertiary, cx)))
            .on_click(cx.listener(move |app, _, window, cx| {
                let Some(tree) = app.files.tree() else {
                    return;
                };
                if directory {
                    tree.toggle(&path);
                    app.read_folders();
                } else {
                    tree.selected = Some(path.clone());
                    let path = match &tree.folder {
                        Some(folder) => join(folder, &path),
                        None => path.clone(),
                    };
                    app.push_viewer(path, None, true, window, cx);
                }
                cx.notify();
            }))
            .map(|row| div().w_full().h(px(ROW)).px(px(7.)).child(row))
            .into_any_element()
    }

    fn tree_search(&self, index: usize, window: &Window, cx: &Context<Self>) -> Option<Div> {
        let Some(Page::Tree(tree)) = self.files.stack.get(index) else {
            return None;
        };
        let p = self.settings.prefs.appearance.palette();
        let search = tree.search.clone();
        let filled = !search.read(cx).text().is_empty();
        let keyboard = f32::from(window.insets().ime.bottom);
        Some(
            div()
                .debug_selector(|| "thread-files-search".into())
                .absolute()
                .left(px(26.))
                .right(px(26.))
                .bottom(px((keyboard + 8.).max(SEARCH_GAP)))
                .h(px(SEARCH_BAR))
                .occlude()
                .pl(px(15.))
                .when(!filled, |d| d.pr(px(15.)))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_full()
                .bg(rgb(if p.light { 0xffffff } else { 0x292929 }))
                .border_1()
                .border_color(rgb(if p.light { 0xe4e4e7 } else { 0x3c3c3d }))
                .text_size(px(16.))
                .line_height(px(22.))
                .text_color(rgb(p.text))
                .child(icons::feed("magnifyingglass", 17., p.muted))
                .child(div().flex_1().min_w_0().child(search.clone()))
                .when(filled, |d| {
                    d.child(
                        div()
                            .id("clear-file-search")
                            .debug_selector(|| "clear-file-search".into())
                            .role(gpui::Role::Button)
                            .aria_label(self.local("Clear file search"))
                            .flex_none()
                            .w(px(44.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .size(px(18.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgb(p.muted))
                                    .child(
                                        Icon::Close.render().size(px(13.)).text_color(rgb(p.bg)),
                                    ),
                            )
                            .on_click(move |_, window, cx| {
                                search.update(cx, |field, cx| field.clear(window, cx));
                            }),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, directory: bool) -> Entry {
        Entry {
            path: path.into(),
            directory,
            ignored: false,
        }
    }

    #[test]
    fn search_results_keep_their_folders_and_sort_by_natural_name() {
        let folders = group(vec![
            entry("src/part10.rs", false),
            entry("src/Part2.rs", false),
            entry("README.md", false),
            entry("src/net/mod.rs", false),
        ]);
        let shown: Vec<_> = rows(|path| folders.get(path).map(Vec::as_slice), |_| true)
            .into_iter()
            .map(|(depth, entry)| (depth, entry.path.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (0, "src"),
                (1, "src/net"),
                (2, "src/net/mod.rs"),
                (1, "src/Part2.rs"),
                (1, "src/part10.rs"),
                (0, "README.md"),
            ]
        );
        let closed = rows(|path| folders.get(path).map(Vec::as_slice), |_| false);
        assert_eq!(closed.len(), 2);
    }
}
