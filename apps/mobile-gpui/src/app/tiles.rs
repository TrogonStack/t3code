use super::*;
use crate::icons;
use crate::input::{Chip, ChipIcon};
use crate::net::uploads::{Files, Picked, Status as Upload};
use appearance::tint;
use gpui::{Div, ObjectFit, Stateful};
use std::{collections::HashMap, sync::Arc};

const PREVIEWS: usize = 24;
const WHITE: u32 = 0xffffff;

/// How the composer shows the files of its message.
#[derive(Default)]
pub(super) struct Shelf {
    /// The field has the keyboard, so the files stand above it at full size.
    pub(super) open: bool,
    /// Small tiles that fit next to the field when it does not.
    room: usize,
}

fn is_pictorial(file: &Picked) -> bool {
    file.mime.starts_with("image/") || is_video(file)
}

fn is_video(file: &Picked) -> bool {
    file.mime.starts_with("video/")
}

fn badge(text: String, icon: Div) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(1.75))
        .rounded_full()
        .bg(tint(0, 0.7))
        .px(px(3.5))
        .py(px(1.75))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(WHITE))
        .child(icon)
        .child(text)
}

pub(super) fn strip(id: String, tiles: Vec<Div>) -> Stateful<Div> {
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .flex_none()
        .overflow_x_scroll()
        .flex()
        .gap(px(8.75))
        .children(tiles)
}

pub(super) fn accent(kind: &str) -> u32 {
    match kind {
        "pull-request-draft" => 0x7f8793,
        "pull-request-closed" => 0xd55665,
        "video" => 0xd06217,
        "terminal" | "pull-request-open" => 0x009f6e,
        "element" | "preview-annotation" => 0xb87501,
        "review-comment" | "citation" | "pull-request-merged" => 0x8a70dd,
        "pull-request" => 0x7079e4,
        "skill" => 0xb261be,
        "thread" => 0x009c96,
        "environment" => 0x3f9a4f,
        "mention" => 0x0096af,
        "response" => 0x7f8793,
        _ => 0x0090cd,
    }
}

impl App {
    fn reference_looks(&self, text: &str) -> HashMap<String, Chip> {
        let palette = self.settings.prefs.appearance.palette();
        let files = || {
            let edit = self.queue.edit.iter().flat_map(|edit| &edit.files);
            self.draft.attachments.iter().chain(edit)
        };
        crate::quote::chips(text)
            .into_iter()
            .filter_map(|item| {
                let file = files().find(|file| file.reference.as_deref() == Some(item.id));
                let kind = match file {
                    Some(file) if is_video(file) => "video",
                    Some(file) if is_pictorial(file) => "image",
                    _ => item.kind,
                };
                let icon = match icons::reference(kind) {
                    Some((name, data)) => ChipIcon::Glyph(name, data),
                    None => ChipIcon::Picture(transcript::file_icon(&item.label)?),
                };
                Some((
                    item.id.to_owned(),
                    Chip {
                        icon,
                        color: transcript::chip_color(accent(kind), palette),
                        detail: file
                            .map(|file| message_files::readable_size(file.size))
                            .unwrap_or_default()
                            .into(),
                    },
                ))
            })
            .collect()
    }

    /// Opens a picture together with the others of the same message.
    pub(super) fn show_pictures(&self, file: &Picked, window: &Window) -> bool {
        let is_picture = |file: &&Picked| file.mime.starts_with("image/");
        if !is_picture(&file) {
            return false;
        }
        let edited = self.queue.edit.as_ref().map(|edit| &edit.files[..]);
        let drafts = [Some(&self.draft.attachments[..]), edited];
        let with_file = |files: &&[Arc<Picked>]| files.iter().any(|own| own.path == file.path);
        let pictures: Vec<&Picked> = match drafts.into_iter().flatten().find(with_file) {
            Some(files) => files.iter().map(Arc::as_ref).filter(is_picture).collect(),
            None => vec![file],
        };
        let start = pictures.iter().position(|own| own.path == file.path);
        let names: Vec<_> = pictures.iter().map(|own| own.name.clone()).collect();
        let Some(view) = start.and_then(|start| gallery::open(window, &names, start)) else {
            return false;
        };
        for (index, picture) in pictures.iter().enumerate() {
            view.provide(index, Some(&picture.path));
        }
        true
    }

