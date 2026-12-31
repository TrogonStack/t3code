//! Attachments and archive entries: files of a page that are not read from the workspace.
use super::archive::{self, Archive, Entry};
use super::preview::{File, Kind, Look, Want};
use super::viewer::{Part, Viewer};
use super::*;
use crate::net::fetch::{self, From, Step};
use gpui::Task;
use message_files::readable_size;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Longer text shows only its start.
const TEXT: u64 = 1024 * 1024;

const OFFLINE: &str = "Reconnect to this environment and try again.";
const GONE: &str = "The attachment is unavailable.";
const UNREADABLE: &str = "Could not read this file.";

#[derive(Clone)]
pub(in crate::app) enum Attachment {
    /// On the machine of its thread.
    Sent(crate::net::transcript::File),
    /// On this phone, maybe still a part of the draft.
    Here { file: File, draft: bool },
}

impl Attachment {
    pub(super) fn name(&self) -> &str {
        match self {
            Self::Sent(file) => &file.name,
            Self::Here { file, .. } => &file.name,
        }
    }

    pub(super) fn mime(&self) -> &str {
        match self {
            Self::Sent(file) => &file.mime,
            Self::Here { file, .. } => &file.mime,
        }
    }

    pub(super) fn size(&self) -> u64 {
        match self {
            Self::Sent(file) => file.size,
            Self::Here { file, .. } => file.size,
        }
    }

    /// The file itself when it can still leave the draft.
    pub(super) fn draft(&self) -> Option<&File> {
        match self {
            Self::Here { file, draft: true } => Some(file),
            _ => None,
        }
    }

    pub(super) fn is_zip(&self) -> bool {
        let mime = self.mime().split(';').next().unwrap_or_default().trim();
        matches!(
            mime.to_ascii_lowercase().as_str(),
            "application/zip" | "application/x-zip-compressed"
        ) || self.name().to_lowercase().ends_with(".zip")
    }
}

#[derive(Clone)]
pub(super) enum Origin {
    Attachment(Attachment),
    Entry {
        archive: Arc<Archive>,
        entry: Entry,
        /// The name of the archive.
        inside: String,
    },
}

impl Origin {
    fn name(&self) -> &str {
        match self {
            Self::Attachment(attachment) => attachment.name(),
            Self::Entry { entry, .. } => name(&entry.path),
        }
    }

    fn too_big(&self) -> bool {
        matches!(self, Self::Entry { entry, .. } if entry.size > archive::PREVIEW)
    }

    fn kind(&self) -> Kind {
        match self {
            Self::Attachment(attachment) => {
                let kind = Kind::held(attachment.name(), attachment.mime());
                match (attachment, kind) {
                    (Attachment::Here { .. }, Kind::Epub) => Kind::Other,
                    (_, kind) => kind,
                }
            }
            Self::Entry { .. } if self.too_big() => Kind::Other,
            Self::Entry { entry, .. } => {
                match Kind::held(&entry.path, crate::net::inspect::mime(&entry.path)) {
                    Kind::Html => Kind::Text,
                    Kind::Epub => Kind::Other,
                    kind => kind,
                }
            }
        }
    }
}

/// How far the system's viewer is with a file that only it can show.
enum Quick {
    Waiting,
    Open(#[allow(dead_code, reason = "dropping it stops the wait")] Task<()>),
    Closed,
    Failed,
}

pub(super) struct Held {
    pub(super) origin: Origin,
    quick: Quick,
    problem: Option<String>,
    /// The connection that the last read went over.
    epoch: Option<u64>,
    alias: Option<Alias>,
    tasks: Vec<Task<()>>,
}

impl Held {
    pub(super) fn is_entry(&self) -> bool {
        matches!(self.origin, Origin::Entry { .. })
    }
}

/// A second name for a file on the phone, because players and web views tell a format by its
/// extension.
struct Alias(PathBuf);

impl Alias {
    fn new(file: &Path, name: &str, kind: Kind) -> Option<Self> {
        let given = name
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_lowercase())
            .filter(|extension| {
                (1..=8).contains(&extension.len())
                    && extension.bytes().all(|b| b.is_ascii_alphanumeric())
            });
        let extension = match kind {
            Kind::Html => "html".into(),
            _ => given.unwrap_or_else(|| "m4a".into()),
        };
        let path =
            std::env::temp_dir().join(format!("{}.{extension}", crate::compose::new_id().ok()?));
        std::fs::hard_link(file, &path).ok()?;
        Some(Self(path))
    }
}

