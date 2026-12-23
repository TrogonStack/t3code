//! The files of the open thread's folder, as a tree in a sheet.
use super::thread_sheet::{Kind, fit, text};
use super::*;
use crate::icons;
use crate::net::inspect::{Data, Entry, Operation, Request};
use gpui::{AnyElement, Div, Pixels, Task, uniform_list};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const SEARCH_DELAY: Duration = Duration::from_millis(200);
const SEARCH_BAR: f32 = 47.;
const SEARCH_GAP: f32 = 27.;

#[derive(Default)]
pub(super) struct State {
    open: HashSet<String>,
    folders: HashMap<String, Folder>,
    search: Option<Entity<TextInput>>,
    query: String,
    found: Option<Found>,
    wait: Option<Task<()>>,
    /// The name of the file shown instead of the tree.
    file: Option<String>,
}

#[derive(Default)]
struct Folder {
    entries: Vec<Entry>,
    /// The sequence of the request that is still out.
    asked: Option<u64>,
    failed: bool,
}

#[derive(Default)]
struct Found {
    folders: HashMap<String, Vec<Entry>>,
    asked: Option<u64>,
    failed: bool,
    truncated: bool,
}

struct Row {
    depth: usize,
    entry: Entry,
    open: bool,
    loading: bool,
}

impl State {
    pub(super) fn disconnected(&mut self) {
        for folder in self.folders.values_mut() {
            folder.failed |= folder.asked.take().is_some();
        }
        if let Some(found) = &mut self.found {
            found.failed |= found.asked.take().is_some();
        }
    }
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Letters without case, and runs of digits by their value.
fn compare_names(left: &str, right: &str) -> Ordering {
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
    pub(super) fn open_thread_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_thread.sheet.is_some() {
            return;
        }
        let hint = self.local("Search files");
        let search = cx.new(|cx| TextInput::new(&hint, "", cx).search());
        cx.subscribe(&search, |app, input, _: &Edited, cx| {
            let query = input.read(cx).text().trim().to_owned();
            app.search_thread_files(query, cx);
        })
        .detach();
        cx.subscribe_in(&search, window, |_, _, _: &Submit, window, cx| {
            window.dismiss_virtual_keyboard();
            window.blur(cx);
        })
        .detach();
        self.open_thread.files = State {
            search: Some(search),
            ..Default::default()
        };
        self.open_thread_sheet(Kind::Files, window, cx);
        self.list_folder(String::new());
    }

    fn list_folder(&mut self, path: String) {
        let asked = self.ask_workspace(Operation::List(path.clone()));
        let folder = self.open_thread.files.folders.entry(path).or_default();
        folder.failed = asked.is_none();
        folder.asked = asked;
    }

