use super::*;
use crate::icons;
use crate::net::{transcript::File, uploads::Picked};
use appearance::tint;
use gpui::{Div, ObjectFit, Stateful};
use std::sync::Arc;

const HAIRLINE: f32 = 1. / 3.;
const ROUND: f32 = 20.;
const GAP: f32 = 7.;
const LARGEST: f32 = 480.;
/// Width to height of a picture whose size is not known.
const UNKNOWN: f32 = 1.3;

/// A file of a message, either on the server or still waiting on this device.
#[derive(Clone)]
pub(super) enum Source {
    Sent(File),
    Waiting(Arc<Picked>),
}

impl Source {
    fn name(&self) -> &str {
        match self {
            Self::Sent(file) => &file.name,
            Self::Waiting(file) => &file.name,
        }
    }

    fn mime(&self) -> &str {
        match self {
            Self::Sent(file) => &file.mime,
            Self::Waiting(file) => &file.mime,
        }
    }

    fn size(&self) -> u64 {
        match self {
            Self::Sent(file) => file.size,
            Self::Waiting(file) => file.size,
        }
    }

    pub(super) fn id(&self) -> String {
        match self {
            Self::Sent(file) => file.id.clone(),
            Self::Waiting(file) => media::waiting_key(&file.name, file.size),
        }
    }

    fn is_video(&self) -> bool {
        self.mime().starts_with("video/")
    }

    pub(super) fn is_pictorial(&self) -> bool {
        self.is_known() && (self.mime().starts_with("image/") || self.is_video())
    }

    fn is_known(&self) -> bool {
        !matches!(self, Self::Sent(file) if !file.known)
    }

    fn describe(&self, unknown: String) -> String {
        let extension = self.name().rsplit_once('.').map(|(_, ext)| ext);
        let kind = if self.mime() == "application/pdf" {
            "PDF".to_owned()
        } else {
            extension
                .filter(|ext| {
                    (1..=8).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric())
                })
                .map(str::to_uppercase)
                .unwrap_or(unknown)
        };
        format!("{kind} · {}", readable_size(self.size()))
    }
}

/// Where the pictures of a message are shown.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Place {
    /// Above the bubble of the user, at most this wide.
    Above(f32),
    /// Inside the bubble of somebody else, exactly this wide.
    Inside(f32),
    /// Below the text of a reply, exactly this wide.
    Reply(f32),
}

pub(super) fn readable_size(bytes: u64) -> String {
    let kilobytes = bytes.div_ceil(1024);
    if bytes == 0 {
        "0 bytes".into()
    } else if kilobytes < 1024 {
        format!("{kilobytes} KB")
    } else {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    }
}

fn audio_detail(pattern: &str, size: u64) -> String {
    pattern.replace("{size}", &readable_size(size))
}

/// Left, top, width and height of each picture, and the height of them all.
fn collage(count: usize, width: f32) -> (f32, Vec<[f32; 4]>) {
    let half = (width - HAIRLINE) / 2.;
    if count == 3 {
        let (high, wide) = (192., (width - HAIRLINE) * 0.6);
        let (left, low) = (wide + HAIRLINE, (high - HAIRLINE) / 2.);
        let narrow = width - left;
        return (
            high,
            vec![
                [0., 0., wide, high],
                [left, 0., narrow, low],
                [left, low + HAIRLINE, narrow, low],
            ],
        );
    }
    let high = if count == 2 { 192. } else { 96. };
    let tiles = (0..count)
        .map(|index| {
            let left = if index % 2 == 0 { 0. } else { half + HAIRLINE };
            let alone = index % 2 == 0 && index + 1 == count;
            let top = (index / 2) as f32 * (high + HAIRLINE);
            [left, top, if alone { width } else { half }, high]
        })
        .collect();
    let rows = count.div_ceil(2) as f32;
    (rows * high + (rows - 1.) * HAIRLINE, tiles)
}