impl Drop for Alias {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

enum Loaded {
    Text(Arc<str>, bool),
    NotText,
    Link(reqwest::Url),
    File,
}

struct Got {
    /// The whole file, when it came to the phone.
    file: Option<File>,
    alias: Option<Alias>,
    loaded: Loaded,
}

/// The file of a download, or its address when only that was asked for.
async fn arrive(steps: async_channel::Receiver<Step>) -> Option<Step> {
    while let Ok(step) = steps.recv().await {
        if matches!(step, Step::Done(_) | Step::Address(_)) {
            return Some(step);
        }
    }
    None
}

fn read_text(file: &Path) -> std::io::Result<Loaded> {
    let mut bytes = vec![];
    std::fs::File::open(file)?
        .take(TEXT + 1)
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() as u64 > TEXT;
    bytes.truncate(TEXT as usize);
    Ok(match archive::decode(&bytes, truncated) {
        Some(text) => Loaded::Text(text.into(), truncated),
        None => Loaded::NotText,
    })
}

async fn load(
    origin: Origin,
    (part, kind): (Part, Kind),
    here: Option<File>,
    steps: Option<async_channel::Receiver<Step>>,
) -> Result<Got, &'static str> {
    let mut whole = true;
    let file = match (here, &origin) {
        (Some(file), _) => file,
        (None, Origin::Entry { archive, entry, .. }) => match archive.unpack(entry) {
            Ok(file) => Arc::new(file),
            Err(archive::Fault::Broken(Some(problem))) => return Err(problem),
            Err(_) => return Err(UNREADABLE),
        },
        (None, Origin::Attachment(_)) => match arrive(steps.ok_or(OFFLINE)?).await {
            Some(Step::Done(file)) => {
                whole = !matches!(part, Part::Text);
                Arc::new(file)
            }
            Some(Step::Address(url)) => {
                return Ok(Got {
                    file: None,
                    alias: None,
                    loaded: Loaded::Link(url),
                });
            }
            _ => return Err(GONE),
        },
    };
    let mut alias = None;
    let loaded = match part {
        Part::Text => read_text(&file.path).map_err(|_| match origin {
            Origin::Attachment(Attachment::Here { .. }) => "The local file is unavailable.",
            _ => UNREADABLE,
        })?,
        Part::Link => {
            let link = Alias::new(&file.path, origin.name(), kind).ok_or(UNREADABLE)?;
            let url = reqwest::Url::from_file_path(&link.0).map_err(|()| UNREADABLE)?;
            alias = Some(link);
            Loaded::Link(url)
        }
        _ => Loaded::File,
    };
    Ok(Got {
        file: whole.then_some(file),
        alias,
        loaded,
    })
}

impl Viewer {
    pub(super) fn held(origin: Origin) -> Self {
        let kind = origin.kind();
        let picked = match &origin {
            Origin::Attachment(Attachment::Here { file, .. }) => Some(file.clone()),
            _ => None,
        };
        let mut viewer = Self::of_kind(origin.name().to_owned(), kind, None, true, false);
        viewer.preview = kind != Kind::Text;
        viewer.picked = picked;
        if kind == Kind::Other && !origin.too_big() {
            viewer.want_file();
        }
        viewer.held = Some(Box::new(Held {
            origin,
            quick: Quick::Waiting,
            problem: None,
            epoch: None,
            alias: None,
            tasks: vec![],
        }));
        viewer
    }

    /// Starts over with the same file.
    pub(super) fn hold_again(&mut self) {
        if let Some(held) = self.held.take() {
            let preview = self.preview;
            *self = Self::held(held.origin);
            self.preview = preview;
        }
    }