    pub(super) fn fill_shelf(&mut self, window: &Window, cx: &mut Context<Self>) {
        let edit = self.queue.edit.as_ref();
        let field = edit.map_or(&self.input, |edit| &edit.field);
        self.shelf = Shelf {
            open: field.read(cx).focus_handle(cx).is_focused(window),
            room: if window.viewport_size().width >= px(524.) {
                3
            } else {
                1
            },
        };
        let field = field.clone();
        let looks = self.reference_looks(&field.read(cx).text());
        field.update(cx, |field, cx| field.set_looks(looks, cx));
        let files: Vec<_> = self
            .draft
            .attachments
            .iter()
            .chain(edit.into_iter().flat_map(|edit| &edit.files))
            .chain(self.answer_picks())
            .chain(self.comment_files())
            .filter(|file| is_pictorial(file))
            .take(PREVIEWS)
            .cloned()
            .collect();
        for file in files {
            self.waiting_thumbnail(&file, cx);
        }
    }

    /// Documents already stand in the text, so they get a tile only when they need attention.
    fn shelf_files(&self) -> Vec<(usize, &Arc<Picked>)> {
        let edit = self.queue.edit.as_ref();
        let files: &Files = edit.map_or(&self.draft.attachments, |edit| &edit.files);
        files
            .iter()
            .enumerate()
            .filter(|(_, file)| {
                edit.is_some()
                    || is_pictorial(file)
                    || file.reference.is_none()
                    || self.upload_status(file) == Upload::Failed
            })
            .collect()
    }

