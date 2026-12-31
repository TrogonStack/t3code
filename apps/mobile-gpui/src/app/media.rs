use super::*;
use crate::net::{
    context_file,
    media::{Asset, Request},
    subagents::Subagent,
    transcript::{Extras, File, Media, Run},
    uploads::Picked,
};
use draft::attachments::media as native;
use gpui::RenderImage;
use message_files::{Place, Source};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::Arc,
};

#[derive(Default)]
pub(super) struct State {
    pub(super) rows: HashMap<String, Extras>,
    pub(super) runs: HashMap<String, Run>,
    pub(super) agents: HashMap<String, Subagent>,
    /// The thread that started this one as an agent of its provider.
    pub(super) parent: Option<String>,
    pub(super) lifetime: Rc<()>,
    pub(super) clear: Rc<Cell<gpui::Bounds<gpui::Pixels>>>,
    loading: Vec<String>,
    rendered: HashSet<String>,
    evicted: HashSet<String>,
    thumbs: VecDeque<(String, Option<Arc<RenderImage>>)>,
    /// Kept after a preview is evicted, so its row does not change its height.
    sizes: HashMap<String, (f32, f32)>,
    unused: Vec<Arc<RenderImage>>,
    remote: VecDeque<(String, Option<Preview>)>,
    documents: VecDeque<(String, Option<artifact::Inline>)>,
    retried: HashSet<String>,
    opening: Option<String>,
    failed: Option<String>,
    pub(super) context: Option<context_sheet::Sheet>,
    /// The message that the transcript opens at.
    pub(super) jump: Option<String>,
}

/// The longest side of the preview of a sent file, in pixels.
const PREVIEW: f32 = 960.;
const KEPT: usize = 24;
const DIMMED: &str = "dimmed:";
const PICTURES: usize = 16;

struct Preview {
    original: Picked,
    image: Arc<gpui::Image>,
    width: f32,
    height: f32,
}
impl Preview {
    fn decode(original: Picked) -> Option<Self> {
        let mut reader = image::ImageReader::open(&original.path)
            .ok()?
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(80 * 1024 * 1024);
        reader.limits(limits);
        let bitmap = reader.decode().ok()?;
        let (width, height) = (bitmap.width() as f32, bitmap.height() as f32);
        let mut png = std::io::Cursor::new(Vec::new());
        bitmap
            .thumbnail(960, 960)
            .write_to(&mut png, image::ImageFormat::Png)
            .ok()?;
        Some(Self {
            original,
            image: Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::PNG,
                png.into_inner(),
            )),
            width,
            height,
        })
    }
}
enum Item {
    Attachment(File),
    External(String, String),
}
impl Item {
    fn key(&self) -> &str {
        match self {
            Self::Attachment(f) => &f.id,
            Self::External(url, _) => url,
        }
    }
    fn name(&self) -> String {
        match self {
            Self::Attachment(f) => f.name.clone(),
            Self::External(_, alt) => alt.clone(),
        }
    }
}
impl State {
    // A single virtual row may contain more images than the cache holds. Allow
    // evicted previews to load again once they leave the rendered list or on tap.
    pub(super) fn begin_frame(&mut self, window: &mut Window, cx: &mut gpui::App) {
        files::free_pictures(window, cx);
        for image in self.unused.drain(..) {
            cx.drop_image(image, Some(window));
        }
        self.evicted.retain(|key| self.rendered.contains(key));
        self.rendered.clear();
    }

    pub(super) fn clear(&mut self) {
        let mut unused = std::mem::take(&mut self.unused);
        unused.extend(self.thumbs.drain(..).filter_map(|(_, image)| image));
        *self = Self {
            unused,
            ..Self::default()
        };
    }

    pub(super) fn opens(&self, key: &str) -> bool {
        self.opening.as_deref() == Some(key)
    }

    pub(super) fn failed(&self, key: &str) -> bool {
        self.failed.as_deref() == Some(key)
    }

    pub(super) fn loads(&self, key: &str) -> bool {
        self.loading.iter().any(|id| id == key)
    }

    pub(super) fn size(&self, key: &str) -> Option<(f32, f32)> {
        self.sizes.get(key).copied()
    }