    pub(super) fn attachment(&self) -> Option<&Attachment> {
        match &self.held.as_ref()?.origin {
            Origin::Attachment(attachment) => Some(attachment),
            Origin::Entry { .. } => None,
        }
    }

    /// Something of the file still has to be loaded.
    pub(super) fn held_waits(&self) -> bool {
        self.held.is_some() && self.next().is_some()
    }

    /// The system's viewer has to open.
    pub(super) fn quick_waits(&self) -> bool {
        self.kind == Kind::Other
            && self.picked.is_some()
            && matches!(&self.held, Some(held) if matches!(held.quick, Quick::Waiting) && !held.origin.too_big())
    }

    /// The file failed to load over a connection that a new one replaced.
    pub(super) fn held_may_retry(&self, epoch: Option<u64>) -> bool {
        matches!(&self.held, Some(held) if held.problem.is_some()
            && epoch.is_some()
            && epoch != held.epoch
            && matches!(held.origin, Origin::Attachment(Attachment::Sent(_))))
    }
}

/// Marks the pages and requests that the workspace never answers.
pub(super) fn next_key() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1 << 63);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl App {
    /// The connection that attachments load over.
    pub(super) fn held_epoch(&self) -> Option<u64> {
        self.media_epoch().map(|(_, epoch)| epoch)
    }

    pub(super) fn fetch_attachment(
        &self,
        file: &crate::net::transcript::File,
        want: fetch::Want,
    ) -> Option<async_channel::Receiver<Step>> {
        let from = From::Attachment(file.id.clone());
        self.fetch(from, &file.name, &file.mime, want)
    }

    pub(super) fn fetch(
        &self,
        from: From,
        name: &str,
        mime: &str,
        want: fetch::Want,
    ) -> Option<async_channel::Receiver<Step>> {
        let (owner, epoch) = self.media_epoch()?;
        let (reply, steps) = async_channel::bounded(4);
        let request = fetch::Request {
            epoch,
            from,
            name: name.to_owned(),
            mime: mime.to_owned(),
            want,
            reply,
        };
        self.commands
            .try_send((owner, Command::Fetch(Box::new(request))))
            .ok()?;
        Some(steps)
    }

    /// Loads what the page of an attachment or archive entry still misses.
    pub(super) fn read_held(&mut self, index: usize, cx: &mut Context<Self>) {
        let epoch = self.held_epoch();
        while let Some(Page::File(viewer)) = self.files.stack.get(index)
            && let Some(held) = &viewer.held
            && let Some((part, _)) = viewer.next()
        {
            let (origin, kind, here) = (held.origin.clone(), viewer.kind, viewer.picked.clone());
            let steps = match (&here, &origin) {
                (None, Origin::Attachment(Attachment::Sent(file))) => {
                    let want = match (part, kind) {
                        (Part::Text, _) => fetch::Want::Head(TEXT + 1),
                        (Part::Link, Kind::Audio | Kind::Epub) => fetch::Want::Address,
                        _ => fetch::Want::Whole(None),
                    };
                    self.fetch_attachment(file, want)
                }
                _ => None,
            };
            let key = next_key();
            let work = cx.background_spawn(load(origin, (part, kind), here, steps));
            let task = cx.spawn(async move |app, cx| {
                let got = work.await;
                app.update(cx, |app, cx| app.held_loaded(key, got, cx)).ok();
            });
            let Some(Page::File(viewer)) = self.files.stack.get_mut(index) else {
                return;
            };
            viewer.sent(part, key);
            if let Some(held) = &mut viewer.held {
                held.epoch = epoch;
                held.tasks.push(task);
            }
        }
    }

    /// Shows an attachment on a page of its own.
    pub(in crate::app) fn open_attachment(
        &mut self,
        attachment: Attachment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = if attachment.is_zip() {
            self.new_zip(zip::Origin::Attachment(attachment), window, cx)
        } else {
            Page::File(Box::new(Viewer::held(Origin::Attachment(attachment))))
        };
        self.push_files(page, window, cx);
    }

    pub(super) fn retry_held(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(Page::File(viewer)) = self.files.stack.get_mut(index) {
            viewer.hold_again();
            cx.notify();
        }
    }

    fn held_loaded(&mut self, key: u64, got: Result<Got, &'static str>, cx: &mut Context<Self>) {
        let found = self
            .files
            .stack
            .iter()
            .position(|page| matches!(page, Page::File(viewer) if viewer.waits_for(key)));
        let Some(index) = found else {
            return;
        };
        let problem = got.as_ref().err().map(|problem| self.local(problem));
        let Some(Page::File(viewer)) = self.files.stack.get_mut(index) else {
            return;
        };
        let part = viewer.part(key);
        let Some(held) = &mut viewer.held else {
            return;
        };
        let reply = match got {
            Ok(got) => {
                if viewer.picked.is_none() {
                    viewer.picked = got.file;
                }
                if got.alias.is_some() {
                    held.alias = got.alias;
                }
                match got.loaded {
                    Loaded::Text(text, truncated) => Ok(Data::Contents {
                        text,
                        truncated,
                        size: held.origin.size(),
                    }),
                    Loaded::Link(url) => Ok(Data::Asset(url)),
                    loaded => {
                        viewer.settled(key);
                        if matches!(loaded, Loaded::NotText) {
                            viewer.kind = Kind::Other;
                            viewer.want_file();
                        }
                        Err(String::new())
                    }
                }
            }
            Err(_) => {
                if !matches!(part, Some(Part::File)) || viewer.kind == Kind::Other {
                    held.problem.clone_from(&problem);
                }
                Err(problem.unwrap_or_default())
            }
        };
        self.receive_viewer(index, key, reply, cx);
    }

    pub(super) fn open_quick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Page::File(viewer)) = self.files.stack.get(index) else {
            return;
        };
        let Some(file) = viewer.picked.clone().filter(|_| viewer.quick_waits()) else {
            return;
        };
        let (sender, closed) = async_channel::bounded(1);
        let failure = self.local("Preview unavailable");
        let shown = draft::attachments::media::preview(window, &file, &failure, Some(sender));
        let quick = if shown {
            let entry = viewer.attachment().is_none();
            Quick::Open(cx.spawn_in(window, async move |app, cx| {
                closed.recv().await.ok();
                app.update_in(cx, |app, window, cx| {
                    let same = |page: &Page| matches!(page, Page::File(viewer) if viewer.picked.as_ref().is_some_and(|open| Arc::ptr_eq(open, &file)));
                    let Some(index) = app.files.stack.iter().position(same) else {
                        return;
                    };
                    if !entry && index + 1 == app.files.stack.len() {
                        app.pop_files(window, cx);
                    } else if let Some(Page::File(viewer)) = app.files.stack.get_mut(index)
                        && let Some(held) = &mut viewer.held
                    {
                        held.quick = Quick::Closed;
                        cx.notify();
                    }
                })
                .ok();
            }))
        } else {
            Quick::Failed
        };
        if let Some(Page::File(viewer)) = self.files.stack.get_mut(index)
            && let Some(held) = &mut viewer.held
        {
            held.quick = quick;
        }
        cx.notify();
    }

    pub(super) fn attachment_note(&self, attachment: &Attachment) -> String {
        let kind = self.local(match attachment.draft() {
            Some(_) => "Draft attachment",
            None => "Attachment",
        });
        match attachment.size() {
            0 => kind,
            size => format!("{kind} · {}", readable_size(size)),
        }
    }

    pub(super) fn held_heading(&self, held: &Held) -> (String, String) {
        match &held.origin {
            Origin::Attachment(attachment) => {
                let spoken = voice(attachment.name(), attachment.mime(), attachment.size());
                let title = if spoken {
                    self.local("Audio")
                } else {
                    attachment.name().to_owned()
                };
                (title, self.attachment_note(attachment))
            }
            Origin::Entry { entry, inside, .. } => {
                let folders = parent(&entry.path)
                    .split('/')
                    .filter(|part| !part.is_empty());
                let place: Vec<_> = std::iter::once(inside.as_str()).chain(folders).collect();
                (
                    name(&entry.path).to_owned(),
                    format!("{} · {}", place.join(" / "), readable_size(entry.size)),
                )
            }
        }
    }

    pub(super) fn held_items(&self, viewer: &Viewer, held: &Held) -> Vec<popup::Item> {
        let entry = held.is_entry();
        let job = viewer.job.as_ref().map(|job| job.want);
        let item = |id: &str, label: &str, icon| popup::Item {
            icon: Some(icon),
            disabled: job.is_some() && matches!(id, "file-share" | "file-open" | "file-attach"),
            ..popup::Item::choice(id, self.local(label), false)
        };
        let mut items = vec![];
        let switches = viewer.kind.switches();
        if entry {
            if switches {
                items.push(if viewer.preview {
                    item("file-source", "Show source", "doc.text")
                } else {
                    item("file-preview", "Show preview", "eye")
                });
            }
            if self.takes_files() {
                items.push(item("file-attach", "Add to chat", "plus.bubble"));
            }
            items.push(item("file-share", "Save file", "square.and.arrow.up"));
            return items;
        }
        if switches {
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
        if let Some(truncated) = viewer.has_text() {
            if !viewer.preview {
                items.push(item(
                    "file-wrap",
                    if self.settings.prefs.appearance.wrap_code() {
                        "Disable word wrap"
                    } else {
                        "Enable word wrap"
                    },
                    "text.alignleft",
                ));
            }
            let label = if truncated {
                "Copy preview"
            } else {
                "Copy contents"
            };
            items.push(item("file-copy", label, "doc.on.doc"));
        }
        let label = match job {
            Some(Want::Share) => "Opening share sheet…",
            _ => "Save or share",
        };
        items.push(item("file-share", label, "square.and.arrow.up"));
        items.push(item(
            "file-open",
            "Open in file viewer",
            "arrow.up.left.and.arrow.down.right",
        ));
        if viewer
            .attachment()
            .is_some_and(|file| file.draft().is_some())
        {
            items.push(self.remove_item());
        }
        items
    }

    pub(super) fn remove_item(&self) -> popup::Item {
        popup::Item {
            icon: Some("trash"),
            danger: true,
            ..popup::Item::choice("file-remove", self.local("Remove from draft"), false)
        }
    }

    /// Takes the file of the page on top out of the draft and leaves the page.
    pub(super) fn remove_held(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let attachment = match self.files.stack.last() {
            Some(Page::File(viewer)) => viewer.attachment(),
            Some(Page::Zip(zip)) => zip.attachment(),
            _ => None,
        };
        let Some(file) = attachment.and_then(Attachment::draft).cloned() else {
            return;
        };
        self.remove_attachment(&file, window, cx);
        self.pop_files(window, cx);
    }

    /// What a page shows in place of the file. None when the file itself is on screen.
    pub(super) fn held_view(&self, viewer: &Viewer, cx: &Context<Self>) -> Option<AnyElement> {
        let held = viewer.held.as_ref()?;
        let retry = || {
            self.file_button("file-retry", "Try again", Look::Primary)
                .on_click(cx.listener(|app, _, _, cx| app.retry_preview(cx)))
        };
        let act = |id, label, want| {
            self.file_button(id, label, Look::Primary)
                .on_click(cx.listener(move |app, _, _, cx| app.start_file_job(want, cx)))
        };
        let body = match &held.origin {
            origin if origin.too_big() => self.plain_state(
                "Too big to preview",
                self.local("Previews stop at {size}. Save the file to open it in another app.")
                    .replace("{size}", &readable_size(archive::PREVIEW)),
                vec![act("file-save-entry", "Save file", Want::Share)],
            ),
            Origin::Entry { entry, .. } => {
                let closed = self
                    .local("Open it in the file viewer, save it, or add it to chat.");
                let open = act("file-open-entry", "Open in file viewer", Want::Open);
                match (&held.problem, &held.quick) {
                    (Some(problem), _) => self.plain_state(
                        "Couldn't read this file",
                        problem.clone(),
                        vec![act("file-save-entry", "Save file", Want::Share)],
                    ),
                    _ if viewer.kind != Kind::Other => return None,
                    (None, Quick::Closed) => {
                        self.card_state(name(&entry.path).to_owned(), closed, open)
                    }
                    (None, Quick::Failed) => self.card_state(
                        self.local("No preview for this file"),
                        self.local("No app on this device can show this format. Save or share it to open it elsewhere."),
                        open,
                    ),
                    _ => return Some(self.file_loading("Opening in file viewer...", cx)),
                }
            }
            Origin::Attachment(_) => match (&held.problem, &held.quick) {
                (Some(problem), _) => {
                    self.card_state(self.local("File unavailable"), problem.clone(), retry())
                }
                _ if viewer.kind != Kind::Other => return None,
                (None, Quick::Failed | Quick::Closed) => self.card_state(
                    self.local("No preview for this file"),
                    self.local("No app on this device can show this format. Save or share it to open it elsewhere."),
                    retry(),
                ),
                _ => return Some(self.file_loading("Opening in file viewer...", cx)),
            },
        };
        Some(body.into_any_element())
    }

    pub(super) fn card_state(&self, title: String, detail: String, button: Stateful<Div>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .px(px(21.))
            .child(
                div()
                    .rounded(px(22.))
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.card))
                    .p(px(17.5))
                    .flex()
                    .flex_col()
                    .child(
                        text(18., 23., p.text)
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(text(14., 21., p.muted).mt(px(7.)).child(detail))
                    .child(div().mt(px(14.)).flex().child(button)),
            )
    }

    pub(super) fn plain_state(
        &self,
        title: &str,
        detail: String,
        buttons: Vec<Stateful<Div>>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(28.))
            .child(
                text(18., 23., p.text)
                    .text_center()
                    .font_weight(FontWeight::BOLD)
                    .child(self.local(title)),
            )
            .child(
                text(14., 21., p.muted)
                    .mt(px(7.))
                    .text_center()
                    .child(detail),
            )
            .when(!buttons.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(17.5))
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(px(10.5))
                        .children(buttons),
                )
            })
    }
}