fn rounded<E: Styled>(element: E, [tl, tr, bl, br]: [f32; 4]) -> E {
    element
        .rounded_tl(px(tl))
        .rounded_tr(px(tr))
        .rounded_bl(px(bl))
        .rounded_br(px(br))
}

fn outline(radius: f32, p: appearance::Palette) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .rounded(px(radius))
        .border_1()
        .border_color(rgb(p.line))
}

impl App {
    /// Puts the files of a message where the message is shown: what stands
    /// outside of its text, and the text with everything that stays with it.
    pub(super) fn with_files(
        &mut self,
        files: Vec<Source>,
        body: Option<Div>,
        row: &SharedString,
        place: Place,
        cx: &Context<Self>,
    ) -> (Option<Div>, Option<Div>) {
        let (pictures, plain): (Vec<_>, Vec<_>) = files.into_iter().partition(Source::is_pictorial);
        let above = matches!(place, Place::Above(_));
        let alone = above && body.is_none() && pictures.is_empty();
        let pictures = self.pictures(pictures, row, place, cx);
        let cards: Vec<_> = plain
            .into_iter()
            .map(|file| self.file_card(file, row, alone, cx))
            .collect();
        let bare = cards.is_empty();
        let stack = |parts: Vec<Div>, gap: f32| {
            (!parts.is_empty()).then(|| div().flex().flex_col().gap(px(gap)).children(parts))
        };
        let inner = || div().min_w_0().flex().flex_col().gap(px(GAP));
        match place {
            Place::Above(_) if alone => (stack(cards, 0.).map(|d| d.items_end()), None),
            Place::Above(_) if bare => (pictures, body),
            Place::Above(_) => (pictures, Some(inner().children(cards).children(body))),
            Place::Reply(_) => {
                let parts = pictures.into_iter().chain(cards).collect();
                (stack(parts, 0.), body)
            }
            Place::Inside(_) if bare && pictures.is_none() => (None, body),
            Place::Inside(_) => {
                let inner = inner().children(pictures).children(cards).children(body);
                (None, Some(inner))
            }
        }
    }