    fn keep(&mut self, key: String, image: Option<Arc<RenderImage>>) {
        while self.thumbs.len() >= KEPT {
            let old = self
                .thumbs
                .iter()
                .rposition(|(key, _)| !self.rendered.contains(key));
            let Some((_, image)) = old.and_then(|old| self.thumbs.remove(old)) else {
                break;
            };
            self.unused.extend(image);
        }
        self.thumbs.push_front((key, image));
    }

    fn keep_picture(&mut self, key: String, preview: Option<Preview>) {
        if self.remote.len() >= PICTURES
            && let Some((old, _)) = self.remote.pop_back()
        {
            self.evicted.insert(old);
        }
        if let Some(preview) = &preview {
            self.sizes
                .insert(key.clone(), (preview.width, preview.height));
        }
        self.remote.push_front((key, preview));
    }

    pub(super) fn receive(&mut self, media: Media) {
        if media.reset {
            self.clear();
            self.parent = media.parent;
        }
        for (id, extras) in media.changes {
            self.rows.insert(id, extras);
        }
        for agent in media.agents {
            self.agents.insert(agent.id.clone(), agent);
        }
        for run in media.runs {
            self.runs.insert(run.id.clone(), run);
        }
    }
}

/// The system shows these over the message, without a page of their own.
pub(super) fn opens_alone(mime: &str) -> bool {
    mime.starts_with("image/") || mime.starts_with("video/") || mime == "application/pdf"
}