    pub(super) fn draft_tiles(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let online = self
            .composer_env()
            .is_some_and(|(env, _)| env.status == Status::Connected);
        let mut tiles: Vec<_> = self
            .shelf_files()
            .into_iter()
            .map(|(i, file)| {
                let status = online.then(|| self.upload_status(file));
                let badge = status.filter(|status| *status != Upload::Ready);
                let tile = self
                    .tile(file, format!("preview-attachment-{i}"), false, cx)
                    .when(badge.is_some() && !is_pictorial(file), |d| d.pb(px(14.)));
                let picked = file.clone();
                self.removable(
                    tile,
                    format!("remove-attachment-{i}"),
                    &file.name,
                    cx.listener(move |app, _, window, cx| {
                        app.remove_attachment(&picked, window, cx);
                    }),
                )
                .children(badge.map(|status| self.upload_badge(i, file, status, cx)))
            })
            .collect();
        let p = self.settings.prefs.appearance.palette();
        tiles.extend((0..self.draft.pasting).map(|_| {
            div().flex_none().child(
                div()
                    .id("preparing-image")
                    .debug_selector(|| "preparing-image".into())
                    .role(gpui::Role::ProgressIndicator)
                    .aria_label(self.local("Preparing pasted image"))
                    .size(px(72.))
                    .flex_none()
                    .rounded(px(16.))
                    .bg(rgb(p.subtle))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.spinner(20., p.muted, cx)),
            )
        }));
        (!tiles.is_empty()).then(|| strip("draft-attachments".into(), tiles))
    }

    pub(super) fn small_tiles(&self, cx: &Context<Self>) -> Option<Div> {
        let files = self.shelf_files();
        let hidden = files.len().saturating_sub(self.shelf.room);
        let tiles = files.iter().take(self.shelf.room);
        (!files.is_empty()).then(|| {
            div()
                .flex_none()
                .h(px(44.))
                .pl(px(3.5))
                .flex()
                .items_center()
                .gap(px(3.5))
                .children(
                    tiles.map(|(i, file)| {
                        self.tile(file, format!("preview-attachment-{i}"), true, cx)
                    }),
                )
                .when(hidden > 0, |d| {
                    let p = self.settings.prefs.appearance.palette();
                    d.child(
                        div()
                            .size(px(30.))
                            .rounded(px(7.))
                            .bg(rgb(p.subtle_strong))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(p.muted))
                            .child(format!("+{hidden}")),
                    )
                })
        })
    }

    fn upload_badge(
        &self,
        i: usize,
        file: &Arc<Picked>,
        status: Upload,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let danger = self.settings.prefs.appearance.palette().danger;
        let id = format!("retry-attachment-{i}");
        let corner = div().absolute().left(px(1.75)).bottom(px(1.75));
        let Upload::Uploading(percent) = status else {
            let picked = file.clone();
            let label = self
                .local("Retry uploading {name}")
                .replace("{name}", &file.name);
            return div()
                .id(id.clone())
                .debug_selector(|| id)
                .role(gpui::Role::Button)
                .aria_label(label)
                .absolute()
                .left_0()
                .bottom_0()
                .w_full()
                .h(px(44.))
                .occlude()
                .on_click(cx.listener(move |app, _, _, cx| app.retry_upload(&picked, cx)))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .bottom_0()
                        .size(px(72.))
                        .rounded(px(16.))
                        .border_2()
                        .border_color(rgb(danger)),
                )
                .child(corner.child(badge(self.local("Retry"), icons::refresh(10., WHITE))));
        };
        corner.id(id).child(badge(
            format!("{percent}%"),
            icons::feed("arrow.up", 10., WHITE),
        ))
    }

    pub(super) fn failed_upload_note(&self) -> Option<Div> {
        let p = self.settings.prefs.appearance.palette();
        self.has_failed_upload().then(|| {
            div()
                .debug_selector(|| "failed-upload".into())
                .flex()
                .items_center()
                .gap(px(5.25))
                .px(px(12.))
                .py(px(5.25))
                .text_size(px(13.))
                .line_height(px(17.))
                .text_color(rgb(p.warning))
                .child(icons::feed("exclamationmark.triangle", 13., p.warning))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.local("Retry or remove the failed attachment")),
                )
        })
    }

    /// `tile` with a button in its corner that takes the file out of the message.
    pub(super) fn removable(
        &self,
        tile: Stateful<Div>,
        id: String,
        name: &str,
        remove: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Div {
        div().relative().flex_none().child(tile).child(
            div()
                .id(id.clone())
                .debug_selector(|| id)
                .role(gpui::Role::Button)
                .aria_label(self.local("Remove {name}").replace("{name}", name))
                .absolute()
                .top(px(-2.))
                .right(px(-2.))
                .size(px(34.))
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .on_click(remove)
                .child(
                    div()
                        .size(px(22.))
                        .rounded_full()
                        .bg(tint(0, 0.55))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::composer_action("xmark", 9., WHITE)),
                ),
        )
    }

    pub(super) fn tile(
        &self,
        file: &Arc<Picked>,
        id: String,
        small: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let video = is_video(file);
        let (side, round) = if small { (30., 8.) } else { (72., 16.) };
        let centered = || div().flex().items_center().justify_center();
        let name = || {
            div()
                .w_full()
                .truncate()
                .text_center()
                .child(file.name.clone())
        };
        let picked = file.clone();
        centered()
            .id(id.clone())
            .debug_selector(|| id)
            .role(gpui::Role::Button)
            .aria_label(self.local("Open {name}").replace("{name}", &file.name))
            .relative()
            .flex_none()
            .size(px(side))
            .rounded(px(round))
            .bg(if video { tint(0, 0.8) } else { rgb(p.subtle) })
            .children(self.preview_of(file).map(|image| {
                gpui::img(image)
                    .size_full()
                    .rounded(px(round))
                    .object_fit(ObjectFit::Cover)
            }))
            .when(video, |d| {
                let (disc, play) = if small { (21., 15.) } else { (42., 24.) };
                d.child(
                    centered().absolute().size_full().child(
                        centered()
                            .size(px(disc))
                            .rounded_full()
                            .bg(tint(0, 0.45))
                            .child(icons::composer_action("play.fill", play, WHITE)),
                    ),
                )
                .when(!small, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .bottom_0()
                            .w_full()
                            .rounded_b(px(round))
                            .bg(tint(0, 0.55))
                            .px(px(7.))
                            .py(px(5.25))
                            .text_size(px(13.))
                            .line_height(px(17.))
                            .text_color(rgb(WHITE))
                            .child(div().w_full().truncate().child(file.name.clone())),
                    )
                })
            })
            .when(!is_pictorial(file), |d| {
                let icon = transcript::file_icon(&file.name);
                d.flex_col()
                    .gap(px(3.5))
                    .children(icon.map(|icon| {
                        gpui::img(icon)
                            .flex_none()
                            .size(px(if small { 15. } else { 22. }))
                    }))
                    .when(!small, |d| {
                        d.px(px(7.))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(p.text))
                            .child(name())
                    })
            })
            .on_click(cx.listener(move |app, _, window, cx| {
                app.preview_picked(&picked, window, cx);
            }))
    }
}
