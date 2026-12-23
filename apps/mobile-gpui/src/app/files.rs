//! The files of a thread's folder: the tree and the files opened from it, pushed as pages
//! over the open thread or the new one.
mod archive;
mod bridge;
mod held;
mod locate;
mod markdown;
mod native;
mod page;
mod picture;
mod player;
mod preview;
mod pull;
mod source;
mod table;
mod tree;
mod viewer;
mod zip;

use super::*;
use crate::icons;
use crate::net::inspect::{Data, Operation, Reply};
use crate::net::uploads::Picked;
use gpui::{AnyElement, Bounds, Div, Stateful};
pub(super) use held::Attachment;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use tree::Tree;
use viewer::Viewer;
use zip::Zip;

pub(super) use bridge::free_pictures;
pub(super) use markdown::PICTURE;

/// Pictures of an open file that load at the same time.
const PICTURES: usize = 4;

#[derive(Default)]
pub(super) struct State {
    stack: Vec<Page>,
    project: String,
    dropped: bool,
    pictures: Pictures,
    /// The search for the file of a link that was tapped. A new tap replaces it.
    locating: Option<gpui::Task<()>>,
}

/// Pictures that Markdown files embed, on their way to the phone.
#[derive(Default)]
struct Pictures {
    waiting: VecDeque<(String, Sender<Picked>)>,
    loading: HashMap<u64, Sender<Picked>>,
}

enum Page {
    Tree(Box<Tree>),
    File(Box<Viewer>),
    Zip(Box<Zip>),
}

/// The folder that pages read from. It moves when a thread gets its own worktree.
#[derive(Clone, PartialEq)]
struct Place {
    project: String,
    root: String,
    worktree: Option<String>,
}

