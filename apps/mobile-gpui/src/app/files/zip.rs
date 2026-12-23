//! The page of a ZIP archive: how it gets to the phone, and the files it holds.
use super::archive::{self, Archive, Fault, Row, RowKind, TimeLeft};
use super::held::{self, Attachment};
use super::preview::{File, Look};
use super::viewer::Viewer;
use super::*;
use crate::input::{Edited, Submit};
use crate::net::fetch::{From, Step, Want};
use gpui::{Pixels, Task, UniformListScrollHandle, uniform_list};
use header_actions::Slot;
use message_files::readable_size;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

/// Larger archives only load when asked to.
const LIMIT: u64 = 50 * 1024 * 1024;
const ROW: f32 = 44.;
const FILTER: f32 = 38.;
const FILTER_TOP: f32 = 10.5;
const FILTER_SPACE: f32 = FILTER_TOP + FILTER + 8.75;

pub(super) enum Origin {
    /// By its path in the workspace.
    Workspace(String),
    Attachment(Attachment),
}

impl Origin {
    fn name(&self) -> &str {
        match self {
            Self::Workspace(path) => path.rsplit(['/', '\\']).next().unwrap_or(path),
            Self::Attachment(attachment) => attachment.name(),
        }
    }
}

enum Stage {
    Wanted,
    /// Waits for the address of a file in the workspace.
    Linking(u64),
    Loading {
        since: Instant,
        received: u64,
        left: Option<TimeLeft>,
        _task: Task<()>,
    },
    Cancelled,
    Lost,
    TooLarge(u64),
    Broken(Option<&'static str>),
    Opening {
        _task: Task<()>,
    },
    Locked {
        wrong: bool,
    },
    Ready(Arc<Archive>),
}

enum Saving {
    Idle,
    Asked(u64),
    Loading { _task: Task<()> },
    Ready,
}

pub(super) struct Zip {
    key: u64,
    origin: Origin,
    stage: Stage,
    /// The connection that the last download went over.
    epoch: Option<u64>,
    anyway: bool,
    file: Option<File>,
    saving: Saving,
    password: Entity<TextInput>,
    search: Entity<TextInput>,
    query: String,
    collapsed: HashSet<String>,
    rows: Rc<[Row]>,
    scroll: UniformListScrollHandle,
}

impl Zip {
    pub(super) fn attachment(&self) -> Option<&Attachment> {
        match &self.origin {
            Origin::Attachment(attachment) => Some(attachment),
            Origin::Workspace(_) => None,
        }
    }

    pub(super) fn waits_for(&self, sequence: u64) -> bool {
        matches!(self.stage, Stage::Linking(asked) if asked == sequence)
            || matches!(self.saving, Saving::Asked(asked) if asked == sequence)
    }

    fn size(&self) -> u64 {
        match (&self.file, &self.origin) {
            (Some(file), _) => file.size,
            (None, Origin::Attachment(attachment)) => attachment.size(),
            (None, Origin::Workspace(_)) => 0,
        }
    }

    fn arrange_rows(&mut self) {
        if let Stage::Ready(archive) = &self.stage {
            self.rows = archive.rows(&self.collapsed, &self.query).into();
        }
    }

