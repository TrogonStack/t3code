//! What a file can show besides its text, and the actions on the file itself.
use super::bridge::{self, Event, Listener};
use super::page::Web;
use super::picture::Photo;
use super::player::{Audio, Video};
use super::viewer::Viewer;
use super::*;
use crate::net::uploads::Picked;
use gpui::Pixels;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    Markdown,
    Table,
    Html,
    Pdf,
    Image,
    Drawing,
    Video,
    Audio,
    Epub,
    Zip,
    /// Only the system's viewer may be able to show it.
    Other,
}

fn extension(path: &str) -> String {
    path.rsplit_once('.')
        .map(|(_, extension)| extension.to_lowercase())
        .unwrap_or_default()
}

impl Kind {
    pub(super) fn of(path: &str) -> Self {
        match extension(path).as_str() {
            "md" | "mdx" | "markdown" | "mdown" | "mkd" => Self::Markdown,
            "csv" | "tsv" => Self::Table,
            "html" | "htm" => Self::Html,
            "pdf" => Self::Pdf,
            "svg" => Self::Drawing,
            "avif" | "bmp" | "gif" | "ico" | "heic" | "heif" | "jfif" | "jpeg" | "jpg" | "png"
            | "tif" | "tiff" | "webp" => Self::Image,
            "avi" | "m4v" | "mkv" | "mov" | "mp4" | "ogv" | "webm" => Self::Video,
            "mp3" | "wav" | "ogg" | "oga" | "flac" | "aac" | "m4a" | "opus" | "aiff" | "weba" => {
                Self::Audio
            }
            "epub" => Self::Epub,
            "zip" => Self::Zip,
            _ => Self::Text,
        }
    }

    /// The kind of a file that names its own type, like an attachment.
    pub(super) fn held(path: &str, mime: &str) -> Self {
        let mime = mime.split(';').next().unwrap_or_default().trim();
        let mime = mime.to_ascii_lowercase();
        let extension = extension(path);
        let generic = matches!(
            mime.as_str(),
            "" | "application/octet-stream"
                | "binary/octet-stream"
                | "application/unknown"
                | "video/mp2t"
                | "video/vnd.dlna.mpeg-tts"
                | "text/plain"
        );
        let unsupported = match mime.as_str() {
            "application/rtf"
            | "application/font-woff"
            | "application/vnd.sqlite3"
            | "application/x-sqlite3"
            | "application/x-sqlite"
            | "application/zip"
            | "application/x-zip-compressed"
            | "application/java-archive"
            | "application/x-java-archive"
            | "application/x-tar"
            | "application/gzip"
            | "application/x-gzip"
            | "application/x-compressed-tar"
            | "application/x-apple-diskimage" => true,
            mime if mime.starts_with("font/")
                || mime.starts_with("application/vnd.openxmlformats-officedocument.")
                || mime.starts_with("application/vnd.oasis.opendocument.") =>
            {
                true
            }
            _ => {
                generic
                    && matches!(
                        extension.as_str(),
                        "docx"
                            | "xlsx"
                            | "pptx"
                            | "odt"
                            | "ods"
                            | "odp"
                            | "rtf"
                            | "zip"
                            | "jar"
                            | "tar"
                            | "gz"
                            | "tgz"
                            | "dmg"
                            | "sqlite"
                            | "sqlite3"
                            | "db"
                            | "ttf"
                            | "otf"
                            | "woff"
                            | "woff2"
                    )
            }
        };
        if unsupported {
            return Self::Other;
        }
        match mime.as_str() {
            "application/pdf" => Self::Other,
            "application/epub+zip" => Self::Epub,
            "text/html" => Self::Html,
            "text/markdown" | "text/x-markdown" => Self::Markdown,
            "application/x-genesis-32x-rom" if extension == "mdx" => Self::Markdown,
            "text/csv" | "text/tab-separated-values" => Self::Table,
            "audio/x-mod" if name(path) == "go.mod" => Self::Text,
            "audio/x-scpls" => Self::Text,
            _ if generic => match Self::of(path) {
                Self::Pdf | Self::Image | Self::Drawing | Self::Video => Self::Other,
                kind => kind,
            },
            mime if mime.starts_with("image/") || mime.starts_with("video/") => Self::Other,
            mime if mime.starts_with("audio/") => Self::Audio,
            _ if extension == "epub" => Self::Epub,
            _ => Self::Text,
        }
    }

    /// Has both a preview and source to switch between.
    pub(super) fn switches(self) -> bool {
        matches!(self, Self::Markdown | Self::Table | Self::Html | Self::Pdf)
    }

