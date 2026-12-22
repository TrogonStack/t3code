use super::*;
use crate::net::{
    context_file,
    media::Request,
    transcript::{Extras, File, Media},
    uploads::Picked,
};
use draft::attachments::media as native;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::Arc,
};

#[derive(Default)]
pub(super) struct State {
    pub(super) rows: HashMap<String, Extras>,
    pub(super) zen: Option<(bool, Vec<Entry>)>,
    lifetime: Rc<()>,
    loading: Vec<String>,
    rendered: HashSet<String>,
    evicted: HashSet<String>,
    thumbs: VecDeque<(String, Option<Arc<gpui::Image>>)>,
    remote: VecDeque<(String, Option<Preview>)>,
    documents: VecDeque<(String, Option<artifact::Inline>)>,
    opening: Option<String>,
    failed: Option<String>,
}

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
                gpui::ImageFormat::Png,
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
    pub(super) fn begin_frame(&mut self) {
        self.evicted.retain(|key| self.rendered.contains(key));
        self.rendered.clear();
    }

    pub(super) fn receive(&mut self, media: Media) {
        if media.reset {
            *self = Self::default();
        }
        for (id, extras) in media.changes {
            self.rows.insert(id, extras);
        }
    }
}

impl App {
    fn media_scope(&self) -> Option<(&Environment, &str)> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        let env = self
            .environments
            .iter()
            .find(|e| e.id == *owner && e.access.read && e.status == Status::Connected)?;
        Some((env, id))
    }

    fn fetch_file(&self, file: &File) -> Option<async_channel::Receiver<Picked>> {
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

    fn thumbnail(&mut self, file: &File, cx: &Context<Self>) -> Option<Arc<gpui::Image>> {
        if let Some((_, image)) = self.media.thumbs.iter().find(|(id, _)| id == &file.id) {
            return image.clone();
        }
        if self.media.loading.len() >= 4
            || self.media.loading.contains(&file.id)
            || file.size > 10 * 1024 * 1024
            || !(file.mime.starts_with("image/") || file.mime.starts_with("video/"))
        {
            return None;
        }
        let rx = self.fetch_file(file)?;
        let lifetime = Rc::downgrade(&self.media.lifetime);
        let id = file.id.clone();
        self.media.loading.push(id.clone());
        cx.spawn(async move |this, cx| {
            let image = match rx.recv().await {
                Ok(file) if lifetime.upgrade().is_some() => {
                    native::thumbnail(&file).await.map(Arc::new)
                }
                _ => None,
            };
            let _ = this.update(cx, |app, cx| {
                if lifetime.upgrade().is_none() {
                    return;
                }
                app.media.loading.retain(|f| f != &id);
                app.media.thumbs.truncate(47);
                app.media.thumbs.push_front((id, image));
                cx.notify();
            });
        })
        .detach();
        None
    }

    fn remote_file(&self, url: &str) -> Option<async_channel::Receiver<Picked>> {
        let (env, thread) = self.media_scope()?;
        let (reply, rx) = async_channel::bounded(1);
        self.commands
            .try_send((
                env.id,
                Command::Media(
                    thread.into(),
                    Request::Remote {
                        epoch: env.access.epoch,
                        url: url.into(),
                        reply,
                    },
                ),
            ))
            .ok()?;
        Some(rx)
    }

    fn gallery_items(&mut self, index: usize) -> Vec<Item> {
        let Some(entry) = self.transcript.as_ref().and_then(|t| t.get(index)) else {
            return vec![];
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
            index,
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

    fn show_gallery(
        &mut self,
        index: usize,
        key: &str,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        let Some((env, _)) = self.media_scope() else {
            return false;
        };
        let epoch = env.access.epoch;
        let items = self.gallery_items(index);
        let Some(start) = items.iter().position(|i| i.key() == key) else {
            return false;
        };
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
                    if !app
                        .media_scope()
                        .is_some_and(|(e, _)| e.access.epoch == epoch)
                    {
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
                            app.remote_file(url)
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

    pub(super) fn markdown_image(
        &mut self,
        index: usize,
        block: usize,
        url: &str,
        alt: &str,
        width: f32,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let p = self.settings.prefs.appearance.palette();
        let url = url.to_owned();
        let cached = self.media.remote.iter().find(|(u, _)| u == &url);
        self.media.rendered.insert(url.clone());
        let evicted = self.media.evicted.contains(&url);
        let failed = matches!(cached, Some((_, None)));
        let mut button = div()
            .id(("markdown-image", block))
            .role(gpui::Role::Button)
            .aria_label(alt.to_owned())
            .rounded(px(10.))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();
        if let Some((_, Some(preview))) = cached {
            let scale = (width.clamp(1., 480.) / preview.width)
                .min(480. / preview.height)
                .min(1.);
            button = button
                .w(px(preview.width * scale))
                .h(px(preview.height * scale))
                .child(
                    gpui::img(preview.image.clone())
                        .size_full()
                        .object_fit(gpui::ObjectFit::Contain),
                );
        } else {
            button = button
                .w(px(width))
                .h(px(width / 1.3))
                .bg(rgb(p.panel))
                .text_color(rgb(p.muted))
                .child(if failed {
                    div().child(format!("{} {}", alt, self.local("Retry")))
                } else if evicted {
                    div().child(format!("{} {}", alt, self.local("Preview")))
                } else {
                    self.spinner(20., p.muted, cx)
                });
            if !failed
                && !evicted
                && self.media.loading.len() < 4
                && !self.media.loading.contains(&url)
                && let Some(rx) = self.remote_file(&url)
            {
                self.media.loading.push(url.clone());
                let scope = Rc::downgrade(&self.media.lifetime);
                let key = url.clone();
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
                        app.media.loading.retain(|k| k != &key);
                        if app.media.remote.len() >= 16
                            && let Some((old, _)) = app.media.remote.pop_back()
                        {
                            app.media.evicted.insert(old);
                        }
                        app.media.remote.push_front((key, preview));
                        if app.transcript.as_ref().is_some_and(|t| index < t.len()) {
                            app.scroll.remeasure_items(index..index + 1)
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        div().child(button.on_click(cx.listener(move |app, _, window, cx| {
            if failed || evicted {
                app.media.evicted.remove(&url);
                app.media.remote.retain(|(u, _)| u != &url);
                cx.notify()
            } else {
                app.show_gallery(index, &url, window, cx);
            }
        })))
    }

    pub(super) fn inline_html(
        &mut self,
        reference: &crate::html_artifact::Reference,
        width: f32,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let key = reference.attachment.to_string();
        let title = reference.title.clone();
        let height = reference.frame_height(width);
        let cached = self.media.documents.iter().find(|(id, _)| id == &key);
        let doc = cached.and_then(|(_, d)| d.clone());
        self.media.rendered.insert(key.clone());
        let evicted = self.media.evicted.contains(&key);
        let failed = cached.is_some() && doc.is_none();
        if cached.is_none()
            && !evicted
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
                    if app.media.documents.len() >= 6
                        && let Some((old, _)) = app.media.documents.pop_back()
                    {
                        app.media.evicted.insert(old);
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
        let selector = format!("view-attachment-{key}");
        let label = self.local(if failed {
            "Retry"
        } else if doc.is_some() || evicted {
            "Preview"
        } else {
            "Loading…"
        });
        div()
            .flex()
            .flex_col()
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(p.panel))
            .child(
                div()
                    .id(selector.clone())
                    .debug_selector(move || selector)
                    .role(gpui::Role::Button)
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .min_h(px(44.))
                    .child(crate::icons::Icon::Projects.sized_symbol("globe", 16., p.muted))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(div().text_color(rgb(p.accent)).child(label))
                    .on_click(cx.listener({
                        let doc = doc.clone();
                        move |app, _, window, cx| {
                            if let Some(doc) = &doc {
                                doc.open(window);
                            } else if failed || evicted {
                                app.media.evicted.remove(&key);
                                app.media.documents.retain(|(k, _)| k != &key);
                                cx.notify();
                            }
                        }
                    })),
            )
            .child(div().h(px(height)).flex_none().when_some(doc, |d, doc| {
                d.debug_selector(|| "inline-html".into())
                    .child(doc.element(height))
            }))
    }

    fn open_media(
        &mut self,
        file: File,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.media.opening.is_some() {
            return;
        }
        if file.mime.starts_with("image/") && self.show_gallery(index, &file.id, window, cx) {
            return;
        }
        let Some((env, _)) = self.media_scope() else {
            return;
        };
        let epoch = env.access.epoch;
        let lifetime = Rc::downgrade(&self.media.lifetime);
        let download = self.fetch_file(&file);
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
                    let ok = match picked {
                        Some(file) => native::preview(
                            window,
                            &file,
                            &app.local("Could not display file preview."),
                        ),
                        _ => false,
                    };
                    if !ok {
                        app.media.failed = Some(file.id);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn media_button(
        &mut self,
        file: File,
        index: usize,
        alone: bool,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let p = self.settings.prefs.appearance.palette();
        let image = self.thumbnail(&file, cx);
        let pictorial = pictorial(&file);
        let busy = self.media.opening.as_ref() == Some(&file.id);
        let failed = self.media.failed.as_ref() == Some(&file.id);
        let title = if busy {
            self.local("Loading…")
        } else if failed {
            self.local("Retry")
        } else {
            self.local("Open file")
        };
        let id = format!("view-attachment-{}", file.id);
        if pictorial {
            let loading = busy || (image.is_none() && self.media.loading.contains(&file.id));
            let (width, height) = if alone { (180., 140.) } else { (84., 84.) };
            return div().child(
                div()
                    .id(id.clone())
                    .debug_selector(move || id)
                    .role(gpui::Role::Button)
                    .aria_label(format!("{title} {}", file.name))
                    .relative()
                    .w(px(width))
                    .h(px(height))
                    .rounded(px(14.))
                    .overflow_hidden()
                    .bg(rgb(p.panel))
                    .flex()
                    .items_center()
                    .justify_center()
                    .map(|d| match image {
                        Some(image) => d.child(
                            gpui::img(image)
                                .size_full()
                                .object_fit(gpui::ObjectFit::Cover),
                        ),
                        None if loading => d,
                        None => d.child(
                            crate::icons::Icon::Projects.sized_symbol("photo", 20., p.muted),
                        ),
                    })
                    .when(loading, |d| {
                        d.child(
                            div()
                                .absolute()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(self.spinner(20., p.muted, cx)),
                        )
                    })
                    .when(failed, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .w_full()
                                .py(px(4.))
                                .flex()
                                .justify_center()
                                .bg(rgb(p.panel))
                                .text_size(px(12.))
                                .text_color(rgb(p.danger))
                                .child(title),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_media(file.clone(), index, window, cx)
                    })),
            );
        }
        div().min_w_0().child(
            div()
                .id(id.clone())
                .debug_selector(move || id)
                .role(gpui::Role::Button)
                .aria_label(format!("{title} {}", file.name))
                .flex()
                .flex_col()
                .rounded_lg()
                .bg(rgb(p.panel))
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .min_h(px(44.))
                        .px_2()
                        .gap_2()
                        .text_size(px(14.))
                        .child(crate::icons::Icon::Projects.sized_symbol("doc", 16., p.muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(p.text))
                                .child(file.name.clone()),
                        )
                        .child(
                            div()
                                .text_color(rgb(if failed { p.danger } else { p.accent }))
                                .child(title),
                        ),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_media(file.clone(), index, window, cx)
                })),
        )
    }

    pub(super) fn message_media(
        &mut self,
        index: usize,
        entry: &Entry,
        body: gpui::Div,
        cx: &Context<Self>,
    ) -> (Option<gpui::Div>, Option<gpui::Div>) {
        let extras = self.media.rows.get(&entry.id);
        let files = extras.map(|e| e.files.clone()).unwrap_or_default();
        let context = extras.map(|e| e.context.clone()).unwrap_or_default();
        let (pictures, others): (Vec<_>, Vec<_>) = files.into_iter().partition(pictorial);
        let quiet = extras.is_some_and(|e| e.only_files);
        let silent = quiet && others.is_empty() && context.trim().is_empty();
        let mut content = if quiet {
            div().flex().flex_col().gap_2()
        } else {
            let text = entry.text.clone();
            let select = cx.listener(move |_: &mut Self, _: &(), window, _| {
                artifact::select_text(window, &text);
            });
            body.relative().child(
                gpui::canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, Default::default()),
                    move |_, hit, window, _| {
                        window.on_mouse_event(
                            move |event: &gpui::LongPressEvent, phase, window, cx| {
                                if phase == gpui::DispatchPhase::Bubble
                                    && event.phase == gpui::TouchPhase::Started
                                    && hit.is_hovered_at(event.start_position, window)
                                {
                                    window.prevent_default();
                                    select(&(), window, cx);
                                }
                            },
                        )
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
        };
        let alone = pictures.len() == 1;
        let pictures: Vec<_> = pictures
            .into_iter()
            .map(|file| self.media_button(file, index, alone, cx))
            .collect();
        for file in others {
            content = content.child(self.media_button(file, index, false, cx));
        }
        if !context.trim().is_empty() {
            content = content.child(
                div()
                    .id("message-context")
                    .min_h(px(44.))
                    .flex()
                    .items_center()
                    .child(self.local("Context"))
                    .on_click(move |_, window, _| {
                        artifact::select_text(window, &context);
                    }),
            );
        }
        (
            (!pictures.is_empty()).then(|| div().flex().flex_wrap().gap(px(7.)).children(pictures)),
            (!silent).then_some(content),
        )
    }
}

fn pictorial(file: &File) -> bool {
    file.size <= 10 * 1024 * 1024
        && (file.mime.starts_with("image/") || file.mime.starts_with("video/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::draw;
    use serde_json::json;

    #[gpui::test]
    fn transcript_receives_only_the_selected_threads_files_and_html(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = async_channel::unbounded();
        let (app,cx)=cx.add_window_view(|window,cx|{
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
            let items = app.gallery_items(0);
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