    fn offset(&self) -> Pixels {
        self.scroll.0.borrow().base_handle.offset().y
    }
}

pub(super) struct ZipPage {
    pub(super) heading: (String, String, bool),
    pub(super) actions: Vec<Slot>,
    pub(super) body: AnyElement,
}

impl App {
    pub(super) fn new_zip(
        &self,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Page {
        let key = held::next_key();
        let hint = self.local("File password");
        let password = cx.new(|cx| TextInput::new(&hint, "", cx).inline().masked());
        cx.subscribe(&password, |_, _, _: &Edited, cx| cx.notify())
            .detach();
        cx.subscribe_in(&password, window, |app, _, _: &Submit, window, cx| {
            app.unlock_zip(window, cx);
        })
        .detach();
        let search = cx.new(|cx| TextInput::new("", "", cx).search());
        cx.subscribe(&search, move |app, input, _: &Edited, cx| {
            let query = input.read(cx).text();
            if let Some(zip) = app.zip(key).filter(|zip| zip.query != query) {
                zip.query = query;
                zip.arrange_rows();
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(&search, window, |_, _, _: &Submit, window, cx| {
            window.dismiss_virtual_keyboard();
            window.blur(cx);
        })
        .detach();
        let file = match &origin {
            Origin::Attachment(Attachment::Here { file, .. }) => Some(file.clone()),
            _ => None,
        };
        Page::Zip(Box::new(Zip {
            key,
            origin,
            stage: Stage::Wanted,
            epoch: None,
            anyway: false,
            file,
            saving: Saving::Idle,
            password,
            search,
            query: String::new(),
            collapsed: HashSet::new(),
            rows: Rc::new([]),
            scroll: UniformListScrollHandle::new(),
        }))
    }

    /// Shows the archive in place of the file page that found out it is one.
    pub(super) fn show_zip(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Page::File(viewer)) = self.files.stack.get(index) else {
            return;
        };
        if !viewer.is_workspace_zip() {
            return;
        }
        let page = self.new_zip(Origin::Workspace(viewer.path.clone()), window, cx);
        self.files.stack[index] = page;
        cx.notify();
    }

    fn zip(&mut self, key: u64) -> Option<&mut Zip> {
        self.files.zips().find(|zip| zip.key == key)
    }

    fn top_zip(&mut self) -> Option<&mut Zip> {
        match self.files.stack.last_mut() {
            Some(Page::Zip(zip)) => Some(zip),
            _ => None,
        }
    }

    fn set_zip(&mut self, key: u64, stage: Stage, cx: &mut Context<Self>) {
        if let Some(zip) = self.zip(key) {
            zip.stage = stage;
            cx.notify();
        }
    }

    fn start_zip(&mut self, key: u64, cx: &mut Context<Self>) {
        let epoch = self.held_epoch();
        let Some(zip) = self.zip(key) else {
            return;
        };
        zip.epoch = epoch;
        if zip.file.is_some() {
            self.open_zip(key, None, cx);
            return;
        }
        let limit = (!zip.anyway).then_some(LIMIT);
        let size = zip.size();
        if limit.is_some_and(|limit| size > limit) {
            return self.set_zip(key, Stage::TooLarge(size), cx);
        }
        let stage = match &zip.origin {
            Origin::Workspace(path) => {
                let path = path.clone();
                self.ask_workspace(Operation::Archive(path), None)
                    .map(Stage::Linking)
            }
            Origin::Attachment(Attachment::Sent(file)) => {
                let file = file.clone();
                self.fetch_attachment(&file, Want::Whole(limit))
                    .map(|steps| self.load_zip(key, steps, cx))
            }
            Origin::Attachment(Attachment::Here { .. }) => None,
        };
        self.set_zip(key, stage.unwrap_or(Stage::Lost), cx);
    }

    fn load_zip(
        &self,
        key: u64,
        steps: async_channel::Receiver<Step>,
        cx: &mut Context<Self>,
    ) -> Stage {
        Stage::Loading {
            since: Instant::now(),
            received: 0,
            left: None,
            _task: cx.spawn(async move |app, cx| {
                loop {
                    let step = steps.recv().await.ok();
                    let last = !matches!(step, Some(Step::Progress(_)));
                    let told = app.update(cx, |app, cx| app.zip_step(key, step, cx));
                    if last || told.is_err() {
                        break;
                    }
                }
            }),
        }
    }

    fn zip_step(&mut self, key: u64, step: Option<Step>, cx: &mut Context<Self>) {
        let Some(zip) = self.zip(key) else {
            return;
        };
        let total = zip.size();
        let Stage::Loading {
            since,
            received,
            left,
            ..
        } = &mut zip.stage
        else {
            return;
        };
        match step {
            Some(Step::Progress(bytes)) => {
                *received = bytes;
                *left = archive::time_left(bytes, total, since.elapsed().as_millis());
                cx.notify();
            }
            Some(Step::TooLarge(size)) => self.set_zip(key, Stage::TooLarge(size), cx),
            Some(Step::Done(file)) => {
                zip.file = Some(Arc::new(file));
                self.open_zip(key, None, cx);
            }
            Some(Step::Address(_)) | None => self.set_zip(key, Stage::Lost, cx),
        }
    }

    fn open_zip(&mut self, key: u64, password: Option<String>, cx: &mut Context<Self>) {
        let Some(file) = self.zip(key).and_then(|zip| zip.file.clone()) else {
            return;
        };
        let work = cx.background_spawn(async move { Archive::open(file, password) });
        let task = cx.spawn(async move |app, cx| {
            let opened = work.await;
            app.update(cx, |app, cx| app.zip_opened(key, opened, cx))
                .ok();
        });
        self.set_zip(key, Stage::Opening { _task: task }, cx);
    }

    fn zip_opened(&mut self, key: u64, opened: Result<Archive, Fault>, cx: &mut Context<Self>) {
        let stage = match opened {
            Ok(archive) => {
                let hint = self.local_count("Filter {count} files", archive.files as i64);
                if let Some(zip) = self.zip(key) {
                    zip.search
                        .update(cx, |input, cx| input.set_placeholder(&hint, cx));
                }
                Stage::Ready(Arc::new(archive))
            }
            Err(Fault::Locked) => Stage::Locked { wrong: false },
            Err(Fault::WrongPassword) => Stage::Locked { wrong: true },
            Err(Fault::Broken(problem)) => Stage::Broken(problem),
        };
        self.set_zip(key, stage, cx);
        if let Some(zip) = self.zip(key) {
            zip.arrange_rows();
        }
    }

    fn unlock_zip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(zip) = self.top_zip() else {
            return;
        };
        let password = zip.password.read(cx).text();
        if !matches!(zip.stage, Stage::Locked { .. }) || password.is_empty() {
            return;
        }
        let key = zip.key;
        zip.password.update(cx, |input, cx| input.reset("", cx));
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.open_zip(key, Some(password), cx);
    }

    pub(super) fn receive_zip(
        &mut self,
        sequence: u64,
        result: Option<Data>,
        cx: &mut Context<Self>,
    ) {
        let Some(zip) = self.files.zips().find(|zip| zip.waits_for(sequence)) else {
            return;
        };
        let key = zip.key;
        if matches!(zip.saving, Saving::Asked(asked) if asked == sequence) {
            let file = match result {
                Some(Data::File(file)) => Some(file),
                _ => None,
            };
            return self.zip_saved(key, file, cx);
        }
        let limit = (!zip.anyway).then_some(LIMIT);
        let name = zip.origin.name().to_owned();
        let steps = match result {
            Some(Data::Asset(url)) => {
                self.fetch(From::Url(url), &name, "application/zip", Want::Whole(limit))
            }
            _ => None,
        };
        let stage = match steps {
            Some(steps) => self.load_zip(key, steps, cx),
            None => Stage::Lost,
        };
        self.set_zip(key, stage, cx);
    }

    /// Hands the archive to the share sheet, after it is downloaded if it still has to be.
    pub(in crate::app) fn save_zip(&mut self, cx: &mut Context<Self>) {
        let Some(zip) = self.top_zip() else {
            return;
        };
        if !matches!(zip.saving, Saving::Idle) {
            return;
        }
        let key = zip.key;
        let saving = if zip.file.is_some() {
            Some(Saving::Ready)
        } else {
            match &zip.origin {
                Origin::Workspace(path) => {
                    let path = path.clone();
                    self.ask_workspace(Operation::Download(path), None)
                        .map(Saving::Asked)
                }
                Origin::Attachment(Attachment::Sent(file)) => {
                    let file = file.clone();
                    let steps = self.fetch_attachment(&file, Want::Whole(None));
                    steps.map(|steps| Saving::Loading {
                        _task: cx.spawn(async move |app, cx| {
                            let mut file = None;
                            while let Ok(step) = steps.recv().await {
                                if let Step::Done(done) = step {
                                    file = Some(done);
                                }
                            }
                            app.update(cx, |app, cx| app.zip_saved(key, file, cx)).ok();
                        }),
                    })
                }
                Origin::Attachment(Attachment::Here { .. }) => None,
            }
        };
        match saving {
            Some(saving) => {
                if let Some(zip) = self.zip(key) {
                    zip.saving = saving;
                }
                cx.notify();
            }
            None => self.zip_not_shared(cx),
        }
    }

    fn zip_saved(&mut self, key: u64, file: Option<Picked>, cx: &mut Context<Self>) {
        let Some(zip) = self.zip(key) else {
            return;
        };
        match file {
            Some(file) => {
                zip.file = Some(Arc::new(file));
                zip.saving = Saving::Ready;
                cx.notify();
            }
            None => {
                zip.saving = Saving::Idle;
                self.zip_not_shared(cx);
            }
        }
    }

    fn share_zip(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(zip) = self.zip(key) else {
            return;
        };
        if !matches!(zip.saving, Saving::Ready) {
            return;
        }
        zip.saving = Saving::Idle;
        let file = zip.file.clone();
        if !file.is_some_and(|file| draft::attachments::media::share(window, &file)) {
            self.zip_not_shared(cx);
        }
    }

    fn zip_not_shared(&mut self, cx: &mut Context<Self>) {
        self.report(
            self.local("Could not share file"),
            self.local("Please try again."),
            cx,
        );
        cx.notify();
    }

    pub(super) fn zip_page(
        &mut self,
        index: usize,
        top: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ZipPage {
        let epoch = self.held_epoch();
        let Some(Page::Zip(zip)) = self.files.stack.get(index) else {
            return ZipPage {
                heading: Default::default(),
                actions: vec![],
                body: div().into_any_element(),
            };
        };
        let key = zip.key;
        let notice = match (&zip.origin, &zip.stage) {
            (Origin::Workspace(_), Stage::Wanted | Stage::Linking(_)) => self.files_notice(),
            _ => None,
        };
        let stale = epoch.is_some()
            && epoch != zip.epoch
            && matches!(zip.stage, Stage::Linking(_) | Stage::Lost);
        if notice.is_none() && (stale || matches!(zip.stage, Stage::Wanted)) {
            cx.defer_in(window, move |app, _, cx| app.start_zip(key, cx));
        }
        if matches!(zip.saving, Saving::Ready) {
            cx.defer_in(window, move |app, window, cx| {
                app.share_zip(key, window, cx)
            });
        }
        let title = zip.origin.name().to_owned();
        let size = zip.size();
        let subtitle = match (&zip.stage, &zip.origin) {
            (Stage::Ready(archive), _) if size > 0 => self
                .local_count("{count} files · {size}", archive.files as i64)
                .replace("{size}", &readable_size(size)),
            (Stage::Ready(archive), _) => self.local_count("{count} files", archive.files as i64),
            (_, Origin::Attachment(attachment)) => self.attachment_note(attachment),
            (_, Origin::Workspace(path)) => viewer::place(path, &self.files.project),
        };
        let mut actions = vec![Slot::SaveZip];
        if zip.attachment().is_some_and(|file| file.draft().is_some()) {
            actions.push(Slot::FileMenu);
        }
        let covered = matches!(zip.stage, Stage::Ready(_)) && zip.offset() < px(0.);
        let body = match notice {
            Some(notice) => self.notice_view(notice, cx).into_any_element(),
            None => self.zip_view(zip, top, cx),
        };
        ZipPage {
            heading: (title, subtitle, covered),
            actions,
            body,
        }
    }

    fn zip_view(&self, zip: &Zip, top: Pixels, cx: &Context<Self>) -> AnyElement {
        let key = zip.key;
        let save = |look| {
            self.file_button("zip-save-failed", "Save ZIP", look)
                .on_click(cx.listener(|app, _, _, cx| app.save_zip(cx)))
        };
        let retry = || {
            let again = self
                .file_button("zip-retry", "Try again", Look::Primary)
                .on_click(cx.listener(move |app, _, _, cx| app.start_zip(key, cx)));
            vec![again, save(Look::Secondary)]
        };
        let view = match &zip.stage {
            Stage::Ready(archive) => return self.zip_list(zip, archive, top, cx),
            Stage::Loading { received: 0, .. }
            | Stage::Wanted
            | Stage::Linking(_)
            | Stage::Opening { .. } => {
                return div()
                    .size_full()
                    .pt(top)
                    .child(self.file_loading("Opening ZIP...", cx))
                    .into_any_element();
            }
            Stage::Loading { received, left, .. } => {
                self.zip_progress(key, (*received, zip.size()), left.as_ref(), cx)
            }
            Stage::Locked { wrong } => self.zip_password(zip, *wrong, cx),
            Stage::TooLarge(size) => {
                let anyway = self
                    .file_button("zip-load-anyway", "Load anyway", Look::Primary)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if let Some(zip) = app.zip(key) {
                            zip.anyway = true;
                        }
                        app.start_zip(key, cx);
                    }));
                self.plain_state(
                    "This file is too large to preview.",
                    readable_size(*size),
                    vec![anyway, save(Look::Secondary)],
                )
            }
            Stage::Cancelled => self.plain_state(
                "Download cancelled",
                self.local("The ZIP wasn't downloaded. Try again to list its files."),
                retry(),
            ),
            Stage::Lost => self.plain_state(
                "Couldn't download this ZIP",
                self.local("Check the connection to this environment and try again."),
                retry(),
            ),
            Stage::Broken(problem) => self.plain_state(
                "Couldn't browse this ZIP",
                match problem {
                    Some(problem) => self
                        .local("{error} Save the ZIP to open it in another app.")
                        .replace("{error}", &self.local(problem)),
                    None => self.local(
                        "It may be incomplete or damaged. Save the ZIP to open it in another app.",
                    ),
                },
                vec![save(Look::Primary)],
            ),
        };
        div().size_full().pt(top).child(view).into_any_element()
    }