    pub(super) fn starts_shown(self, line: Option<usize>) -> bool {
        match self {
            Self::Text | Self::Markdown | Self::Zip => false,
            Self::Table => line.is_none(),
            _ => true,
        }
    }

    pub(super) fn reads_text(self, preview: bool) -> bool {
        match self {
            Self::Text | Self::Markdown | Self::Table => true,
            Self::Html | Self::Pdf => !preview,
            _ => false,
        }
    }

    /// Shown by a native view that loads the file from its address.
    pub(super) fn streams(self) -> bool {
        matches!(
            self,
            Self::Html | Self::Pdf | Self::Drawing | Self::Video | Self::Audio | Self::Epub
        )
    }

    pub(super) fn media(self) -> bool {
        matches!(self, Self::Image | Self::Drawing | Self::Video)
    }
}

/// The photo library takes only these.
fn for_photos(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "heif" | "mp4" | "mov" | "m4v"
    )
}

pub(super) enum Shown {
    Page(Web),
    Video(Video),
    Audio(Audio),
    Photo(Photo),
}

impl Shown {
    fn id(&self) -> u64 {
        match self {
            Self::Page(page) => page.view.id,
            Self::Video(video) => video.view.id,
            Self::Audio(audio) => audio.sound.0.id,
            Self::Photo(photo) => photo.view.id,
        }
    }

    fn receive(&mut self, event: Event) {
        match self {
            Self::Page(page) => page.receive(event),
            Self::Video(video) => video.receive(event),
            Self::Audio(audio) => audio.receive(event),
            Self::Photo(photo) => photo.receive(event),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Want {
    Save,
    Share,
    Open,
    /// Adds the file to the message being written.
    Attach,
}

/// Something to do with the whole file once it is on the phone.
pub(super) struct Job {
    pub(super) want: Want,
    listener: Listener,
    /// The file being saved, kept until the photo library has it.
    saving: Option<File>,
}

impl App {
    /// Starts the preview of a file whose address or contents just became known.
    pub(super) fn show_preview(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Page::File(viewer)) = self.files.stack.get_mut(index) else {
            return;
        };
        if !viewer.preview || viewer.shown.is_some() {
            return;
        }
        let kind = viewer.kind;
        viewer.shown = match (&viewer.address(), &viewer.picked) {
            (_, Some(file)) if kind == Kind::Image => {
                Some(Shown::Photo(Photo::new(file.clone(), cx)))
            }
            (Some(url), _) => match kind {
                Kind::Html | Kind::Pdf | Kind::Drawing => Web::new(url, kind, cx).map(Shown::Page),
                Kind::Epub => {
                    let url = page::book(url, name(&viewer.path));
                    Web::new(&url, kind, cx).map(Shown::Page)
                }
                Kind::Video => Video::new(url, cx).map(Shown::Video),
                Kind::Audio => Audio::new(url, cx).map(Shown::Audio),
                _ => None,
            },
            _ => None,
        };
        cx.notify();
    }

    pub(super) fn file_event(&mut self, id: u64, event: Event, cx: &mut Context<Self>) {
        cx.notify();
        if let Event::Saved(result) = event {
            let viewer = self
                .files
                .viewers()
                .find(|viewer| matches!(&viewer.job, Some(job) if job.listener.id == id));
            if let Some(viewer) = viewer {
                viewer.job = None;
                match result {
                    Ok(()) => self.file_saved(id, cx),
                    Err(problem) => self.file_job_failed(Want::Save, &problem, cx),
                }
            }
            return;
        }
        let shown = self
            .files
            .viewers()
            .filter_map(|viewer| viewer.shown.as_mut())
            .find(|shown| shown.id() == id);
        if let Some(shown) = shown {
            shown.receive(event);
        }
    }

    fn file_saved(&mut self, id: u64, cx: &mut Context<Self>) {
        crate::phone::outcome(true);
        let Some(viewer) = self.files.viewer() else {
            return;
        };
        let clear = cx.spawn(async move |app, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            app.update(cx, |app, cx| {
                for viewer in app.files.viewers() {
                    if matches!(&viewer.saved, Some((saved, _)) if *saved == id) {
                        viewer.saved = None;
                    }
                }
                cx.notify();
            })
            .ok();
        });
        viewer.saved = Some((id, clear));
    }

    pub(super) fn file_job_failed(&mut self, want: Want, problem: &str, cx: &mut Context<Self>) {
        let viewer = self.files.viewer();
        let kind = viewer.as_ref().map(|viewer| viewer.kind);
        let held = viewer.and_then(|viewer| Some(viewer.held.as_ref()?.is_entry()));
        let title = match (want, kind) {
            (Want::Open, _) if held.is_some() => "Could not open document",
            (Want::Attach, _) => "Could not add file to chat",
            (_, _) if held == Some(true) => "Could not save file",
            (Want::Save, Some(Kind::Video)) => "Could not save video",
            (Want::Save, _) => "Could not save image",
            _ => "Could not share file",
        };
        let message = match problem {
            "" if held.is_some() => self.local("Please try again."),
            "" => self.local("Try again."),
            "denied" => self.local("Allow T3 Code to add photos in Settings."),
            problem => problem.to_owned(),
        };
        self.report(self.local(title), message, cx);
    }

    /// Saves, shares or opens the file, after it is downloaded if it still has to be.
    pub(super) fn start_file_job(&mut self, want: Want, cx: &mut Context<Self>) {
        let Some(viewer) = self.files.viewer() else {
            return;
        };
        if viewer.job.is_some() {
            return;
        }
        viewer.job = Some(Job {
            want,
            listener: Listener::new(cx),
            saving: None,
        });
        viewer.want_file();
        self.sync_files();
        let index = self.files.stack.len() - 1;
        self.save_file(index);
        cx.notify();
    }

    pub(super) fn save_file(&mut self, index: usize) {
        if let Some(Page::File(viewer)) = self.files.stack.get_mut(index)
            && let (Some(job), Some(file)) = (&mut viewer.job, &viewer.picked)
            && job.want == Want::Save
            && job.saving.is_none()
        {
            job.saving = Some(file.clone());
            bridge::save(job.listener.id, file, viewer.kind == Kind::Video);
        }
    }

    /// Shares or opens the file of a page that waited for its download.
    pub(super) fn hand_over_file(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Page::File(viewer)) = self.files.stack.get_mut(index) else {
            return;
        };
        let Some(file) = viewer.picked.clone().filter(|_| viewer.hands_over()) else {
            return;
        };
        let held = viewer.held.is_some();
        let Some(job) = viewer.job.take() else {
            return;
        };
        let failure = self.local("Preview unavailable");
        let shown = match job.want {
            Want::Attach => {
                if let Err(problem) = self.attach_copy(&file, window, cx) {
                    self.file_job_failed(job.want, &self.local(problem), cx);
                }
                cx.notify();
                return;
            }
            Want::Open => {
                let closed = held.then(|| async_channel::bounded(1).0);
                draft::attachments::media::preview(window, &file, &failure, closed)
            }
            _ => draft::attachments::media::share(window, &file),
        };
        if !shown {
            self.file_job_failed(job.want, "", cx);
        }
        cx.notify();
    }