/// Why a page has nothing of its own to show.
pub(super) enum Notice {
    Loading(&'static str),
    Unavailable(&'static str, String),
}

impl State {
    pub(super) fn is_open(&self) -> bool {
        !self.stack.is_empty()
    }

    pub(super) fn close(&mut self) {
        self.stack.clear();
        self.pictures = Pictures::default();
    }

    /// The part of a Markdown file that a transcript row name stands for.
    pub(super) fn shown_blocks(&self, row: &str) -> Option<Rc<[transcript::Block]>> {
        let (version, part) = row.strip_prefix("file-")?.split_once('-')?;
        let (version, part) = (version.parse::<u64>().ok()?, part.parse().ok()?);
        self.stack.iter().find_map(|page| match page {
            Page::File(viewer) if viewer.version() == version => {
                viewer.document.as_ref()?.laid_out(part)
            }
            _ => None,
        })
    }

    fn trees(&mut self) -> impl Iterator<Item = &mut Tree> {
        self.stack.iter_mut().filter_map(|page| match page {
            Page::Tree(tree) => Some(&mut **tree),
            _ => None,
        })
    }

    /// The tree on top, the only one a tap can reach.
    fn tree(&mut self) -> Option<&mut Tree> {
        match self.stack.last_mut()? {
            Page::Tree(tree) => Some(tree),
            _ => None,
        }
    }

    fn viewers(&mut self) -> impl Iterator<Item = &mut Viewer> {
        self.stack.iter_mut().filter_map(|page| match page {
            Page::File(viewer) => Some(&mut **viewer),
            _ => None,
        })
    }

    fn zips(&mut self) -> impl Iterator<Item = &mut Zip> {
        self.stack.iter_mut().filter_map(|page| match page {
            Page::Zip(zip) => Some(&mut **zip),
            _ => None,
        })
    }

    /// The file on top.
    fn viewer(&mut self) -> Option<&mut Viewer> {
        match self.stack.last_mut()? {
            Page::File(viewer) => Some(viewer),
            _ => None,
        }
    }
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn text(size: f32, line: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(line))
        .text_color(rgb(color))
}

impl App {
    /// The page the user looks at, which may cover the screen it was opened from.
    pub(super) fn face(&self) -> Screen {
        match self.files.stack.len().checked_sub(1) {
            Some(top) => Screen::Files(top),
            None => self.under_every_file(),
        }
    }

    fn under_every_file(&self) -> Screen {
        if self.terminal.is_open() {
            Screen::Terminal
        } else if self.reviewing() {
            Screen::Review
        } else {
            self.screen.clone()
        }
    }

    /// The page under the one the user looks at.
    pub(super) fn under_files(&self) -> Option<Screen> {
        Some(match self.files.stack.len().checked_sub(1)? {
            0 => self.under_every_file(),
            top => Screen::Files(top - 1),
        })
    }

    /// Leaves the files page on top. False when there is none.
    pub(super) fn pop_files(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.files.stack.pop().is_none() {
            return false;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        cx.notify();
        true
    }

    fn push_files(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let behind = self.face();
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.files.stack.push(page);
        self.slide_in(behind, cx);
        cx.notify();
    }

    pub(super) fn open_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.is_open()
            || !matches!(self.screen, Screen::New { .. } | Screen::Thread { .. })
        {
            return;
        }
        let tree = self.new_tree(None, window, cx);
        self.files.project.clear();
        self.push_files(Page::Tree(Box::new(tree)), window, cx);
        self.sync_files();
    }

    fn files_place(&self) -> Option<Place> {
        let (_, project, worktree) = self.inspect_place()?;
        Some(Place {
            project: project.id.clone(),
            root: project.root.clone(),
            worktree: worktree.map(str::to_owned),
        })
    }

    /// Reads what a page still misses once its folder is known or its server is back.
    pub(super) fn sync_files(&mut self) {
        if !self.files.is_open() {
            return;
        }
        let Some((env, project, _)) = self.inspect_place() else {
            return;
        };
        if env.status != Status::Connected || !env.access.files_read {
            return;
        }
        let title = project.title.clone();
        let place = self.files_place();
        self.files.project = title;
        let reconnected = std::mem::take(&mut self.files.dropped);
        for tree in self.files.trees() {
            tree.settle(place.as_ref(), reconnected);
        }
        for viewer in self.files.viewers() {
            viewer.settle(place.as_ref(), reconnected);
        }
        self.read_folders();
        self.read_viewers();
    }

    pub(super) fn files_disconnected(&mut self, owner: Owner) {
        if matches!(&self.screen, Screen::New { owner: open, .. } | Screen::Thread { owner: open, .. } if *open == owner)
        {
            let message = self.local("Couldn't load files");
            self.files
                .trees()
                .for_each(|tree| tree.disconnected(&message));
            self.files.viewers().for_each(Viewer::disconnected);
            self.files.dropped = true;
            self.files.pictures = Pictures::default();
        }
    }

    /// Loads a picture that a Markdown file embeds by its path.
    pub(super) fn file_picture(&mut self, path: &str) -> Option<async_channel::Receiver<Picked>> {
        if self
            .files
            .viewer()
            .is_some_and(|viewer| viewer.held.is_some())
        {
            return None;
        }
        let place = self.files_place()?;
        let path = viewer::within(&place.worktree.unwrap_or(place.root), path)?;
        let (reply, picture) = async_channel::bounded(1);
        self.files.pictures.waiting.push_back((path, reply));
        self.load_file_pictures();
        Some(picture)
    }

    fn load_file_pictures(&mut self) {
        while self.files.pictures.loading.len() < PICTURES
            && let Some((path, reply)) = self.files.pictures.waiting.pop_front()
        {
            if !reply.is_closed()
                && let Some(sequence) = self.ask_workspace(Operation::Download(path), None)
            {
                self.files.pictures.loading.insert(sequence, reply);
            }
        }
    }

    /// Takes the replies the files screens asked for. Gives back the ones they did not.
    pub(super) fn receive_files(&mut self, reply: Reply, cx: &mut Context<Self>) -> Option<Reply> {
        let sequence = reply.request.sequence;
        if let Some(picture) = self.files.pictures.loading.remove(&sequence) {
            if let Some(Data::File(file)) = reply.result {
                picture.try_send(file).ok();
            }
            self.load_file_pictures();
            return None;
        }
        let viewer = self
            .files
            .stack
            .iter()
            .position(|page| matches!(page, Page::File(viewer) if viewer.waits_for(sequence)));
        if let Some(index) = viewer {
            let result = match reply.result {
                Some(data) => Ok(data),
                None => Err(reply
                    .problem
                    .map(|problem| problem.message)
                    .unwrap_or_default()),
            };
            self.receive_viewer(index, sequence, result, cx);
            return None;
        }
        if self.files.zips().any(|zip| zip.waits_for(sequence)) {
            self.receive_zip(sequence, reply.result, cx);
            return None;
        }
        let Some(tree) = self.files.trees().position(|tree| tree.waits_for(sequence)) else {
            return Some(reply);
        };
        let result = match reply.result {
            Some(Data::Entries(entries, truncated)) => Ok((entries, truncated)),
            _ => Err(reply
                .problem
                .map(|problem| problem.message)
                .filter(|message| !message.trim().is_empty())
                .unwrap_or_else(|| self.local("Couldn't load files"))),
        };
        if let Some(tree) = self.files.trees().nth(tree) {
            tree.receive(sequence, result);
        }
        self.read_folders();
        None
    }

    fn files_notice(&self) -> Option<Notice> {
        let (owner, known) = match &self.screen {
            Screen::New { owner, .. } => (*owner, true),
            Screen::Thread { owner, .. } => (*owner, self.thread_detail().is_some()),
            _ => return Some(Notice::Loading("Opening files...")),
        };
        if !known {
            return Some(Notice::Loading("Opening files..."));
        }
        let env = self
            .environments
            .iter()
            .find(|env| env.id == owner && env.status == Status::Connected);
        let Some(env) = env else {
            return Some(Notice::Loading("Checking file access..."));
        };
        if !env.access.files_read {
            return Some(Notice::Unavailable(
                "Files unavailable",
                self.local("This connection cannot read host files."),
            ));
        }
        self.inspect_place().is_none().then(|| {
            Notice::Unavailable(
                "Files unavailable",
                self.local("This thread does not have an active workspace path."),
            )
        })
    }

    pub(super) fn notice_view(&self, notice: Notice, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let view = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(21.));
        let title = |title: &str| {
            text(18., 23., p.text)
                .text_center()
                .font_weight(FontWeight::BOLD)
                .child(self.local(title))
        };
        match notice {
            Notice::Loading(message) => view
                .gap(px(17.5))
                .child(
                    gpui::svg()
                        .data(thread_header::WORDMARK)
                        .w(px(53.))
                        .h(px(32.))
                        .text_color(rgb(p.text)),
                )
                .child(title(message))
                .child(self.spinner(36., p.muted, cx)),
            Notice::Unavailable(heading, detail) => view.gap(px(7.)).child(title(heading)).child(
                text(14., 21., p.muted)
                    .max_w(px(320.))
                    .text_center()
                    .child(detail),
            ),
        }
    }

    pub(super) fn files_screen(
        &mut self,
        index: usize,
        glass: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let top = motion::safe_area(window, cx).top + px(conversation::HEADER);
        let bottom = f32::from(motion::bottom_inset(window, cx));
        let project = self.files.project.clone();
        let mut title = self.local("Files");
        let mut subtitle = project.clone();
        let mut covered = false;
        let mut actions = None;
        let body: AnyElement = match self.files.stack.get(index) {
            Some(Page::Tree(tree)) => {
                covered = tree.scrolled();
                if let Some(folder) = &tree.folder {
                    subtitle.clone_from(folder);
                }
                match self.files_notice().filter(|_| tree.is_empty()) {
                    Some(notice) => self.notice_view(notice, cx).into_any_element(),
                    None => self.tree_view(index, top, window, cx),
                }
            }
            Some(Page::File(viewer)) => {
                (title, subtitle) = match &viewer.held {
                    Some(held) => self.held_heading(held),
                    None => viewer.heading(&project),
                };
                covered = viewer.scrolled();
                if let Some(folder) = viewer.names_folder() {
                    cx.defer_in(window, move |app, window, cx| {
                        app.show_folder(index, folder, window, cx);
                    });
                }
                if viewer.hands_over() {
                    cx.defer_in(window, move |app, window, cx| {
                        app.hand_over_file(index, window, cx);
                    });
                }
                if viewer.is_workspace_zip() {
                    cx.defer_in(window, move |app, window, cx| {
                        app.show_zip(index, window, cx)
                    });
                }
                if viewer.held_waits() {
                    cx.defer_in(window, move |app, _, cx| app.read_held(index, cx));
                }
                if viewer.held_may_retry(self.held_epoch()) {
                    cx.defer_in(window, move |app, _, cx| app.retry_held(index, cx));
                }
                if viewer.quick_waits() {
                    cx.defer_in(window, move |app, window, cx| {
                        app.open_quick(index, window, cx);
                    });
                }
                let notice = if viewer.is_empty() && viewer.held.is_none() {
                    self.files_notice()
                } else {
                    None
                };
                match notice.or_else(|| {
                    viewer
                        .opening()
                        .then_some(Notice::Loading("Opening file..."))
                }) {
                    Some(notice) => self.notice_view(notice, cx).into_any_element(),
                    None => {
                        let menu = vec![header_actions::Slot::FileMenu];
                        actions = self.capsule(menu, glass, cx);
                        self.viewer_view(index, top, window, cx)
                    }
                }
            }
            Some(Page::Zip(_)) => {
                let page = self.zip_page(index, top, window, cx);
                (title, subtitle, covered) = page.heading;
                actions = self.capsule(page.actions, glass, cx);
                page.body
            }
            None => div().into_any_element(),
        };
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(body)
            .children(self.file_saved_toast(index, bottom))
            .child(self.bar(
                ("Back", title),
                (subtitle, false),
                (top, covered),
                actions,
                glass,
                cx,
            ))
    }
}