    fn pictures(
        &mut self,
        files: Vec<Source>,
        row: &SharedString,
        place: Place,
        cx: &Context<Self>,
    ) -> Option<Div> {
        if files.is_empty() {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        let together = files.len() > 1 && !files.iter().any(Source::is_video);
        if let Place::Above(most) = place
            && together
        {
            let width = most.min(320.);
            let (height, tiles) = collage(files.len(), width);
            let tiles: Vec<_> = files
                .into_iter()
                .zip(tiles)
                .map(|(file, [left, top, wide, high])| {
                    let (right, bottom) = (left + wide > width - 0.1, top + high > height - 0.1);
                    let corner = |outer: bool| if outer { ROUND } else { 0. };
                    let corners = [
                        corner(left == 0. && top == 0.),
                        corner(right && top == 0.),
                        corner(left == 0. && bottom),
                        corner(right && bottom),
                    ];
                    self.picture(file, row, corners, ObjectFit::Cover, place, cx)
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(wide))
                        .h(px(high))
                })
                .collect();
            return Some(
                div()
                    .debug_selector(|| "collage".into())
                    .relative()
                    .w(px(width))
                    .h(px(height))
                    .rounded(px(ROUND))
                    .bg(rgb(p.line))
                    .children(tiles)
                    .child(outline(ROUND, p)),
            );
        }
        let shown: Vec<_> = files
            .into_iter()
            .map(|file| self.single_picture(file, row, place, cx))
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(if matches!(place, Place::Reply(_)) {
                    5.25
                } else {
                    GAP
                }))
                .when(matches!(place, Place::Above(_)), |d| d.items_end())
                .children(shown),
        )
    }

    fn single_picture(
        &mut self,
        file: Source,
        row: &SharedString,
        place: Place,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        if file.is_video() {
            return self.video(file, place, cx);
        }
        let natural = self.media.size(&file.id());
        let (width, height, radius, fit) = match place {
            Place::Above(most) => {
                let (width, height) = match natural {
                    Some((wide, high)) => {
                        let scale = (most.min(LARGEST) / wide).min(LARGEST / high).min(1.);
                        (wide * scale, high * scale)
                    }
                    None => (most.min(LARGEST), most.min(LARGEST) / UNKNOWN),
                };
                (width, height, ROUND, ObjectFit::Contain)
            }
            Place::Reply(width) => (width, width / UNKNOWN, 18., ObjectFit::Cover),
            Place::Inside(width) => (width, width / UNKNOWN, 14., ObjectFit::Cover),
        };
        let tile = self.picture(file, row, [radius; 4], fit, place, cx);
        div()
            .flex_none()
            .relative()
            .w(px(width))
            .h(px(height))
            .child(tile.size_full())
            .when(matches!(place, Place::Above(_)), |d| {
                d.child(outline(radius, p))
            })
    }

    fn video(&mut self, file: Source, place: Place, cx: &Context<Self>) -> Div {
        let (width, radius) = match place {
            Place::Above(most) => (most.min(320.), ROUND),
            Place::Reply(most) => (most.min(224.), 14.),
            Place::Inside(width) => (width, 14.),
        };
        let (poster, target) = match &file {
            Source::Sent(file) => (
                self.thumbnail(file, cx),
                Some(link_menu::Target::Sent(file.clone())),
            ),
            Source::Waiting(file) => (self.waiting_thumbnail(file, cx), None),
        };
        let name = file.name().to_owned();
        self.video_tile(
            clips::Tile {
                clip: clips::Clip::File(file),
                name,
                width,
                radius,
                poster,
                target,
            },
            cx,
        )
    }

    fn picture(
        &mut self,
        file: Source,
        row: &SharedString,
        corners: [f32; 4],
        fit: ObjectFit,
        place: Place,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let image = match &file {
            Source::Sent(file) => self.thumbnail(file, cx),
            Source::Waiting(file) => self.waiting_thumbnail(file, cx),
        };
        let key = file.id();
        let label = self.local("Open {name}").replace("{name}", file.name());
        let failed = self.media.failed(&key);
        let loading = self.media.opens(&key) || (image.is_none() && self.media.loads(&key));
        let ink = p.muted;
        let backdrop = match place {
            Place::Reply(_) => rgb(p.subtle_strong),
            _ => tint(p.bubble_text, 0.15),
        };
        let blank = image.is_none() && !loading;
        let selector = format!("view-attachment-{key}");
        let row = row.clone();
        rounded(div(), corners)
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .role(gpui::Role::Button)
            .aria_label(label)
            .bg(backdrop)
            .flex()
            .items_center()
            .justify_center()
            .children(image.map(|image| {
                rounded(gpui::img(image), corners)
                    .size_full()
                    .object_fit(fit)
            }))
            .when(blank, |d| {
                d.child(icons::Icon::Projects.sized_symbol("photo", 20., ink))
            })
            .when(loading, |d| {
                d.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(self.spinner(20., ink, cx)),
                )
            })
            .when(failed, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(GAP))
                        .left(px(GAP))
                        .px(px(7.))
                        .py(px(3.5))
                        .rounded(px(3.5))
                        .bg(rgb(p.card))
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .text_color(rgb(p.danger))
                        .child(self.local("Retry")),
                )
            })
            .on_click(cx.listener(move |app, _, window, cx| {
                app.open_source(&file, &row, window, cx);
            }))
    }

    /// `alone` cards stand outside of a bubble and offer to save the file.
    fn file_card(&self, file: Source, row: &SharedString, alone: bool, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        if !file.is_known() {
            return self.unknown_file(&file);
        }
        let key = file.id();
        let busy = self.media.opens(&key);
        let audio = clips::Kind::of(file.name(), file.mime()) == Some(clips::Kind::Audio);
        let name = file.name().to_owned();
        let detail = if audio {
            audio_detail(&self.local("Audio · {size}"), file.size())
        } else {
            file.describe(self.local("File"))
        };
        let download = self.local("Download {name}").replace("{name}", &name);
        let (open, save, row) = (file.clone(), file.clone(), row.clone());
        let held = file.clone();
        let app = cx.weak_entity();
        let head = div()
            .flex()
            .items_center()
            .child(
                self.file_head(key.clone(), name, detail, busy, cx)
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.open_source(&open, &row, window, cx);
                    })),
            )
            .when(alone && !audio, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("save-attachment-{key}")))
                        .debug_selector(move || format!("save-attachment-{key}"))
                        .role(gpui::Role::Button)
                        .aria_label(download)
                        .flex_none()
                        .w(px(38.5))
                        .min_h(px(38.5))
                        .mr(px(3.5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::reorder(false, p.muted))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.share_source(&save, window, cx);
                        })),
                )
            });
        let head = link_menu::on_hold_first(head, move |_, window, cx| {
            app.update(cx, |app, cx| app.share_source(&held, window, cx))
                .is_ok()
        });
        self.file_frame().child(head).when(audio, |d| {
            d.child(self.audio_controls(clips::Clip::File(file), cx))
        })
    }

    pub(super) fn file_frame(&self) -> Div {
        let p = self.settings.prefs.appearance.palette();
        div()
            .w(px(280.))
            .max_w_full()
            .rounded(px(10.5))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.card))
            .text_color(rgb(p.text))
    }

    /// The part of a file's card that names the file and opens it.
    pub(super) fn file_head(
        &self,
        key: String,
        name: String,
        detail: String,
        busy: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let selector = format!("view-attachment-{key}");
        let icon = transcript::file_icon(&name);
        let text = |size: f32, line: f32| {
            div()
                .text_size(px(size))
                .line_height(px(line))
                .text_ellipsis()
        };
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .role(gpui::Role::Button)
            .aria_label(self.local("Open {name}").replace("{name}", &name))
            .flex_1()
            .min_w_0()
            .p(px(10.5))
            .flex()
            .items_center()
            .gap(px(10.5))
            .child(
                div()
                    .flex_none()
                    .w(px(35.))
                    .h(px(42.))
                    .rounded(px(7.))
                    .bg(rgb(p.subtle))
                    .flex()
                    .items_center()
                    .justify_center()
                    .map(|d| {
                        if busy {
                            d.child(self.spinner(20., p.muted, cx))
                        } else {
                            d.children(icon.map(|icon| gpui::img(icon).size(px(26.))))
                        }
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.5))
                    .child(
                        text(14., 19.)
                            .font_weight(crate::MEDIUM)
                            .line_clamp(2)
                            .child(name),
                    )
                    .child(
                        text(13., 17.)
                            .text_color(rgb(p.muted))
                            .truncate()
                            .child(detail),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .child(icons::feed("chevron.right", 12., p.muted)),
            )
    }

    fn unknown_file(&self, file: &Source) -> Div {
        div()
            .py(px(3.5))
            .flex()
            .items_center()
            .gap(px(7.))
            .children(transcript::file_icon(file.name()).map(|icon| gpui::img(icon).size(px(16.))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .truncate()
                    .child(file.name().to_owned()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_collage_fills_its_width_without_overlaps() {
        for count in 2..8 {
            let (height, tiles) = collage(count, 320.);
            assert_eq!(tiles.len(), count);
            let area: f32 = tiles.iter().map(|[_, _, w, h]| w * h).sum();
            assert!(area > 319. * (height - 2.) && area <= 320. * height);
            for [left, top, wide, high] in tiles {
                assert!(left + wide < 320.01 && top + high < height + 0.01);
            }
        }
    }
}