impl App {
    pub(super) fn media_scope(&self) -> Option<(&Environment, &str)> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        let env = self
            .environments
            .iter()
            .find(|e| e.id == *owner && e.access.read && e.status == Status::Connected)?;
        Some((env, id))
    }

    /// The connection that pictures load over, also for the files of a new thread.
    pub(super) fn media_epoch(&self) -> Option<(Owner, u64)> {
        let scope = self.media_scope().map(|(env, _)| env);
        let env = scope.or_else(|| self.inspect_place().map(|(env, ..)| env))?;
        Some((env.id, env.access.epoch))
    }

    pub(super) fn fetch_file(&self, file: &File) -> Option<async_channel::Receiver<Picked>> {
        let (env, thread) = self.media_scope()?;
        let environment = env.info.as_ref()?.environment_id.as_deref()?;
        let (reply, rx) = async_channel::bounded(1);
        let req = context_file::Request {
            epoch: env.access.epoch,
            record: file.record(environment),
            reply,
        };
        self.commands
            .try_send((
                env.id,
                Command::Media(thread.into(), Request::File(Box::new(req))),
            ))
            .ok()?;
        Some(rx)
    }

    pub(super) fn thumbnail(
        &mut self,
        file: &File,
        cx: &Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        self.media.rendered.insert(file.id.clone());
        if let Some((_, image)) = self.media.thumbs.iter().find(|(id, _)| id == &file.id) {
            return image.clone();
        }
        // The message was just sent from here, so its preview is already known.
        let waiting = waiting_key(&file.name, file.size);
        if let Some(thumb) = self.media.thumbs.iter_mut().find(|(id, _)| id == &waiting) {
            thumb.0.clone_from(&file.id);
            let image = thumb.1.clone();
            if let Some(size) = self.media.size(&waiting) {
                self.media.sizes.insert(file.id.clone(), size);
            }
            return image;
        }
        if self.media.loading.len() >= 4
            || self.media.loads(&file.id)
            || file.size > 10 * 1024 * 1024
            || !(file.mime.starts_with("image/") || file.mime.starts_with("video/"))
        {
            return None;
        }
        let rx = self.fetch_file(file)?;
        self.load_thumbnail(
            file.id.clone(),
            async move { rx.recv().await.ok().map(Arc::new) },
            cx,
        );
        None
    }

    pub(super) fn waiting_thumbnail(
        &mut self,
        file: &Arc<Picked>,
        cx: &Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let key = waiting_key(&file.name, file.size);
        self.media.rendered.insert(key.clone());
        if let Some((_, image)) = self.media.thumbs.iter().find(|(id, _)| id == &key) {
            return image.clone();
        }
        if self.media.loading.len() < 4 && !self.media.loads(&key) {
            let file = file.clone();
            self.load_thumbnail(key, async move { Some(file) }, cx);
        }
        None
    }

    pub(super) fn preview_of(&self, file: &Picked) -> Option<Arc<RenderImage>> {
        let key = waiting_key(&file.name, file.size);
        let kept = self.media.thumbs.iter().find(|(id, _)| id == &key);
        kept.and_then(|(_, image)| image.clone())
    }

    /// A small picture for the feed. On a light page it is darkened to sit with the symbols.
    pub(super) fn logo(
        &mut self,
        url: &str,
        light: bool,
        cx: &Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let key = if light {
            format!("{DIMMED}{url}")
        } else {
            url.to_owned()
        };
        self.media.rendered.insert(key.clone());
        if let Some((_, image)) = self.media.thumbs.iter().find(|(id, _)| id == &key) {
            return image.clone();
        }
        if self.media.loading.len() < 4 && !self.media.loads(&key) {
            let rx = self.remote_file(url, true)?;
            self.load_thumbnail(key, async move { rx.recv().await.ok().map(Arc::new) }, cx);
        }
        None
    }

    pub(super) fn kept_thumbnail(&self, url: &str) -> Option<Arc<RenderImage>> {
        let kept = self.media.thumbs.iter().find(|(key, _)| key == url);
        kept.and_then(|(_, image)| image.clone())
    }

    /// Fetches the small pictures at these addresses that are not known yet.
    pub(super) fn load_pictures(&mut self, urls: Vec<String>, cx: &Context<Self>) {
        for url in urls {
            self.media.rendered.insert(url.clone());
            if self.media.loading.len() < 4
                && !self.media.loads(&url)
                && !self.media.thumbs.iter().any(|(key, _)| *key == url)
                && let Some(rx) = self.remote_file(&url, true)
            {
                self.load_thumbnail(url, async move { rx.recv().await.ok().map(Arc::new) }, cx);
            }
        }
    }

    fn load_thumbnail(
        &mut self,
        key: String,
        file: impl Future<Output = Option<Arc<Picked>>> + 'static,
        cx: &Context<Self>,
    ) {
        let lifetime = Rc::downgrade(&self.media.lifetime);
        let renderer = cx.svg_renderer();
        self.media.loading.push(key.clone());
        cx.spawn(async move |this, cx| {
            let image = match file.await {
                Some(file) if lifetime.upgrade().is_some() => {
                    native::thumbnail(&file, PREVIEW).await
                }
                _ => None,
            };
            let image = match image {
                Some(image) => {
                    let dim = key.starts_with(DIMMED);
                    cx.background_executor()
                        .spawn(async move {
                            let image = image.to_image_data(renderer).ok()?;
                            if dim { dimmed(&image) } else { Some(image) }
                        })
                        .await
                }
                None => None,
            };
            let _ = this.update(cx, |app, cx| {
                if lifetime.upgrade().is_none() {
                    return;
                }
                app.media.loading.retain(|id| id != &key);
                if let Some(image) = &image {
                    let size = image.size(0);
                    let size = (size.width.0 as f32, size.height.0 as f32);
                    if app.media.sizes.insert(key.clone(), size) != Some(size) {
                        app.remeasure_file(&key);
                    }
                }
                app.media.keep(key, image);
                cx.notify();
            });
        })
        .detach();
    }

    fn remeasure_file(&self, key: &str) {
        let row = self
            .media
            .rows
            .iter()
            .find(|(_, extras)| extras.files.iter().any(|file| file.id == key));
        match row {
            Some((row, _)) => self.remeasure_row(row),
            None if self.has_waiting() => self.remeasure_tail(),
            None => {}
        }
    }

    /// A file that is not to be shown as a picture comes with its own name and of any kind.
    pub(super) fn remote_file(
        &mut self,
        url: &str,
        picture: bool,
    ) -> Option<async_channel::Receiver<Picked>> {
        if let Some(path) = url.strip_prefix(files::PICTURE) {
            return self.file_picture(path);
        }
        let (env, thread) = self.media_scope()?;
        let (reply, rx) = async_channel::bounded(1);
        let epoch = env.access.epoch;
        let request = match Asset::read(url) {
            Some(asset) => Request::Asset {
                epoch,
                thread: thread.into(),
                asset,
                picture,
                reply,
            },
            None => Request::Remote {
                epoch,
                url: url.into(),
                reply,
            },
        };
        self.commands
            .try_send((env.id, Command::Media(thread.into(), request)))
            .ok()?;
        Some(rx)
    }

    fn gallery_items(&mut self, row: &str) -> Vec<Item> {
        if let Some(images) = self.viewed_images(row) {
            return images
                .into_iter()
                .map(|(path, name)| Item::External(Asset::File(path).key(), name))
                .collect();
        }
        if let Some(blocks) = self.files.shown_blocks(row) {
            return transcript::images(&blocks)
                .into_iter()
                .map(|(url, alt)| Item::External(url, alt))
                .collect();
        }
        let entries = self.transcript.as_ref();
        let Some(entry) = entries.and_then(|t| t.iter().find(|entry| entry.id == row)) else {
            let queued = self.queue.row(row);
            return queued
                .into_iter()
                .flat_map(|row| row.attachments.iter().filter_map(File::read))
                .filter(|f| f.mime.starts_with("image/"))
                .map(Item::Attachment)
                .collect();
        };
        let files = self
            .media
            .rows
            .get(&entry.id)
            .into_iter()
            .flat_map(|e| &e.files)
            .filter(|f| f.mime.starts_with("image/"))
            .cloned()
            .map(Item::Attachment);
        let blocks = self.markdown.blocks(
            entry,
            entry.kind != Kind::User && self.settings.prefs.appearance.math,
        );
        files
            .chain(
                transcript::images(&blocks)
                    .into_iter()
                    .map(|(url, alt)| Item::External(url, alt)),
            )
            .collect()
    }

    pub(super) fn show_gallery(
        &mut self,
        row: &str,
        key: &str,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        let epoch = self.media_epoch();
        if epoch.is_none() {
            return false;
        }
        let mut items = self.gallery_items(row);
        let start = items.iter().position(|i| i.key() == key);
        if start.is_none() {
            let Some(asset) = Asset::read(key) else {
                return false;
            };
            items = vec![Item::External(key.to_owned(), asset.name().to_owned())];
        }
        let start = start.unwrap_or_default();
        let names: Vec<_> = items.iter().map(Item::name).collect();
        let Some(view) = gallery::open(window, &names, start) else {
            return false;
        };
        let scope = Rc::downgrade(&self.media.lifetime);
        let mut order: Vec<_> = (0..items.len()).collect();
        order.sort_by_key(|i| i.abs_diff(start));
        cx.spawn(async move |this, cx| {
            for i in order {
                if !view.active() || scope.upgrade().is_none() {
                    break;
                }
                let Ok(rx) = this.update(cx, |app, _| {
                    if app.media_epoch() != epoch {
                        return None;
                    }
                    match &items[i] {
                        Item::Attachment(f) => app.fetch_file(f),
                        Item::External(url, _) => {
                            if let Some((_, Some(preview))) =
                                app.media.remote.iter().find(|(u, _)| u == url)
                            {
                                view.provide(i, Some(&preview.original.path));
                                return None;
                            }
                            app.remote_file(url, true)
                        }
                    }
                }) else {
                    break;
                };
                if let Some(rx) = rx {
                    let file = rx.recv().await.ok();
                    if !view.active() || scope.upgrade().is_none() {
                        break;
                    }
                    view.provide(i, file.as_ref().map(|f| f.path.as_path()));
                }
            }
        })
        .detach();
        true
    }

    /// A picture from the web or, with the key of an asset, from the machine of the thread.
    pub(super) fn remote_picture(
        &mut self,
        row: &SharedString,
        id: impl Into<gpui::ElementId>,
        key: &str,
        alt: &str,
        width: f32,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let p = self.settings.prefs.appearance.palette();
        let key = key.to_owned();
        let cached = self.media.remote.iter().find(|(known, _)| known == &key);
        let preview = cached.and_then(|(_, preview)| {
            let preview = preview.as_ref()?;
            Some((preview.image.clone(), preview.width, preview.height))
        });
        let asset = Asset::read(&key);
        let elsewhere = asset.is_some() && thread_panels::is_linked_row(row);
        if !elsewhere {
            self.media.rendered.insert(key.clone());
        }
        let evicted = self.media.evicted.contains(&key);
        let hidden = asset.is_some_and(|asset| asset.is_file())
            && self
                .media_scope()
                .is_some_and(|(env, _)| !env.access.files_read);
        let failed = elsewhere || hidden || cached.is_some() && preview.is_none();
        let size = preview
            .as_ref()
            .map(|(_, width, height)| (*width, *height))
            .or_else(|| self.media.size(&key).filter(|_| !failed));
        let frame = size.map_or_else(
            || (width.min(480.), width.min(480.) * 9. / 16.),
            |(w, h)| {
                let scale = (width.clamp(1., 480.) / w).min(480. / h).min(1.);
                (w * scale, h * scale)
            },
        );
        let mut button = div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(if alt.is_empty() {
                self.local("Markdown image")
            } else {
                alt.to_owned()
            })
            .w(px(frame.0))
            .h(px(frame.1))
            .flex_none()
            .rounded(px(10.))
            .overflow_hidden()
            .bg(rgb(p.code_bg))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(rgb(p.muted))
            .flex()
            .items_center()
            .justify_center();
        if let Some((image, ..)) = preview {
            button = button.child(
                gpui::img(image)
                    .size_full()
                    .rounded(px(10.))
                    .object_fit(gpui::ObjectFit::Contain),
            );
        } else if failed {
            let text = if hidden {
                let detail = "This connection cannot read host files. Pair again with a new link to view it.";
                self.local("Image unavailable. {detail}")
                    .replace("{detail}", &self.local(detail))
            } else {
                self.local("Image unavailable")
            };
            button = button.child(div().px(px(10.5)).text_center().child(text));
        } else if evicted {
            button = button.child(self.local("Preview"));
        } else {
            button = button.child(self.spinner(20., p.muted, cx));
            self.load_picture(row, &key, cx);
        }
        let target = link_menu::Target::Picture {
            row: row.clone(),
            key: key.clone(),
        };
        let app = cx.weak_entity();
        let row = row.clone();
        let button = button.when(!hidden, |button| {
            button.on_click(cx.listener(move |app, _, window, cx| {
                if failed || evicted {
                    app.media.evicted.remove(&key);
                    app.media.remote.retain(|(known, _)| known != &key);
                    cx.notify()
                } else {
                    app.show_gallery(&row, &key, window, cx);
                }
            }))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(link_menu::on_hold_first(
                div().w(px(frame.0)).child(button),
                move |anchor, window, cx| {
                    app.update(cx, |app, cx| app.hold(target.clone(), anchor, window, cx))
                        .unwrap_or_default()
                },
            ))
            .when(!alt.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(rgb(p.muted))
                        .child(alt.to_owned()),
                )
            })
    }

    fn load_picture(&mut self, row: &SharedString, key: &str, cx: &Context<Self>) {
        if self.media.loading.len() >= 4 || self.media.loads(key) {
            return;
        }
        let Some(rx) = self.remote_file(key, true) else {
            return;
        };
        self.media.loading.push(key.to_owned());
        let scope = Rc::downgrade(&self.media.lifetime);
        let (row, key) = (row.clone(), key.to_owned());
        cx.spawn(async move |this, cx| {
            let preview = match rx.recv().await {
                Ok(file) if scope.upgrade().is_some() => {
                    cx.background_executor()
                        .spawn(async move { Preview::decode(file) })
                        .await
                }
                _ => None,
            };
            let _ = this.update(cx, |app, cx| {
                if scope.upgrade().is_none() {
                    return;
                }
                app.media.loading.retain(|known| known != &key);
                app.media.keep_picture(key, preview);
                app.remeasure_row(&row);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn inline_html(
        &mut self,
        reference: &crate::html_artifact::Reference,
        width: f32,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let key = reference.attachment.to_string();
        let title = reference.title.to_string();
        let height = reference.frame_height(width);
        let cached = self.media.documents.iter().find(|(id, _)| id == &key);
        let doc = cached.and_then(|(_, d)| d.clone());
        self.media.rendered.insert(key.clone());
        let failed = cached.is_some() && doc.is_none();
        if cached.is_none()
            && self.media.loading.len() < 4
            && !self.media.loading.contains(&key)
            && let Some((env, thread)) = self.media_scope()
        {
            let (reply, rx) = async_channel::bounded(1);
            let request = Request::Html {
                epoch: env.access.epoch,
                attachment: key.clone(),
                reply,
            };
            let _ = self
                .commands
                .try_send((env.id, Command::Media(thread.into(), request)));
            self.media.loading.push(key.clone());
            let scope = Rc::downgrade(&self.media.lifetime);
            let id = key.clone();
            let name = title.clone();
            cx.spawn(async move |this, cx| {
                let source = rx.recv().await.ok();
                let _ = this.update(cx, |app, cx| {
                    if scope.upgrade().is_none() {
                        return;
                    }
                    app.media.loading.retain(|k| k != &id);
                    if source.is_none() && app.media.retried.insert(id.clone()) {
                        return cx.notify();
                    }
                    let media = &mut app.media;
                    if media.documents.len() >= 6
                        && let Some(old) = media
                            .documents
                            .iter()
                            .rposition(|(key, _)| !media.rendered.contains(key))
                    {
                        media.documents.remove(old);
                    }
                    app.media
                        .documents
                        .push_front((id, source.map(|s| artifact::Inline::new(s, name))));
                    cx.notify();
                });
            })
            .detach();
        }
        let p = self.settings.prefs.appearance.palette();
        let named = |text| self.local(text).replace("{title}", &title);
        let open = doc.clone().map(|doc| {
            let selector = format!("view-attachment-{key}");
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .role(gpui::Role::Button)
                .aria_label(named("Open {title}"))
                .size(px(24.5))
                .rounded_full()
                .border_1()
                .border_color(gpui::Hsla::from(rgb(p.line)).opacity(0.6))
                .bg(gpui::Hsla::from(rgb(p.card)).opacity(0.8))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::icons::feed(
                    "arrow.up.left.and.arrow.down.right",
                    12.,
                    p.tertiary,
                ))
                .on_click(move |_, window, _| {
                    doc.open(window);
                })
        });
        let frame = div().h(px(height)).w_full().flex_none();
        let frame = if let Some(doc) = doc {
            frame
                .debug_selector(|| "inline-html".into())
                .child(doc.element(height, self.media.clear.clone()))
                .into_any_element()
        } else {
            let frame = frame.flex().items_center().justify_center();
            if failed {
                let selector = format!("reload-html-{key}");
                frame
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector)
                    .role(gpui::Role::Button)
                    .aria_label(named("Reload {title}"))
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .text_color(rgb(p.muted))
                    .child(self.local("Page unavailable"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.media.retried.remove(&key);
                        app.media.documents.retain(|(known, _)| known != &key);
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                frame
                    .child(self.spinner(20., p.muted, cx))
                    .into_any_element()
            }
        };
        div()
            .flex()
            .flex_col()
            .child(div().h(px(32.)).flex().justify_end().children(open))
            .child(frame)
    }

    pub(super) fn open_media(
        &mut self,
        file: File,
        row: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.media.opening.is_some() {
            return;
        }
        if file.mime.starts_with("image/") && self.show_gallery(row, &file.id, window, cx) {
            return;
        }
        if !opens_alone(&file.mime) {
            self.clips.pause();
            self.open_attachment(files::Attachment::Sent(file), window, cx);
            return;
        }
        let Some((env, _)) = self.media_scope() else {
            return;
        };
        let epoch = env.access.epoch;
        let lifetime = Rc::downgrade(&self.media.lifetime);
        let download = self.fetch_file(&file);
        let pictorial = Source::Sent(file.clone()).is_pictorial();
        self.clips.pause();
        self.media.opening = Some(file.id.clone());
        self.media.failed = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let picked = if let Some(rx) = download {
                rx.recv().await.ok()
            } else {
                None
            };
            let _ = this.update_in(cx, |app, window, cx| {
                if lifetime.upgrade().is_none() {
                    return;
                }
                app.media.opening = None;
                if app
                    .media_scope()
                    .is_some_and(|(env, _)| env.access.epoch == epoch)
                {
                    let missing = picked.is_none();
                    let shown = picked.is_some_and(|file| {
                        native::preview(
                            window,
                            &file,
                            &app.local("Could not display file preview."),
                            None,
                        )
                    });
                    if !shown && pictorial {
                        app.media.failed = Some(file.id);
                    } else if !shown {
                        app.tell_unavailable(missing, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_source(
        &mut self,
        source: &Source,
        row: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match source {
            Source::Sent(file) => self.open_media(file.clone(), row, window, cx),
            Source::Waiting(file) if self.show_pictures(file, window) => {}
            Source::Waiting(file) if opens_alone(&file.mime) => {
                let failure = self.local("Could not display file preview.");
                native::preview(window, file, &failure, None);
            }
            Source::Waiting(file) => {
                self.clips.pause();
                let (file, draft) = (file.clone(), false);
                self.open_attachment(files::Attachment::Here { file, draft }, window, cx);
            }
        }
    }

    pub(super) fn share_source(
        &mut self,
        source: &Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = match source {
            Source::Sent(file) => file,
            Source::Waiting(file) => {
                native::share(window, file);
                return;
            }
        };
        if self.media.opening.is_some() {
            return;
        }
        let Some(rx) = self.fetch_file(file) else {
            self.tell_unavailable(true, window, cx);
            return;
        };
        let lifetime = Rc::downgrade(&self.media.lifetime);
        self.media.opening = Some(file.id.clone());
        self.media.failed = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let file = rx.recv().await.ok();
            let _ = this.update_in(cx, |app, window, cx| {
                if lifetime.upgrade().is_none() {
                    return;
                }
                app.media.opening = None;
                let missing = file.is_none();
                if !file.is_some_and(|file| native::share(window, &file)) {
                    app.tell_unavailable(missing, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn tell_unavailable(&self, missing: bool, window: &Window, cx: &mut Context<Self>) {
        let detail = if missing {
            "The attachment is unavailable."
        } else {
            "The attachment could not be opened."
        };
        self.tell(
            window.window_handle(),
            "Could not open attachment",
            detail,
            cx,
        );
    }

    /// What stands outside of the text of a message, and the text itself.
    pub(super) fn message_media(
        &mut self,
        entry: &Entry,
        body: gpui::Div,
        place: Place,
        cx: &Context<Self>,
    ) -> (Option<gpui::Div>, Option<gpui::Div>) {
        let extras = self.media.rows.get(&entry.id);
        let quiet = extras.is_some_and(|e| e.only_files);
        let context = extras.map(|e| e.context.clone()).unwrap_or_default();
        let files = extras.map_or_else(Vec::new, |extras| {
            let linked = |file: &File| !quiet && extras.linked.contains(&file.id);
            let files = extras
                .files
                .iter()
                .map(|f| (Source::Sent(f.clone()), linked(f)));
            files
                .filter(|(file, linked)| !linked || file.is_pictorial())
                .map(|(file, _)| file)
                .collect()
        });
        let row = SharedString::from(entry.id.clone());
        let body = (!quiet).then(|| {
            let reply = matches!(place, Place::Reply(_));
            let entry = entry.clone();
            let select = cx.listener(move |app: &mut Self, _: &(), window, cx| {
                if reply {
                    app.select_from_reply(&entry, window, cx);
                } else {
                    artifact::select_text(window, &entry.text);
                }
            });
            on_hold(body, select)
        });
        let context = (!context.trim().is_empty()).then(|| {
            div()
                .id("message-context")
                .min_h(px(44.))
                .flex()
                .items_center()
                .child(self.local("Context"))
                .on_click(move |_, window, _| {
                    artifact::select_text(window, &context);
                })
        });
        let body = match (body, context) {
            (None, None) => None,
            (Some(body), None) => Some(body),
            (body, context) => Some(div().flex().flex_col().children(body).children(context)),
        };
        self.with_files(files, body, &row, place, cx)
    }
}

fn dimmed(image: &RenderImage) -> Option<Arc<RenderImage>> {
    let size = image.size(0);
    let mut bytes = image.as_bytes(0)?.to_vec();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        for color in pixel.iter_mut().take(3) {
            *color = (f32::from(*color) * 0.7) as u8;
        }
    }
    let frame = gpui::ImageFrame::from_bgra(
        size.width.into(),
        size.height.into(),
        bytes,
        std::time::Duration::ZERO,
    )
    .ok()?;
    Some(Arc::new(RenderImage::from_frames([frame])))
}

pub(super) fn waiting_key(name: &str, size: u64) -> String {
    format!("waiting:{name}:{size}")
}

/// Runs `action` when a finger rests on `body`.
pub(super) fn on_hold(
    body: gpui::Div,
    action: impl Fn(&(), &mut Window, &mut gpui::App) + 'static,
) -> gpui::Div {
    body.relative().child(
        gpui::canvas(
            |bounds, window, _| window.insert_hitbox(bounds, Default::default()),
            move |_, hit, window, _| {
                window.on_mouse_event(move |event: &gpui::LongPressEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Bubble
                        && event.phase == gpui::TouchPhase::Started
                        && hit.is_hovered_at(event.start_position, window)
                    {
                        window.prevent_default();
                        action(&(), window, cx);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::draw;
    use serde_json::json;

    #[gpui::test]
    fn transcript_receives_only_the_selected_threads_files_and_html(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = async_channel::unbounded();
        let (app,ref mut cx)=cx.add_window_view(|window,cx|{
            window.resize(gpui::size(px(390.),px(844.)));
            let mut app=App::new(tx,window,cx);
            for owner in [1,2] {
                let mut env=Environment::new(owner,format!("https://{owner}.test"));
                env.status=Status::Connected;
                env.access=Access{read:true,epoch:owner,..Default::default()};
                env.info=Some(Box::new(crate::environment_settings::Info::decode(&json!({"environment":{"environmentId":format!("machine-{owner}")}}))));
                app.environments.push(env);
            }
            app.open(2,"same".into(),"Test".into(),cx);
            let media=|name:&str|Media::read(&json!({"kind":"snapshot","projection":{"visibleTurnItems":[{"item":{"type":"user_message","id":"m","text":"![Map](https://example.org/map.png)","attachments":[{"id":name,"type":"image","mimeType":"image/png","name":"image.png","sizeBytes":40}]}}]}})).unwrap();
            app.apply(2,Update::Media("same".into(),media("right")),cx);
            app.apply(1,Update::Media("same".into(),media("wrong")),cx);
            app.apply(2,Update::Media("other".into(),media("wrong")),cx);
            app.apply(2,Update::Transcript("same".into(),vec![
                Entry{id:"m".into(),kind:Kind::User,text:"![Map](https://example.org/map.png)".into()},
                Entry{id:"html".into(),kind:Kind::HtmlRender(crate::html_artifact::Reference{attachment:"page-html".into(),title:"Report".into(),height:240,heights:vec![]}),text:"Report".into()}
            ]),cx);
            app
        });
        draw(cx);
        assert!(cx.debug_bounds("view-attachment-wrong").is_none());
        assert!(cx.debug_bounds("view-attachment-right").is_some());

        let mut seen = (false, false);
        let mut external = None;
        app.update(cx, |app, _| {
            let items = app.gallery_items("m");
            assert_eq!(
                items.iter().map(Item::key).collect::<Vec<_>>(),
                ["right", "https://example.org/map.png"]
            );
        });
        while let Ok((owner, cmd)) = rx.try_recv() {
            if let Command::Media(thread, req) = cmd {
                assert_eq!(thread, "same");
                assert_eq!(owner, 2);
                match req {
                    Request::Remote { epoch, url, reply } => {
                        assert_eq!(epoch, 2);
                        assert_eq!(url, "https://example.org/map.png");
                        assert!(external.replace(reply).is_none());
                    }
                    Request::File(req) => {
                        assert_eq!(req.record["environmentId"], "machine-2");
                        assert_eq!(req.record["attachmentId"], "right");
                        seen.0 = true;
                    }
                    Request::Html {
                        epoch,
                        attachment,
                        reply,
                    } => {
                        assert_eq!((epoch, attachment), (2, "page-html".into()));
                        reply.try_send("<b>Report</b>".into()).unwrap();
                        seen.1 = true;
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(seen, (true, true));
        cx.run_until_parked();
        draw(cx);
        assert_eq!(
            cx.debug_bounds("inline-html").unwrap().size.height,
            px(240.)
        );
        app.update(cx, |app, cx| {
            app.open(1, "same".into(), "Other".into(), cx);
            assert!(app.media.rows.is_empty() && app.media.opening.is_none());
        });
        drop(external.unwrap());
        cx.run_until_parked();
        app.update(cx, |app, _| assert!(app.media.remote.is_empty()));
    }
}
