use super::{popup::Item, *};
use crate::{
    composer_context::{self as context, thread_link},
    net::{media::Asset, transcript::File, uploads::Picked},
};
use draft::attachments::media as native;
use gpui::{Bounds, Div, Pixels};
use std::{rc::Rc, sync::Arc, time::Duration};

mod path;
mod photos;
mod prompt;

use path::{Kind, Place};

/// What a finger that rests on a link or a picture asks about.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
    Thread {
        environment: Option<String>,
        id: String,
    },
    /// A path and the line it names.
    File(String, Option<usize>),
    /// A file that belongs to a message.
    Sent(File),
    Picture {
        row: SharedString,
        key: String,
    },
    Context {
        row: SharedString,
        url: String,
    },
    Skill {
        label: String,
        name: String,
        path: Option<String>,
    },
    Code {
        language: String,
        source: String,
    },
    /// A page of the environment's own localhost.
    Local(String),
    /// What the user wrote, for a link that starts a new thread with it.
    Prompt(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Task {
    Open,
    Share,
    Save(Kind),
}

#[derive(Default)]
pub(super) struct State {
    busy: Option<(Target, Task)>,
    saved: Option<(Target, Rc<()>)>,
}

/// The code between fences that are longer than any run of backticks in it.
fn fenced(language: &str, source: &str) -> String {
    let longest = source.split(|c| c != '`').map(str::len).max();
    let fence = "`".repeat(longest.unwrap_or(0).max(2) + 1);
    format!(
        "{fence}{language}\n{}\n{fence}",
        source.trim_end_matches('\n')
    )
}

fn segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_') {
            out.push(byte.into());
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn context_id(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("t3-context://v1/")?;
    rest.split_once('/').map(|(_, id)| id)
}

/// The path of a web address, whose query says nothing about the kind of file.
fn web_path(url: &str) -> String {
    url::Url::parse(url).map_or_else(|_| url.to_owned(), |url| url.path().to_owned())
}

impl State {
    fn task(&self, target: &Target) -> Option<Task> {
        let (busy, task) = self.busy.as_ref()?;
        (busy == target).then_some(*task)
    }
}

impl App {
    fn placed(&self, path: &str) -> Option<Place> {
        Place::find(self.workspace_folder().as_deref(), path)
    }

    pub(super) fn reads_files(&self) -> bool {
        self.media_scope()
            .is_some_and(|(env, _)| env.access.files_read)
    }

    fn held_record(&self, row: &str, url: &str) -> Option<(String, Arc<serde_json::Value>)> {
        let id = context_id(url)?;
        let extras = self.media.rows.get(row)?;
        let own = extras.mentions.iter().find(|own| own.id == id)?;
        own.record
            .is_object()
            .then(|| (own.label.clone(), own.record.clone()))
    }

    pub(super) fn link_title(&self, target: &Target) -> String {
        match target {
            Target::Thread { environment, id } => self
                .known_thread(environment.as_deref(), id)
                .map(|(_, title)| title)
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| self.local("Thread")),
            Target::File(path, _) => self
                .placed(path)
                .map_or_else(|| path.clone(), |place| place.shown().to_owned()),
            Target::Sent(_) | Target::Code { .. } | Target::Prompt(_) => String::new(),
            Target::Skill { label, .. } => label.clone(),
            Target::Local(url) => url.clone(),
            Target::Picture { key, .. } => match Asset::read(key) {
                Some(Asset::File(path)) => self.link_title(&Target::File(path, None)),
                Some(Asset::Output { .. } | Asset::App { .. }) => String::new(),
                None => key.clone(),
            },
            Target::Context { row, url } => self
                .held_record(row, url)
                .map_or_else(|| self.local("Context unavailable"), |(label, _)| label),
        }
    }

    pub(super) fn link_items(&self, target: &Target) -> Vec<Item> {
        let item = |id: &str, label: &str| Item {
            id: id.into(),
            label: self.local(label),
            ..Default::default()
        };
        let paths = |place: &Place| {
            let full = place.full.as_ref();
            let relative = place.relative.as_ref();
            full.map(|_| item("copy-full-path", "Copy full path"))
                .into_iter()
                .chain(relative.map(|_| item("copy-relative-path", "Copy relative path")))
                .collect::<Vec<_>>()
        };
        match target {
            Target::Thread { .. } => vec![
                item("open-thread", "Open thread"),
                item("copy-link", "Copy link"),
            ],
            Target::Local(_) => vec![
                item("open-on-device", "Open on this device"),
                item("copy-link", "Copy link"),
            ],
            Target::Skill { path, .. } => vec![
                Item {
                    disabled: path.is_none(),
                    ..item("open-skill", "View instructions")
                },
                item("copy-skill", "Copy skill"),
            ],
            Target::Code { .. } => vec![
                Item {
                    icon: Some("doc.on.doc"),
                    ..item("copy-block", "Copy")
                },
                Item {
                    icon: Some("doc.text"),
                    ..item("copy-block-markdown", "Copy as Markdown")
                },
            ],
            Target::Prompt(text) => prompt::link(text)
                .map(|_| Item {
                    icon: Some("link"),
                    ..item("copy-prompt-link", "Copy prompt link")
                })
                .into_iter()
                .collect(),
            Target::Context { row, url } => vec![
                item("open-context", "Open context"),
                Item {
                    disabled: self.held_record(row, url).is_none(),
                    ..item("copy-context", "Copy context")
                },
            ],
            Target::File(path, _) => {
                let Some(place) = self.placed(path) else {
                    return vec![];
                };
                let mut items = paths(&place);
                items.push(item("open-file", "Open in file viewer"));
                items.extend(self.keep_items(target, place.shown(), true));
                items
            }
            Target::Sent(file) => {
                let library = if file.mime.starts_with("image/") {
                    Some(Kind::Image)
                } else {
                    file.mime.starts_with("video/").then_some(Kind::Video)
                };
                self.save_items(target, library, self.links.busy.is_some())
            }
            Target::Picture { key, .. } => match Asset::read(key) {
                Some(Asset::File(path)) => {
                    let Some(place) = self.placed(&path) else {
                        return vec![];
                    };
                    let mut items = paths(&place);
                    if place.relative.is_some() {
                        items.push(item("open-file", "Open in file viewer"));
                    }
                    items.extend(self.keep_items(target, place.shown(), true));
                    items
                }
                Some(Asset::Output { .. } | Asset::App { .. }) => {
                    self.keep_items(target, "Image.png", false)
                }
                None => {
                    let mut items = vec![item("copy-url", "Copy URL")];
                    let path = web_path(key);
                    // Only pictures are downloaded from the web.
                    if clips::Kind::named(&path).is_none() {
                        items.extend(self.keep_items(target, &path, false));
                    }
                    items
                }
            },
        }
    }

    /// The ways to take a file off the host. A picture without a known name still is a picture.
    fn keep_items(&self, target: &Target, path: &str, on_host: bool) -> Vec<Item> {
        let library = path::library(path);
        let known = path::previewable(path);
        if on_host && !known {
            return vec![];
        }
        let library = library.or((!known).then_some(Kind::Image));
        let blocked = self.links.busy.is_some() || on_host && !self.reads_files();
        self.save_items(target, library, blocked)
    }

    fn save_items(&self, target: &Target, library: Option<Kind>, blocked: bool) -> Vec<Item> {
        let task = self.links.task(target);
        let item = |id: &str, label: &str| Item {
            id: id.into(),
            label: self.local(label),
            disabled: blocked,
            ..Default::default()
        };
        let busy = |kind| task == Some(Task::Save(kind));
        let save = library.map(|kind| {
            let label = match kind {
                Kind::Image if busy(kind) => "Saving image…",
                Kind::Image => "Save image",
                Kind::Video if busy(kind) => "Saving video…",
                Kind::Video => "Save video",
            };
            item("save-to-library", label)
        });
        let share = match library {
            _ if task == Some(Task::Share) => "Opening share sheet…",
            Some(_) => "Share",
            None => "Save or share",
        };
        save.into_iter().chain([item("save", share)]).collect()
    }

    pub(super) fn hold_link(
        &mut self,
        url: &str,
        row: &SharedString,
        anchor: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if mentions::points_elsewhere(row, url) {
            return false;
        }
        let target = if let Some((environment, id)) = thread_link(url) {
            Target::Thread { environment, id }
        } else if let Some(skill) = self.chip_skill(url) {
            Target::Skill {
                label: skill.title().to_owned(),
                name: skill.name.clone(),
                path: skill.path.clone(),
            }
        } else if context_id(url).is_some() {
            Target::Context {
                row: row.clone(),
                url: url.to_owned(),
            }
        } else if let Some((path, line)) = transcript::linked_file(url) {
            Target::File(path, line)
        } else if self.local_address(url).is_some() {
            Target::Local(url.to_owned())
        } else {
            return false;
        };
        self.hold(target, anchor, window, cx)
    }

    pub(super) fn hold(
        &mut self,
        target: Target,
        anchor: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.link_items(&target).is_empty() {
            return false;
        }
        crate::phone::selection_tick();
        self.open_popup(popup::Kind::Link(target), anchor, window, cx);
        true
    }

    pub(super) fn choose_link(
        &mut self,
        target: Target,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kept = target.clone();
        let row = match &target {
            Target::Picture { row, .. } | Target::Context { row, .. } => row.clone(),
            _ => Default::default(),
        };
        let key = match &target {
            Target::File(path, _) => self.asset_key(path),
            Target::Picture { key, .. } => key.clone(),
            _ => String::new(),
        };
        let place = match (&target, Asset::read(&key)) {
            (Target::File(path, _), _) => self.placed(path),
            (_, Some(Asset::File(path))) => self.placed(&path),
            _ => None,
        };
        let copy = |text: Option<String>, cx: &mut Context<Self>| {
            if let Some(text) = text {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            }
        };
        match (id, target) {
            ("open-thread", Target::Thread { environment, id }) => {
                if !self.open_known_thread(environment.as_deref(), &id, cx)
                    && let Some(link) = self.hosted_link(environment.as_deref(), &id)
                {
                    cx.open_url(&link);
                }
            }
            ("copy-link", Target::Thread { environment, id }) => {
                copy(self.hosted_link(environment.as_deref(), &id), cx);
            }
            ("open-on-device", Target::Local(url)) => {
                if let Some(url) = self.local_address(&url) {
                    self.open_local(url, window, cx);
                }
            }
            ("copy-link", Target::Local(url)) => copy(Some(url), cx),
            (
                "open-skill",
                Target::Skill {
                    path: Some(path), ..
                },
            ) => {
                self.open_file(&path, None, window, cx);
            }
            ("copy-skill", Target::Skill { name, .. }) => copy(Some(format!("${name}")), cx),
            ("copy-block", Target::Code { source, .. }) => copy(Some(source), cx),
            ("copy-block-markdown", Target::Code { language, source }) => {
                copy(Some(fenced(&language, &source)), cx)
            }
            ("copy-prompt-link", Target::Prompt(text)) => copy(prompt::link(&text), cx),
            ("open-context", Target::Context { url, .. }) => {
                self.follow_link(&url, &row, window, cx);
            }
            ("copy-context", Target::Context { url, .. }) => {
                let copied = self
                    .held_record(&row, &url)
                    .is_some_and(|(label, record)| self.copy_context(&label, &record));
                if copied {
                    crate::phone::selection_tick();
                } else {
                    let detail = "Try copying this context again.";
                    self.tell(window.window_handle(), "Could not copy context", detail, cx);
                }
            }
            ("copy-full-path", _) => copy(place.and_then(|place| place.copied()), cx),
            ("copy-relative-path", _) => copy(place.and_then(|place| place.relative), cx),
            ("copy-url", _) => copy(Some(key), cx),
            ("open-file", Target::File(path, line)) => {
                self.open_linked_file(&path, line, &row, window, cx);
            }
            ("open-file", _) => {
                if let Some(Asset::File(path)) = Asset::read(&key) {
                    self.open_file(&path, None, window, cx);
                }
            }
            ("save", _) => self.take(kept, Task::Share, window, cx),
            ("save-to-library", Target::Sent(file)) => {
                let kind = if file.mime.starts_with("video/") {
                    Kind::Video
                } else {
                    Kind::Image
                };
                self.take(kept, Task::Save(kind), window, cx);
            }
            ("save-to-library", _) => {
                let path = place
                    .as_ref()
                    .map_or_else(|| web_path(&key), |place| place.shown().to_owned());
                let kind = path::library(&path).unwrap_or(Kind::Image);
                self.take(kept, Task::Save(kind), window, cx);
            }
            _ => {}
        }
    }

    fn hosted_link(&self, environment: Option<&str>, thread: &str) -> Option<String> {
        let environment = match environment {
            Some(id) => id,
            None => {
                let (env, _) = self.media_scope()?;
                env.info.as_ref()?.environment_id.as_deref()?
            }
        };
        let (environment, thread) = (segment(environment), segment(thread));
        Some(format!(
            "https://app.t3.codes/threads/{environment}/{thread}"
        ))
    }

    fn copy_context(&self, label: &str, record: &serde_json::Value) -> bool {
        let environment = self
            .media_scope()
            .and_then(|(env, _)| env.info.as_ref()?.environment_id.as_deref());
        let text = |key: &str| record.get(key).and_then(|value| value.as_str());
        let (Some(kind), Some(id)) = (text("kind"), text("contextId")) else {
            return false;
        };
        let link = context::link(label, kind, id);
        let records = std::slice::from_ref(record);
        draft::clipboard::copy(&link, environment, records, &[]).is_ok()
    }

    fn asset_key(&self, path: &str) -> String {
        let place = self.placed(path);
        let path = place.as_ref().map_or(path, |place| place.shown());
        Asset::File(path.to_owned()).key()
    }

    /// Shows a picture or video on its own and any other file in the file viewer.
    pub(super) fn open_linked_file(
        &mut self,
        path: &str,
        line: Option<usize>,
        row: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path::library(path).is_some() {
            let key = self.asset_key(path);
            self.open_asset(&key, row, window, cx);
        } else {
            self.open_file(path, line, window, cx);
        }
    }

    pub(super) fn open_asset(
        &mut self,
        key: &str,
        row: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picture = Asset::read(key).is_some_and(|asset| {
            asset.is_file() && path::library(asset.name()) == Some(Kind::Image)
        });
        if picture && self.reads_files() && self.show_gallery(row, key, window, cx) {
            return;
        }
        let target = Target::Picture {
            row: row.clone(),
            key: key.to_owned(),
        };
        self.take(target, Task::Open, window, cx);
    }

    pub(super) fn share_asset(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = Target::Picture {
            row: Default::default(),
            key: key.to_owned(),
        };
        self.take(target, Task::Share, window, cx);
    }

    fn take(&mut self, target: Target, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        if self.links.busy.is_some() {
            return;
        }
        let rx = match &target {
            Target::Sent(file) => self.fetch_file(file),
            Target::File(path, _) => self.remote_file(&self.asset_key(path), false),
            Target::Picture { key, .. } => self.remote_file(key, false),
            Target::Thread { .. }
            | Target::Context { .. }
            | Target::Skill { .. }
            | Target::Code { .. }
            | Target::Local(_)
            | Target::Prompt(_) => None,
        };
        if task == Task::Open {
            self.clips.pause();
        }
        self.links.busy = Some((target.clone(), task));
        cx.notify();
        let lifetime = Rc::downgrade(&self.media.lifetime);
        cx.spawn_in(window, async move |this, cx| {
            let file = match rx {
                Some(rx) => rx.recv().await.ok(),
                None => None,
            };
            let saving = this.update_in(cx, |app, window, cx| {
                app.links.busy = None;
                cx.notify();
                lifetime.upgrade()?;
                let file = match (file, task) {
                    (Some(file), Task::Save(kind)) => {
                        app.links.busy = Some((target.clone(), task));
                        return Some((photos::save(&file, kind), file));
                    }
                    (file, _) => file,
                };
                app.hand_over(file, task, window, cx);
                None
            });
            // The file has to outlive the copy that Photos makes of it.
            let Ok(Some((saved, _file))) = saving else {
                return;
            };
            let failure = match saved.recv().await {
                Ok(failure) => failure,
                Err(_) => Some(String::new()),
            };
            let _ = this.update_in(cx, |app, window, cx| {
                app.links.busy = None;
                cx.notify();
                match failure {
                    None => app.confirm_saved(target, cx),
                    Some(detail) => app.tell_failure(task, &detail, window, cx),
                }
            });
        })
        .detach();
    }

    fn hand_over(
        &mut self,
        file: Option<Picked>,
        task: Task,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = file else {
            let detail = match task {
                Task::Open => "The attachment is unavailable.",
                _ => "The file could not be loaded. Reconnect and try again.",
            };
            self.tell_failure(task, detail, window, cx);
            return;
        };
        let (shown, detail) = if task == Task::Open {
            let failure = self.local("Could not display file preview.");
            let shown = native::preview(window, &file, &failure);
            (shown, "The attachment could not be opened.")
        } else {
            (native::share(window, &file), "")
        };
        if !shown {
            self.tell_failure(task, detail, window, cx);
        }
    }

    fn tell_failure(&self, task: Task, detail: &str, window: &Window, cx: &mut Context<Self>) {
        let title = match task {
            Task::Open => "Could not open attachment",
            Task::Share => "Could not share file",
            Task::Save(Kind::Image) => "Could not save image",
            Task::Save(Kind::Video) => "Could not save video",
        };
        let detail = if detail.is_empty() {
            "Try again."
        } else {
            detail
        };
        self.tell(window.window_handle(), title, detail, cx);
    }

    fn confirm_saved(&mut self, target: Target, cx: &mut Context<Self>) {
        let shown = Rc::new(());
        let current = Rc::downgrade(&shown);
        self.links.saved = Some((target, shown));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |app, cx| {
                if current.upgrade().is_some() {
                    app.links.saved = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The buttons below a video: they save it, share it and offer everything else it can do.
    pub(super) fn media_bar(&self, target: Target, cx: &Context<Self>) -> Option<Div> {
        let p = self.settings.prefs.appearance.palette();
        let items = self.link_items(&target);
        let find = |id: &str| items.iter().find(|item| item.id == id);
        let (save, share) = (find("save-to-library"), find("save"));
        let more = items
            .iter()
            .any(|item| item.id != "save-to-library" && item.id != "save");
        let task = self.links.task(&target);
        let saved = self
            .links
            .saved
            .as_ref()
            .is_some_and(|(kept, _)| *kept == target);
        let press = |id: &'static str| {
            let target = target.clone();
            cx.listener(move |app: &mut Self, _: &gpui::ClickEvent, window, cx| {
                app.choose_link(target.clone(), id, window, cx);
            })
        };
        let button = |id: &'static str, label: String| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .role(gpui::Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
        };
        let pill = |icon: Div, label: String, quiet: bool| {
            div()
                .rounded_full()
                .border_1()
                .border_color(rgb(p.divider))
                .bg(rgb(p.subtle))
                .px(px(10.5))
                .py(px(5.25))
                .flex()
                .items_center()
                .gap(px(5.25))
                .text_size(px(13.))
                .line_height(px(17.))
                .font_weight(crate::MEDIUM)
                .text_color(rgb(if quiet { p.muted } else { p.text }))
                .child(icon)
                .child(label)
        };
        let saving = matches!(task, Some(Task::Save(_)));
        let sharing = task == Some(Task::Share);
        let ink = |item: &Item| if item.disabled { p.muted } else { p.text };
        let first = match (save, share) {
            (Some(item), _) => {
                let (symbol, label) = if saved {
                    ("checkmark", "Saved")
                } else {
                    ("tray.and.arrow.down", "Save")
                };
                let (icon, label) = if saving {
                    let spinner = div().child(self.spinner(14., p.text, cx));
                    (spinner, self.local("Saving…"))
                } else {
                    let icon = crate::icons::feed(symbol, 14., ink(item));
                    (icon, self.local(label))
                };
                let spoken = if saved {
                    self.local("Saved to Photos")
                } else {
                    item.label.clone()
                };
                Some((
                    "save-to-library",
                    spoken,
                    pill(icon, label, item.disabled),
                    item.disabled,
                ))
            }
            (None, Some(item)) => {
                let icon = if sharing {
                    div().child(self.spinner(14., p.text, cx))
                } else {
                    crate::icons::feed("square.and.arrow.up", 14., ink(item))
                };
                let pill = pill(icon, item.label.clone(), item.disabled);
                Some(("save", item.label.clone(), pill, item.disabled))
            }
            (None, None) => None,
        };
        if first.is_none() && !more {
            return None;
        }
        let first = first.map(|(id, label, pill, disabled)| {
            button(id, label)
                .min_h(px(44.))
                .mr(px(3.5))
                .child(pill)
                .when(!disabled, |d| {
                    d.active(|d| d.opacity(0.7)).on_click(press(id))
                })
        });
        let second = share.filter(|_| save.is_some()).map(|item| {
            button("save", item.label.clone())
                .size(px(44.))
                .justify_center()
                .child(if sharing {
                    div().child(self.spinner(16., p.muted, cx))
                } else {
                    let ink = if item.disabled { p.tertiary } else { p.muted };
                    crate::icons::feed("square.and.arrow.up", 16., ink)
                })
                .when(!item.disabled, |d| {
                    d.active(|d| d.opacity(0.6)).on_click(press("save"))
                })
        });
        let more = more.then(|| {
            self.opens_popup(
                button("media-actions", self.local("Media actions"))
                    .size(px(44.))
                    .justify_center()
                    .active(|d| d.opacity(0.6))
                    .child(crate::icons::feed("ellipsis", 16., p.muted)),
                popup::Kind::Link(target.clone()),
                false,
                cx,
            )
        });
        Some(
            div()
                .mt(px(3.5))
                .w_full()
                .max_w(px(480.))
                .flex()
                .items_center()
                .children(first)
                .children(second)
                .children(more),
        )
    }

    pub(super) fn saved_toast(&self) -> Option<Div> {
        self.links.saved.as_ref()?;
        if !matches!(self.screen, Screen::Thread { .. }) {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        Some(
            div()
                .absolute()
                .top(px(conversation::HEADER + 8.))
                .left(px(12.))
                .right(px(12.))
                .p(px(7.))
                .flex()
                .items_center()
                .gap(px(10.5))
                .rounded(px(28.))
                .bg(rgb(if p.light { 0xffffff } else { 0x292929 }))
                .shadow(vec![gpui::BoxShadow {
                    color: appearance::tint(0, if p.light { 0.08 } else { 0.22 }).into(),
                    offset: gpui::point(px(0.), px(0.)),
                    blur_radius: px(8.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .child(crate::icons::feed("checkmark.circle", 20., p.tertiary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(p.text))
                        .child(self.local("Saved to Photos")),
                ),
        )
    }
}

/// Hands a file to the share sheet, and tells whether there is one.
pub(super) fn share_file(window: &Window, file: &Picked) -> bool {
    native::share(window, file)
}

/// Runs `action` when a finger rests on `body`, ahead of what holding the row around it does.
/// The row still answers when `action` returns false.
pub(super) fn on_hold_first(
    body: Div,
    action: impl Fn(Bounds<Pixels>, &mut Window, &mut gpui::App) -> bool + 'static,
) -> Div {
    body.relative().child(
        gpui::canvas(
            |bounds, window, _| window.insert_hitbox(bounds, Default::default()),
            move |bounds, hit, window, _| {
                window.on_mouse_event(move |event: &gpui::LongPressEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture
                        && event.phase == gpui::TouchPhase::Started
                        && hit.is_hovered_at(event.start_position, window)
                        && action(bounds, window, cx)
                    {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                })
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}