    pub(super) fn retry_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(viewer) = self.files.viewer() {
            viewer.reload();
        }
        self.sync_files();
        cx.notify();
    }

    pub(super) fn preview_view(
        &mut self,
        index: usize,
        top: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(Page::File(viewer)) = self.files.stack.get(index) else {
            return div().into_any_element();
        };
        if viewer.lost {
            return self.preview_error(cx).into_any_element();
        }
        match &viewer.shown {
            Some(Shown::Page(page)) => self.page_view(page, top, window, cx),
            Some(Shown::Video(video)) => self.video_view(viewer, Some(video), top, window, cx),
            Some(Shown::Audio(audio)) => self.audio_view(audio, top, cx),
            Some(Shown::Photo(photo)) => self.photo_view(viewer, Some(photo), top, window, cx),
            None => match viewer.kind {
                Kind::Video => self.video_view(viewer, None, top, window, cx),
                Kind::Image => self.photo_view(viewer, None, top, window, cx),
                Kind::Html | Kind::Drawing => self.file_loading("Preparing preview...", cx),
                Kind::Pdf => self.file_loading("Loading PDF...", cx),
                _ => self.file_loading("Loading file...", cx),
            }
            .into_any_element(),
        }
    }

    pub(super) fn file_loading(&self, label: &str, cx: &Context<Self>) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.5))
            .px(px(21.))
            .child(self.spinner(20., p.muted, cx))
            .child(text(12., 17., p.muted).child(self.local(label)))
            .into_any_element()
    }

    fn preview_error(&self, cx: &Context<Self>) -> Div {
        self.card_state(
            self.local("Preview unavailable"),
            self.local(
                "This file may be missing, unsupported, or unavailable on this environment.",
            ),
            self.file_button("file-retry", "Try again", Look::Primary)
                .on_click(cx.listener(|app, _, _, cx| app.retry_preview(cx))),
        )
    }

    pub(super) fn file_button(&self, id: &'static str, label: &str, look: Look) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let button = div()
            .id(id)
            .debug_selector(move || id.into())
            .role(gpui::Role::Button)
            .min_h(px(44.))
            .px(px(21.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .text_size(px(14.))
            .font_weight(FontWeight::BOLD);
        let button = match look {
            Look::Primary => button.bg(rgb(p.accent)).text_color(rgb(p.on_primary)),
            Look::Secondary => button
                .bg(rgb(p.subtle_strong))
                .border_1()
                .border_color(rgb(p.line))
                .text_color(rgb(p.text)),
            Look::Plain => button.text_color(rgb(p.text)),
        };
        button.child(self.local(label))
    }

    /// Opens the menu of the file at a pressed picture or video.
    pub(super) fn hold_file(&self, body: Div, cx: &Context<Self>) -> Div {
        let app = cx.entity().downgrade();
        media::on_hold(body, move |_, window, cx| {
            let place = Bounds::new(window.mouse_position(), gpui::Size::default());
            app.update(cx, |app, cx| {
                app.open_popup(popup::Kind::FileMedia, place, window, cx);
            })
            .ok();
        })
    }

    pub(super) fn file_saved_toast(&self, index: usize, bottom: f32) -> Option<Div> {
        let Some(Page::File(viewer)) = self.files.stack.get(index) else {
            return None;
        };
        viewer.saved.as_ref()?;
        let p = self.settings.prefs.appearance.palette();
        Some(
            div()
                .absolute()
                .left(px(21.))
                .right(px(21.))
                .bottom(px(bottom + 12.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.card))
                        .shadow_lg()
                        .px(px(17.5))
                        .py(px(10.5))
                        .child(
                            text(14., 19., p.text)
                                .font_weight(FontWeight::MEDIUM)
                                .child(self.local("Saved to Photos")),
                        ),
                ),
        )
    }

    /// The entries that act on a picture or video itself.
    pub(in crate::app) fn media_items(&self) -> Vec<popup::Item> {
        let Some(Page::File(viewer)) = self.files.stack.last() else {
            return vec![];
        };
        let job = viewer.job.as_ref().map(|job| job.want);
        let item = |id: &str, label: &str, icon| popup::Item {
            icon: Some(icon),
            disabled: job.is_some() && matches!(id, "file-save" | "file-share"),
            ..popup::Item::choice(id, self.local(label), false)
        };
        let mut items = vec![item("file-copy-full", "Copy full path", "doc.on.doc")];
        if !crate::net::inspect::absolute(&viewer.path) {
            items.push(item("file-copy-path", "Copy relative path", "doc.on.doc"));
        }
        let photos = for_photos(&viewer.path);
        if photos {
            let label = match (viewer.kind, job) {
                (Kind::Video, Some(Want::Save)) => "Saving video…",
                (Kind::Video, _) => "Save video",
                (_, Some(Want::Save)) => "Saving image…",
                _ => "Save image",
            };
            items.push(item("file-save", label, "tray.and.arrow.down"));
        }
        let label = match job {
            Some(Want::Share) => "Opening share sheet…",
            _ if photos => "Share",
            _ => "Save or share",
        };
        items.push(item("file-share", label, "square.and.arrow.up"));
        items
    }
}

#[derive(Clone, Copy)]
pub(super) enum Look {
    Primary,
    Secondary,
    Plain,
}

/// The address of a file that a view shows, new for every reload.
pub(super) fn address(url: &reqwest::Url) -> Option<Rc<std::ffi::CString>> {
    std::ffi::CString::new(url.as_str()).ok().map(Rc::new)
}

pub(super) fn can_save(viewer: &Viewer) -> bool {
    for_photos(&viewer.path)
}

pub(super) type File = Arc<Picked>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_opens_in_the_mode_its_name_calls_for() {
        let mode = |path: &str, line| Kind::of(path).starts_shown(line);
        assert!(!mode("docs/README.MD", None));
        assert!(mode("data.csv", None) && !mode("data.csv", Some(3)));
        assert!(mode("a.html", Some(3)) && !Kind::of("a.html").reads_text(true));
        assert!(Kind::of("a.b/Makefile") == Kind::Text);
        assert!(for_photos("a.JPG") && !for_photos("a.svg") && !for_photos("a.webm"));
    }
}