    fn search_thread_files(&mut self, query: String, cx: &mut Context<Self>) {
        let files = &mut self.open_thread.files;
        if files.query == query {
            return;
        }
        files.query = query;
        files.wait = None;
        if files.query.is_empty() {
            files.found = None;
        } else {
            files.wait = Some(cx.spawn(async move |this, cx| {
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
        self.open_thread.files.wait = None;
        let query = self.open_thread.files.query.clone();
        let asked = self.ask_workspace(Operation::Search(query));
        let found = self.open_thread.files.found.get_or_insert_default();
        found.failed = asked.is_none();
        found.asked = asked;
    }

    /// Takes the replies the tree asked for. Gives back the ones it did not.
    pub(super) fn receive_files(
        &mut self,
        request: &Request,
        result: Option<Data>,
    ) -> Option<Option<Data>> {
        let files = &mut self.open_thread.files;
        let entries = |result| match result {
            Some(Data::Entries(entries, truncated)) => Some((entries, truncated)),
            _ => None,
        };
        match &request.operation {
            Operation::List(path) => {
                let folder = files
                    .folders
                    .get_mut(path)
                    .filter(|folder| folder.asked == Some(request.sequence));
                let Some(folder) = folder else {
                    return Some(result);
                };
                folder.asked = None;
                match entries(result) {
                    Some((mut entries, _)) => {
                        entries.retain(|entry| parent(&entry.path) == path);
                        arrange(&mut entries);
                        folder.entries = entries;
                        folder.failed = false;
                    }
                    None => folder.failed = true,
                }
            }
            Operation::Search(_) => {
                let found = files
                    .found
                    .as_mut()
                    .filter(|found| found.asked == Some(request.sequence));
                let Some(found) = found else {
                    return Some(result);
                };
                *found = match entries(result) {
                    Some((entries, truncated)) => Found {
                        folders: group(entries),
                        truncated,
                        ..Default::default()
                    },
                    None => Found {
                        failed: true,
                        ..Default::default()
                    },
                };
            }
            _ => return Some(result),
        }
        None
    }

    fn file_rows(&self) -> Vec<Row> {
        let files = &self.open_thread.files;
        let shown = match &files.found {
            Some(found) => rows(|path| found.folders.get(path).map(Vec::as_slice), |_| true),
            None => rows(
                |path| {
                    files
                        .folders
                        .get(path)
                        .map(|folder| folder.entries.as_slice())
                },
                |path| files.open.contains(path),
            ),
        };
        let searching = files.found.is_some();
        shown
            .into_iter()
            .map(|(depth, entry)| {
                let open = entry.directory && (searching || files.open.contains(&entry.path));
                Row {
                    depth,
                    open,
                    loading: open
                        && !searching
                        && files
                            .folders
                            .get(&entry.path)
                            .is_some_and(|folder| folder.asked.is_some()),
                    entry: entry.clone(),
                }
            })
            .collect()
    }

    pub(super) fn files_heading(&self, cx: &Context<Self>) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let project = self
            .thread_detail()
            .map(|detail| detail.facts.project_title.clone())
            .unwrap_or_default();
        let file = self.open_thread.files.file.clone();
        let title = file.clone().unwrap_or_else(|| self.local("Files"));
        let words = div()
            .min_w_0()
            .child(
                text(18., 23., p.text)
                    .truncate()
                    .font_weight(crate::HEAVY)
                    .child(title),
            )
            .child(
                text(13., 17., p.secondary_label())
                    .truncate()
                    .child(project),
            );
        let heading = div()
            .absolute()
            .left(px(20.))
            .right(px(72.))
            .top(px(20.))
            .h(px(40.))
            .flex()
            .items_center()
            .gap(px(fit(10.5)));
        if file.is_none() {
            return heading.child(words).into_any_element();
        }
        heading
            .id("thread-file-back")
            .debug_selector(|| "thread-file-back".into())
            .role(gpui::Role::Button)
            .aria_label(self.local("Back"))
            .child(icons::feed("chevron.left", fit(17.), p.text))
            .child(words)
            .on_click(cx.listener(|app, _, _, cx| {
                app.open_thread.files.file = None;
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn files_body(&self, below: Pixels, cx: &Context<Self>) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let reads = self.thread_env().is_none_or(|env| env.access.files_read);
        if !reads {
            return text(14., 19., p.muted)
                .p(px(fit(14.)))
                .child(self.local("This connection cannot read host files."))
                .into_any_element();
        }
        if self.open_thread.files.file.is_some() {
            return div()
                .id("thread-file")
                .size_full()
                .overflow_y_scroll()
                .px(px(fit(14.)))
                .pb(below)
                .text_color(rgb(p.text))
                .child(self.workspace_file(cx))
                .into_any_element();
        }
        let files = &self.open_thread.files;
        let rows = self.file_rows();
        let (asked, failed, truncated) = match (&files.found, files.folders.get("")) {
            (Some(found), _) => (found.asked.is_some(), found.failed, found.truncated),
            (None, Some(root)) => (root.asked.is_some(), root.failed, false),
            _ => (false, false, false),
        };
        let pending = asked || files.wait.is_some();
        let note = |message: &str| {
            text(13., 17., p.muted)
                .mx(px(fit(14.)))
                .my(px(fit(7.)))
                .child(self.local(message))
        };
        if rows.is_empty() {
            return self
                .no_files(failed && !pending, pending, cx)
                .into_any_element();
        }
        let count = rows.len();
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(failed, |d| d.child(note("Couldn't load files")))
            .when(truncated, |d| {
                d.child(note(
                    "More search results available. Refine your search to see them.",
                ))
            })
            .child(
                uniform_list(
                    "thread-file-rows",
                    count,
                    cx.processor(
                        move |app: &mut Self, range: std::ops::Range<usize>, _, cx| {
                            range
                                .filter_map(|index| rows.get(index))
                                .map(|row| app.file_row(row, cx))
                                .collect()
                        },
                    ),
                )
                .flex_1()
                .min_h_0()
                .pt(px(fit(8.)))
                .pb(px(SEARCH_GAP + SEARCH_BAR + 12.)),
            )
            .into_any_element()
    }

    fn no_files(&self, failed: bool, pending: bool, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let body = div().px(px(fit(14.))).py(px(fit(17.5)));
        if pending {
            return body.child(self.spinner(20., p.muted, cx));
        }
        let words = |title: &str, message: &str| {
            div()
                .flex()
                .flex_col()
                .gap(px(fit(3.5)))
                .child(
                    text(14., 19., p.text)
                        .font_weight(FontWeight::BOLD)
                        .child(self.local(title)),
                )
                .child(text(13., 18., p.muted).child(self.local(message)))
        };
        if !failed {
            return body.child(words(
                "No files found",
                if self.open_thread.files.found.is_some() {
                    "Try a different search."
                } else {
                    "The workspace is empty."
                },
            ));
        }
        body.child(words("Files unavailable", "Couldn't load files"))
            .child(
                div().mt(px(fit(10.5))).flex().child(
                    text(14., 19., p.text)
                        .id("thread-files-retry")
                        .debug_selector(|| "thread-files-retry".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Try again"))
                        .min_h(px(fit(44.)))
                        .px(px(fit(21.)))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .bg(rgb(p.subtle))
                        .font_weight(crate::MEDIUM)
                        .child(self.local("Try again"))
                        .on_click(cx.listener(|app, _, _, cx| {
                            if app.open_thread.files.found.is_some() {
                                app.find_files();
                            } else {
                                app.list_folder(String::new());
                            }
                            cx.notify();
                        })),
                ),
            )
    }

    fn file_row(&self, row: &Row, cx: &Context<Self>) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let Entry {
            path,
            directory,
            ignored,
        } = row.entry.clone();
        let title = name(&path).to_owned();
        let ink = if ignored { p.tertiary } else { p.muted };
        let mark = if directory {
            Some(icons::feed("folder", fit(17.), p.muted).into_any_element())
        } else {
            transcript::file_icon(&title)
                .map(|icon| gpui::img(icon).size(px(fit(17.))).into_any_element())
        };
        let open = row.open;
        let key = format!("thread-file-{path}");
        let selector = key.clone();
        text(14., 21., ink)
            .id(key)
            .debug_selector(move || selector)
            .role(gpui::Role::Button)
            .aria_label(path.clone())
            .mx(px(fit(7.)))
            .h(px(fit(46.)))
            .pl(px(fit(8. + row.depth as f32 * 18.)))
            .pr(px(fit(7.)))
            .flex()
            .items_center()
            .gap(px(fit(7.)))
            .rounded(px(fit(12.)))
            .active(|d| d.bg(rgb(p.subtle)))
            .child(div().flex_none().w(px(fit(12.))).when(directory, |d| {
                d.child(icons::feed(
                    if open {
                        "chevron.down"
                    } else {
                        "chevron.right"
                    },
                    fit(12.),
                    p.muted,
                ))
            }))
            .child(div().flex_none().w(px(fit(17.))).children(mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(crate::MEDIUM)
                    .child(title.clone()),
            )
            .when(row.loading, |d| d.child(self.spinner(16., p.muted, cx)))
            .on_click(cx.listener(move |app, _, window, cx| {
                if directory {
                    let files = &mut app.open_thread.files;
                    if files.found.is_some() {
                        return;
                    }
                    if !files.open.remove(&path) {
                        files.open.insert(path.clone());
                        app.list_folder(path.clone());
                    }
                } else {
                    window.dismiss_virtual_keyboard();
                    window.blur(cx);
                    app.open_workspace_file(path.clone());
                    app.open_thread.files.file = Some(title.clone());
                }
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn files_search(&self, window: &Window) -> Option<Div> {
        let files = &self.open_thread.files;
        let search = files.search.clone().filter(|_| files.file.is_none())?;
        self.thread_env().filter(|env| env.access.files_read)?;
        let p = self.settings.prefs.appearance.palette();
        let keyboard = f32::from(window.insets().ime.bottom) - super::queue_sheet::INSET;
        Some(
            div()
                .debug_selector(|| "thread-files-search".into())
                .absolute()
                .left(px(26.))
                .right(px(26.))
                .bottom(px((keyboard + 8.).max(SEARCH_GAP)))
                .h(px(SEARCH_BAR))
                .occlude()
                .px(px(15.))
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
                .child(div().flex_1().min_w_0().child(search)),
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