    fn zip_progress(
        &self,
        key: u64,
        (received, total): (u64, u64),
        left: Option<&TimeLeft>,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let left = left.map(|left| match left {
            TimeLeft::Seconds(seconds) => self
                .local_count("About {seconds} seconds left", *seconds as i64)
                .replace("{seconds}", &seconds.to_string()),
            TimeLeft::Minutes(minutes) => self
                .local_count("About {minutes} minutes left", *minutes as i64)
                .replace("{minutes}", &minutes.to_string()),
        });
        let note = match left {
            Some(left) => self
                .local("Downloading the ZIP so its files can be listed. {timeLeft} on this connection.")
                .replace("{timeLeft}", &left),
            None => self.local("Downloading the ZIP so its files can be listed."),
        };
        let share = (total > 0).then(|| (received as f32 / total as f32).min(1.));
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(10.5))
            .px(px(28.))
            .child(
                text(18., 24., p.text)
                    .flex()
                    .gap(px(4.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(readable_size(received))
                    .when(total > 0, |d| {
                        d.child(
                            text(18., 24., p.muted)
                                .font_weight(FontWeight::NORMAL)
                                .child(
                                    self.local("of {total}")
                                        .replace("{total}", &readable_size(total)),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .id("zip-progress")
                    .role(gpui::Role::ProgressIndicator)
                    .aria_label(self.local("ZIP download progress"))
                    .w_full()
                    .h(px(3.5))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(if share.is_some() {
                        rgb(p.subtle_strong)
                    } else {
                        rgb(p.accent).alpha(0.3)
                    })
                    .children(share.map(|share| {
                        div()
                            .h_full()
                            .w(gpui::relative(share))
                            .rounded_full()
                            .bg(rgb(p.accent))
                    })),
            )
            .child(text(14., 20., p.muted).child(note))
            .child(
                self.file_button("zip-cancel", "Cancel", Look::Secondary)
                    .on_click(
                        cx.listener(move |app, _, _, cx| app.set_zip(key, Stage::Cancelled, cx)),
                    ),
            )
    }

    fn zip_password(&self, zip: &Zip, wrong: bool, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let empty = zip.password.read(cx).text().is_empty();
        let unlock = self.file_button("zip-unlock", "Unlock", Look::Primary);
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(21.))
            .child(
                div()
                    .w_full()
                    .max_w(px(336.))
                    .flex()
                    .flex_col()
                    .gap(px(10.5))
                    .child(
                        text(14., 21., p.text)
                            .text_center()
                            .child(self.local(if wrong {
                                "Incorrect password. Try again."
                            } else {
                                "This file requires a password."
                            })),
                    )
                    .child(
                        text(16., 22., p.text)
                            .id("zip-password")
                            .debug_selector(|| "zip-password".into())
                            .aria_label(self.local("File password"))
                            .min_h(px(47.))
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .rounded(px(14.))
                            .border_1()
                            .border_color(rgb(p.line))
                            .bg(rgb(p.card))
                            .child(div().flex_1().min_w_0().child(zip.password.clone())),
                    )
                    .child(if empty {
                        unlock.opacity(0.5)
                    } else {
                        unlock
                            .on_click(cx.listener(|app, _, window, cx| app.unlock_zip(window, cx)))
                    }),
            )
    }

    fn zip_list(
        &self,
        zip: &Zip,
        archive: &Arc<Archive>,
        top: Pixels,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rows = zip.rows.clone();
        let query = zip.query.trim();
        let (list, offset) = if rows.is_empty() {
            let view = if zip.query.is_empty() {
                self.plain_state("This ZIP is empty", self.local("It has no files."), vec![])
            } else {
                let search = zip.search.clone();
                let clear = self
                    .file_button("zip-clear-filter", "Clear filter", Look::Secondary)
                    .on_click(move |_, window, cx| {
                        search.update(cx, |field, cx| field.clear(window, cx));
                    });
                self.plain_state(
                    &self
                        .local("No files match “{query}”")
                        .replace("{query}", query),
                    self.local("The filter checks file names and folder paths."),
                    vec![clear],
                )
            };
            let view = view.h_auto().pt(top + px(FILTER_SPACE + 14.));
            (view.into_any_element(), px(0.))
        } else {
            let (key, archive) = (zip.key, archive.clone());
            let list = uniform_list(
                "zip-rows",
                rows.len(),
                cx.processor(
                    move |app: &mut Self, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|row| rows.get(row))
                            .map(|row| app.zip_row(key, &archive, row, cx))
                            .collect()
                    },
                ),
            )
            .track_scroll(&zip.scroll)
            .size_full()
            .pt(top + px(FILTER_SPACE))
            .pb(px(40.))
            .into_any_element();
            (list, zip.offset())
        };
        div()
            .id("zip-files")
            .relative()
            .size_full()
            .on_scroll(cx.listener(|_, _, window, cx| {
                window.dismiss_virtual_keyboard();
                cx.notify();
            }))
            .child(list)
            .child(self.zip_filter(zip, top + offset))
            .into_any_element()
    }

    fn zip_filter(&self, zip: &Zip, top: Pixels) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let search = zip.search.clone();
        text(15., 20., p.text)
            .absolute()
            .top(top + px(FILTER_TOP))
            .left(px(14.))
            .right(px(14.))
            .h(px(FILTER))
            .occlude()
            .px(px(10.5))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded(px(10.))
            .bg(rgb(p.subtle))
            .child(icons::feed("magnifyingglass", 15., p.muted))
            .child(
                div()
                    .id("zip-filter")
                    .debug_selector(|| "zip-filter".into())
                    .aria_label(self.local("Filter files in ZIP"))
                    .flex_1()
                    .min_w_0()
                    .child(zip.search.clone()),
            )
            .when(!zip.query.is_empty(), |d| {
                d.child(
                    div()
                        .id("zip-filter-clear")
                        .debug_selector(|| "zip-filter-clear".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Clear filter"))
                        .flex_none()
                        .w(px(36.))
                        .mr(px(-10.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(16.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(rgb(p.muted))
                                .child(
                                    icons::Icon::Close
                                        .render()
                                        .size(px(11.))
                                        .text_color(rgb(p.bg)),
                                ),
                        )
                        .on_click(move |_, window, cx| {
                            search.update(cx, |field, cx| field.clear(window, cx));
                        }),
                )
            })
    }

    fn zip_row(
        &self,
        key: u64,
        archive: &Arc<Archive>,
        row: &Row,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let (mark, folder, trailing, spoken) = match &row.kind {
            RowKind::File(entry) => (
                transcript::file_icon(name(&row.path))
                    .map(|icon| gpui::img(icon).size(px(17.)).into_any_element()),
                None,
                readable_size(entry.size),
                row.path.clone(),
            ),
            RowKind::Folder { files, open } => (
                Some(icons::feed("folder", 17., p.tertiary).into_any_element()),
                Some(if *open {
                    "chevron.down"
                } else {
                    "chevron.right"
                }),
                if *open {
                    String::new()
                } else {
                    self.local_count("{count} files", *files as i64)
                },
                self.local("{path} folder").replace("{path}", &row.path),
            ),
        };
        let (above, title) = match row.kind {
            RowKind::Folder { .. } => archive::folder_label(&row.label),
            RowKind::File(_) => (String::new(), row.label.as_str()),
        };
        let id = format!("zip-row-{}", row.path);
        let selector = id.clone();
        let (archive, path, kind) = (archive.clone(), row.path.clone(), row.kind.clone());
        let row = text(15., 20., p.text)
            .id(id)
            .debug_selector(move || selector)
            .role(gpui::Role::Button)
            .aria_label(spoken)
            .flex_1()
            .min_w_0()
            .h(px(ROW))
            .pl(px(8. + row.depth as f32 * 18.))
            .pr(px(8.75))
            .flex()
            .items_center()
            .gap(px(5.25))
            .rounded(px(8.))
            .active(|d| d.bg(rgb(p.subtle)))
            .child(
                div()
                    .flex_none()
                    .w(px(14.))
                    .flex()
                    .justify_center()
                    .children(folder.map(|icon| icons::feed(icon, 12., p.muted))),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(17.5))
                    .flex()
                    .justify_center()
                    .children(mark),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .when(!above.is_empty(), |d| {
                        d.child(div().flex_none().text_color(rgb(p.muted)).child(above))
                    })
                    .child(div().min_w_0().truncate().child(title.to_owned())),
            )
            .child(text(12., 16., p.muted).flex_none().child(trailing))
            .on_click(cx.listener(move |app, _, window, cx| {
                let Some(zip) = app.zip(key) else {
                    return;
                };
                match &kind {
                    RowKind::Folder { .. } => {
                        if !zip.collapsed.remove(&path) {
                            zip.collapsed.insert(path.clone());
                        }
                        zip.arrange_rows();
                        cx.notify();
                    }
                    RowKind::File(entry) => {
                        let viewer = Viewer::held(held::Origin::Entry {
                            archive: archive.clone(),
                            entry: entry.clone(),
                            inside: zip.origin.name().to_owned(),
                        });
                        app.push_files(Page::File(Box::new(viewer)), window, cx);
                    }
                }
            }));
        div()
            .w_full()
            .flex()
            .px(px(7.))
            .child(row)
            .into_any_element()
    }
}
