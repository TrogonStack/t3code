//! Pictures of the workspace.
use super::bridge::{Event, Listener, Picture};
use super::preview::File;
use super::viewer::Viewer;
use super::*;
use gpui::{ObjectFit, Pixels, Task};

/// The longest side of the picture on the screen. The full screen preview has all of it.
const LONGEST: f32 = 2400.;
const MOVING: u64 = 8 * 1024 * 1024;

pub(super) struct Photo {
    pub(super) view: Listener,
    picture: Option<Picture>,
    failed: bool,
    _decode: Task<()>,
}

impl Photo {
    pub(super) fn new(file: File, cx: &Context<App>) -> Self {
        let view = Listener::new(cx);
        let id = view.id;
        let _decode = cx.spawn(async move |app, cx| {
            let whole = file.mime == "image/gif" && file.size <= MOVING;
            let small = if whole {
                None
            } else {
                draft::attachments::media::thumbnail(&file, LONGEST).await
            };
            let image = match small {
                Some(image) => Some(image),
                None => {
                    let read = async move {
                        let format = gpui::ImageFormat::from_mime_type(&file.mime)?;
                        let bytes = std::fs::read(&file.path).ok()?;
                        Some(gpui::Image::from_bytes(format, bytes))
                    };
                    cx.background_executor().spawn(read).await
                }
            };
            match image {
                Some(image) => show(image, id, app, cx).await,
                None => {
                    app.update(cx, |app, cx| app.file_event(id, Event::Shown(None), cx))
                        .ok();
                }
            }
        });
        Self {
            view,
            picture: None,
            failed: false,
            _decode,
        }
    }

    pub(super) fn receive(&mut self, event: Event) {
        if let Event::Shown(picture) = event {
            self.failed = picture.is_none();
            self.picture = picture;
        }
    }
}

/// Decodes off the main thread and hands the picture to the view `id`.
pub(super) async fn show(
    image: gpui::Image,
    id: u64,
    app: gpui::WeakEntity<App>,
    cx: &mut gpui::AsyncApp,
) {
    let svg = cx.update(|cx| cx.svg_renderer());
    let decode = async move { image.to_image_data(svg).ok() };
    let picture = cx.background_executor().spawn(decode).await.map(Picture);
    app.update(cx, |app, cx| app.file_event(id, Event::Shown(picture), cx))
        .ok();
}

impl App {
    fn open_picture(&mut self, window: &Window) {
        let Some(viewer) = self.files.viewer() else {
            return;
        };
        let Some(file) = &viewer.picked else {
            return;
        };
        if let Some(view) = gallery::open(window, std::slice::from_ref(&file.name), 0) {
            view.provide(0, Some(&file.path));
        }
    }

    pub(super) fn photo_view(
        &self,
        viewer: &Viewer,
        photo: Option<&Photo>,
        top: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let page = div()
            .size_full()
            .pt(top + px(14.))
            .px(px(14.))
            .pb(motion::bottom_inset(window, cx) + px(14.))
            .bg(rgb(p.subtle));
        if photo.is_some_and(|photo| photo.failed) {
            return page
                .bg(rgb(p.card))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(
                    text(14., 20., p.text)
                        .font_weight(FontWeight::BOLD)
                        .child(self.local("Image unavailable")),
                )
                .child(
                    text(12., 17., p.muted)
                        .mt(px(3.5))
                        .text_center()
                        .child(self.local("The image could not be rendered.")),
                )
                .into_any_element();
        }
        let Some(picture) = photo.and_then(|photo| photo.picture.as_ref()) else {
            return page
                .child(self.file_loading("Preparing image preview...", cx))
                .into_any_element();
        };
        let name = viewer.heading("").0;
        let label = self
            .local("Open full-screen preview of {name}")
            .replace("{name}", &name);
        let body = div()
            .size_full()
            .child(picture.element().size_full().object_fit(ObjectFit::Contain));
        page.child(
            self.hold_file(body, cx)
                .id("file-picture")
                .role(gpui::Role::Button)
                .aria_label(label)
                .on_click(cx.listener(|app, _, window, _| app.open_picture(window))),
        )
        .into_any_element()
    }
}