impl Origin {
    fn size(&self) -> u64 {
        match self {
            Self::Attachment(attachment) => attachment.size(),
            Self::Entry { entry, .. } => entry.size,
        }
    }
}

/// A message that was recorded in the app, by the names that recordings get.
fn voice(name: &str, mime: &str, size: u64) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let counts = |text: &str| digits(text) && !text.starts_with('0');
    let stamp = |text: &str| text.len() == 13 && digits(text);
    if let Some(name) = name.strip_suffix(".m4a") {
        return size > 0
            && matches!(mime, "" | "audio/mp4")
            && name
                .strip_prefix("recording-")
                .and_then(|rest| rest.strip_suffix("ms")?.split_once('-'))
                .is_some_and(|(at, length)| stamp(at) && counts(length) && length.len() <= 9);
    }
    let named = name.strip_suffix(".wav").is_some_and(|name| {
        name == "Voice"
            || name.strip_prefix("Voice ").is_some_and(counts)
            || name.strip_prefix("recording-").is_some_and(stamp)
    });
    named && matches!(mime, "" | "audio/wav") && size > 44 && size.is_multiple_of(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recordings_are_told_by_the_names_the_apps_give_them() {
        for name in ["Voice.wav", "Voice 2.wav", "recording-1712345678901.wav"] {
            assert!(voice(name, "audio/wav", 3244), "{name}");
        }
        assert!(voice("recording-1712345678901-5400ms.m4a", "audio/mp4", 9));
        assert!(!voice("recording-1712345678901-0ms.m4a", "audio/mp4", 9));
        assert!(!voice("Voice over.wav", "audio/wav", 3244));
        assert!(!voice("Voice.wav", "audio/mpeg", 3244));
    }
}
