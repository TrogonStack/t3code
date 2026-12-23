//! Drawing the rows of a comparison. Only the rows on screen reach this file.
use super::{
    patch::{Change, Kind, Line, cut_note},
    place::Quoted,
    view::{ROW, Row},
};
use crate::app::draft::syntax::{Span, token_style};
use crate::app::*;
use crate::icons;
use gpui::{
    AnyElement, Bounds, ContentMask, Div, Hsla, LineCap, LineJoin, PathBuilder, PathStyle, Pixels,
    StrokeOptions, TextAlign, TextRun, canvas, fill, linear_color_stop, linear_gradient, point,
    size,
};
use std::ops::Range;

pub(super) const HEAD: f32 = 56.;
const NOTE: f32 = 44.;
const COMMENT: f32 = 124.;
/// The change bar and the line numbers, which stay when the code scrolls sideways.
const GUTTER: f32 = 50.;
pub(super) const CODE: f32 = GUTTER + 7.;
const BAR: f32 = 4.;
const SIZE: f32 = 12.;
pub(super) const SMALL: f32 = 11.;
/// Longer lines are drawn in parts of `STEP` letters.
const LONG: usize = 512;
const STEP: usize = 128;

pub(super) const ADDED: u32 = 0x00cab1;
pub(super) const DELETED: u32 = 0xff2e3f;

#[derive(Clone, Copy)]
pub(in crate::app) struct Look {
    pub mono: &'static str,
    pub ui: &'static str,
    pub p: appearance::Palette,
}

impl Look {
    pub fn change(self, change: Change) -> (Option<u32>, u32) {
        let pick = |on_light, on_dark| if self.p.light { on_light } else { on_dark };
        match change {
            Change::Same => (None, self.p.muted),
            Change::Added => (Some(pick(0xe5f8f5, 0x0d2f28)), self.added()),
            Change::Deleted => (Some(pick(0xffe6e7, 0x391415)), self.deleted()),
        }
    }

    fn added(self) -> u32 {
        if self.p.light { 0x199f43 } else { 0x5ecc71 }
    }

    fn deleted(self) -> u32 {
        if self.p.light { 0xd52c36 } else { 0xff6762 }
    }

    /// The width of one letter of the code.
    pub fn letter(self, window: &Window) -> f32 {
        self.width("0", SIZE, FontWeight::NORMAL, window)
    }

    pub fn width(self, text: &str, size: f32, weight: FontWeight, window: &Window) -> f32 {
        let run = self.run(text.len(), weight, 0);
        Self::measure(text, size, run, window)
    }

    /// The width of text in the header of a file.
    pub fn head_width(self, text: &str, size: f32, window: &Window) -> f32 {
        let mut run = self.run(text.len(), FontWeight::SEMIBOLD, 0);
        run.font.family = self.ui.into();
        Self::measure(text, size, run, window)
    }

    fn measure(text: &str, size: f32, run: TextRun, window: &Window) -> f32 {
        let line = window
            .text_system()
            .layout_line(text, px(size), &[run], None);
        f32::from(line.width)
    }

    fn run(self, len: usize, weight: FontWeight, color: u32) -> TextRun {
        TextRun {
            len,
            font: gpui::Font {
                weight,
                ..gpui::font(self.mono)
            },
            color: rgb(color).into(),
            ..Default::default()
        }
    }

    pub fn runs(self, text: &str, range: &Range<usize>, spans: &[Span]) -> Vec<TextRun> {
        let quiet = cut_note(text).unwrap_or(text.len());
        let mut runs = vec![];
        let mut at = range.start;
        let mut push = |to: usize, token: Option<usize>, at: &mut usize| {
            let to = to.min(range.end);
            if to <= *at {
                return;
            }
            let mut run = self.run(to - *at, FontWeight::NORMAL, self.p.code_text);
            if let Some(style) = token.and_then(|token| token_style(token, self.p.light)) {
                run.color = style.color.unwrap_or(run.color);
            }
            runs.push(run);
            *at = to;
        };
        for (span, token) in spans {
            if span.start >= quiet {
                break;
            }
            push(span.start.max(range.start), None, &mut at);
            push(span.end.min(quiet), Some(*token), &mut at);
        }
        push(quiet.max(range.start), None, &mut at);
        push(text.len(), None, &mut at);
        if range.end > quiet
            && let Some(last) = runs.last_mut()
        {
            last.color = rgb(self.p.muted).into();
        }
        runs
    }
}

/// The bar at the left edge: solid for added lines, striped for deleted ones.
pub(in crate::app) fn change_bar(
    change: Change,
    wide: f32,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let (color, tall, step) = match change {
        Change::Same => return,
        Change::Added => (ADDED, bounds.size.height, bounds.size.height),
        Change::Deleted => (DELETED, px(1.), px(2.)),
    };
    let mut y = px(0.);
    while y < bounds.size.height {
        let place = Bounds::new(bounds.origin + point(px(0.), y), size(px(wide), tall));
        window.paint_quad(fill(place, rgb(color)));
        y += step;
    }
}

struct Code {
    look: Look,
    line: Line,
    spans: Vec<Span>,
    x: f32,
    selected: bool,
}

impl Code {
    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut gpui::App) {
        let Self { look, line, .. } = &self;
        let high = bounds.size.height;
        change_bar(line.change, BAR, bounds, window);
        if self.selected {
            let bar = Bounds::new(bounds.origin, size(px(BAR), high));
            window.paint_quad(fill(bar, rgb(look.p.text).opacity(0.95)));
        }
        if let Some(number) = line.number() {
            let number = SharedString::from(number.to_string());
            let (_, color) = look.change(line.change);
            let run = look.run(number.len(), FontWeight::NORMAL, color);
            let text = window
                .text_system()
                .shape_line(number, px(SMALL), &[run], None);
            let origin = bounds.origin + point(px(GUTTER - 7.) - text.width, px(0.));
            let _ = text.paint(origin, high, TextAlign::Left, None, window, cx);
        }
        let shown = line.shown();
        if shown.is_empty() {
            return;
        }
        let area = Bounds::from_corners(
            bounds.origin + point(px(GUTTER), px(0.)),
            bounds.bottom_right(),
        );
        let (range, left) = if shown.len() > LONG {
            let letter = look.letter(window).max(1.);
            let first = ((self.x / letter) as usize / STEP) * STEP;
            let last = first + (f32::from(area.size.width) / letter) as usize + 2 * STEP;
            let byte = |column: usize| {
                let mut letters = shown.char_indices().skip(column);
                letters.next().map_or(shown.len(), |(at, _)| at)
            };
            (byte(first)..byte(last), first as f32 * letter)
        } else {
            (0..shown.len(), 0.)
        };
        let Some(part) = shown.get(range.clone()).filter(|part| !part.is_empty()) else {
            return;
        };
        let runs = look.runs(shown, &range, &self.spans);
        let text = window
            .text_system()
            .shape_line(part.to_owned().into(), px(SIZE), &runs, None);
        let origin = bounds.origin + point(px(CODE + left - self.x), px(0.));
        window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
            let tall = px(14.3);
            for word in &line.changed {
                let within = |at: usize| at.clamp(range.start, range.end) - range.start;
                let (start, end) = (within(word.start), within(word.end));
                if start >= end {
                    continue;
                }
                let (start, end) = (text.x_for_index(start), text.x_for_index(end));
                let from = origin + point(start, (high - tall) / 2.);
                let color = match line.change {
                    Change::Deleted => DELETED,
                    _ => ADDED,
                };
                let mark = fill(
                    Bounds::new(from, size(end - start, tall)),
                    appearance::tint(color, 0.28),
                );
                window.paint_quad(mark.corner_radii(px(3.)));
            }
            let _ = text.paint(origin, high, TextAlign::Left, None, window, cx);
        });
    }
}

fn hairline(color: impl Into<Hsla>) -> Div {
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .w_full()
        .h(px(0.5))
        .bg(color.into())
}

/// The arrow that folds a file.
fn disclosure(folded: bool, color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |area, _, window, _| {
            let stroke = StrokeOptions {
                line_width: 2.,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..StrokeOptions::default()
            };
            let mut path = PathBuilder::stroke(px(2.)).with_style(PathStyle::Stroke(stroke));
            let at = |x: f32, y: f32| {
                point(
                    area.left() + area.size.width * x,
                    area.top() + area.size.height * y,
                )
            };
            let points = if folded {
                [(0.4, 0.28), (0.6, 0.5), (0.4, 0.72)]
            } else {
                [(0.28, 0.42), (0.5, 0.62), (0.72, 0.42)]
            };
            path.move_to(at(points[0].0, points[0].1));
            path.line_to(at(points[1].0, points[1].1));
            path.line_to(at(points[2].0, points[2].1));
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .flex_none()
    .size(px(20.))
}

/// Fades the ends of a file name that is longer than its place.
fn name_fades(name: String, moved: f32, look: Look) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |area, _, window, _| {
            let room = f32::from(area.size.width);
            let most = look.head_width(&name, SMALL, window) - room;
            let wide = px((room / 3.).min(28.));
            let mut fade = |left: Pixels, from: f32, to: f32| {
                let back = |alpha| rgb(look.p.code_bg).alpha(alpha);
                window.paint_quad(fill(
                    Bounds::new(point(left, area.top()), size(wide, area.size.height)),
                    linear_gradient(
                        90.,
                        linear_color_stop(back(from), 0.),
                        linear_color_stop(back(to), 1.),
                    ),
                ));
            };
            if most > 0. && moved > 0.5 {
                fade(area.left(), 1., 0.);
            }
            if moved < most - 0.5 {
                fade(area.right() - wide, 0., 1.);
            }
        },
    )
    .absolute()
    .inset_0()
}

fn centered(side: f32) -> Div {
    div()
        .flex_none()
        .size(px(side))
        .flex()
        .items_center()
        .justify_center()
}

impl App {
    pub(super) fn review_look(&self) -> Look {
        let prefs = &self.settings.prefs.appearance;
        Look {
            mono: prefs.mono(),
            ui: prefs.font(),
            p: prefs.palette(),
        }
    }

    pub(super) fn review_row_height(&self, row: Row) -> f32 {
        let view = &self.review.view;
        match row {
            Row::Top => view.inset,
            Row::End => view.below,
            Row::Head(_) => HEAD,
            Row::Hunk(..) | Row::Line(..) => ROW,
            Row::Note(..) => NOTE,
            Row::Comment(block, at) => {
                let one = view.blocks.get(block).and_then(|one| one.comments.get(at));
                if one.is_some_and(|one| view.folded_comments.contains(&one.id)) {
                    NOTE
                } else {
                    COMMENT
                }
            }
        }
    }

    pub(super) fn review_row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let Some(&row) = self.review.view.rows.get(index) else {
            return div().into_any_element();
        };
        let high = px(self.review_row_height(row));
        let shell = div().w_full().h(high);
        let shown = match row {
            Row::Top | Row::End => None,
            Row::Head(block) => self.review_head(block, false, cx),
            Row::Hunk(block, at) => self.review_hunk(block, at),
            Row::Line(block, at) => self.review_line(block, at, cx),
            Row::Note(block, at) => self.review_note(block, at),
            Row::Comment(block, at) => self.review_comment_card(block, at, cx),
        };
        shell.children(shown).into_any_element()
    }

    fn review_hunk(&self, block: usize, at: usize) -> Option<AnyElement> {
        let look = self.review_look();
        let block = self.review.view.blocks.get(block)?;
        let file = self.review_slot()?.files().get(block.index)?;
        Some(
            div()
                .size_full()
                .bg(rgb(look.p.subtle_strong))
                .pl(px(GUTTER))
                .child(
                    div().size_full().overflow_hidden().child(
                        div()
                            .relative()
                            .left(px(CODE - GUTTER - block.x))
                            .whitespace_nowrap()
                            .font_family(look.mono)
                            .text_size(px(SMALL))
                            .line_height(px(ROW))
                            .font_weight(crate::MEDIUM)
                            .text_color(rgb(look.p.text))
                            .child(file.hunks.get(at)?.text.clone()),
                    ),
                )
                .into_any_element(),
        )
    }

    fn review_line(&self, block_at: usize, at: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let look = self.review_look();
        let review = &self.review;
        let block = review.view.blocks.get(block_at)?;
        let file = self.review_slot()?.files().get(block.index)?;
        let line = file.lines.get(at)?.clone();
        let colors = review.view.colors.get(&block.mark);
        let code = Code {
            look,
            spans: colors
                .and_then(|colors| colors.get(at))
                .cloned()
                .unwrap_or_default(),
            x: block.x,
            selected: review
                .selection
                .as_ref()
                .is_some_and(|selection| selection.covers(block, at)),
            line,
        };
        let (back, _) = look.change(code.line.change);
        let row = div()
            .id(("review-line", (block_at << 32) | at))
            .debug_selector(move || format!("review-line-{block_at}-{at}"))
            .size_full()
            .when_some(back, |d, back| d.bg(rgb(back)))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| code.paint(bounds, window, cx),
                )
                .size_full(),
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                app.tap_review_line(block_at, at, window, cx);
            }));
        let hold = cx.listener(move |app, _: &(), _, cx| app.hold_review_line(block_at, at, cx));
        Some(media::on_hold(div().size_full().child(row), hold).into_any_element())
    }

    fn review_note(&self, block: usize, at: usize) -> Option<AnyElement> {
        let look = self.review_look();
        let note = self.review.view.blocks.get(block)?.notes.get(at)?;
        Some(
            div()
                .relative()
                .size_full()
                .bg(rgb(look.p.code_bg))
                .pl(px(12.))
                .pr(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icons::feed("exclamationmark.circle", 16., look.p.muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(look.mono)
                        .text_size(px(SMALL))
                        .font_weight(crate::MEDIUM)
                        .text_color(rgb(look.p.muted))
                        .child(self.local(note)),
                )
                .child(hairline(rgb(look.p.line).opacity(0.65)))
                .into_any_element(),
        )
    }

    fn review_comment_card(
        &self,
        block: usize,
        at: usize,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let look = self.review_look();
        let view = &self.review.view;
        let comment: &Quoted = view.blocks.get(block)?.comments.get(at)?;
        let folded = view.folded_comments.contains(&comment.id);
        let id = comment.id.clone();
        let chevron = if folded {
            "chevron.right"
        } else {
            "chevron.down"
        };
        let title = self
            .local("Comment on {range}")
            .replace("{range}", &self.range_words(&comment.label));
        let card = div()
            .id(("review-comment", (block << 32) | at))
            .debug_selector(move || format!("review-comment-{at}"))
            .role(gpui::Role::Button)
            .aria_label(title.clone())
            .size_full()
            .overflow_hidden()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(look.p.line).opacity(0.85))
            .bg(rgb(look.p.code_bg))
            .px(px(10.))
            .child(
                div()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(centered(16.).child(icons::feed(chevron, 12., look.p.muted)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(look.mono)
                            .text_size(px(SMALL))
                            .font_weight(crate::MEDIUM)
                            .text_color(rgb(look.p.muted))
                            .child(title),
                    ),
            )
            .when(!folded, |d| {
                d.child(
                    div()
                        .px(px(8.))
                        .pt(px(8.))
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(rgb(look.p.code_text))
                        .line_clamp(3)
                        .text_ellipsis()
                        .child(comment.text.clone()),
                )
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                let folded = &mut app.review.view.folded_comments;
                if !folded.remove(&id) {
                    folded.insert(id.clone());
                }
                let view = &app.review.view;
                if let Some(row) = view
                    .rows
                    .iter()
                    .position(|row| *row == Row::Comment(block, at))
                {
                    view.list.remeasure_items(row..row + 1);
                }
                cx.notify();
            }));
        Some(
            div()
                .size_full()
                .bg(rgb(look.p.code_bg))
                .px(px(8.))
                .py(px(5.))
                .child(card)
                .into_any_element(),
        )
    }

    /// The name of a file with its counts. `held` is the copy that stays at the top.
    pub(super) fn review_head(
        &self,
        block_at: usize,
        held: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let look = self.review_look();
        let p = look.p;
        let block = self.review.view.blocks.get(block_at)?;
        let file = self.review_slot()?.files().get(block.index)?;
        let id = |part: &str| {
            let copy = if held { "held-" } else { "" };
            format!("review-{copy}{part}-{block_at}")
        };
        let color = match file.kind {
            Kind::New => look.added(),
            Kind::Deleted => look.deleted(),
            _ => p.text,
        };
        let icon = match file.kind {
            Kind::Renamed | Kind::RenamedEdited => centered(20.)
                .child(icons::feed("chevron.right", 12., color).mr(px(-5.)))
                .child(icons::feed("chevron.right", 12., color)),
            _ => centered(20.)
                .rounded(px(6.))
                .border_2()
                .border_color(rgb(color))
                .child(div().size(px(6.)).rounded_full().bg(rgb(color))),
        };
        let count = |sign: &str, count: u64, color: u32| {
            (count > 0).then(|| {
                div()
                    .flex_none()
                    .text_color(rgb(color))
                    .child(format!("{sign}{}", self.local_number(count)))
            })
        };
        let name = file.shown_name();
        let toggle_label = if block.folded { "Expand" } else { "Collapse" };
        Some(
            div()
                .relative()
                .size_full()
                .bg(rgb(p.code_bg))
                .flex()
                .items_center()
                .font_family(look.ui)
                .text_size(px(SMALL))
                .font_weight(FontWeight::SEMIBOLD)
                .child(
                    div()
                        .id(SharedString::from(id("file")))
                        .debug_selector({
                            let id = id("file");
                            move || id
                        })
                        .role(gpui::Role::Button)
                        .aria_label(format!("{} {name}", self.local(toggle_label)))
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .pl(px(10.))
                        .flex()
                        .items_center()
                        .child(disclosure(block.folded, p.muted))
                        .child(icon.ml(px(8.)))
                        .child(
                            div()
                                .relative()
                                .ml(px(10.))
                                .mr(px(12.))
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .relative()
                                        .left(px(-block.name_x))
                                        .whitespace_nowrap()
                                        .text_color(rgb(p.code_text))
                                        .child(name.clone()),
                                )
                                .child(name_fades(name, block.name_x, look)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .gap(px(5.))
                                .text_size(px(10.))
                                .children(count("+", file.added, look.added()))
                                .children(count("−", file.deleted, look.deleted())),
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.toggle_review_file(block_at, cx);
                        })),
                )
                .child(
                    div()
                        .id(SharedString::from(id("viewed")))
                        .debug_selector({
                            let id = id("viewed");
                            move || id
                        })
                        .role(gpui::Role::CheckBox)
                        .aria_label(self.local("Viewed"))
                        .aria_toggled(block.viewed.into())
                        .h_full()
                        .pl(px(10.))
                        .pr(px(10.))
                        .flex()
                        .items_center()
                        .child(centered(20.).rounded(px(6.)).map(|d| {
                            if block.viewed {
                                d.bg(rgb(p.text))
                                    .child(icons::feed("checkmark", 12., p.code_bg))
                            } else {
                                d.border(px(1.8)).border_color(rgb(p.muted))
                            }
                        }))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.view_review_file(block_at, cx);
                        })),
                )
                .child(hairline(rgb(p.line)))
                .into_any_element(),
        )
    }

    /// The file that the top of the screen is in, once its own header is above it, and how far
    /// the next one pushes the copy that is held there.
    pub(super) fn held_file(&self) -> Option<(usize, f32)> {
        let view = &self.review.view;
        let top = view.list.logical_scroll_top();
        let mut y = -f32::from(top.offset_in_item);
        let mut held = None;
        for row in view.rows.get(top.item_ix..)? {
            if y >= view.inset + HEAD {
                break;
            }
            if y >= view.inset && matches!(row, Row::Head(_)) {
                return Some((held?, view.inset + HEAD - y));
            }
            if y < view.inset {
                held = row.block();
            }
            y += self.review_row_height(*row);
        }
        Some((held?, 0.))
    }

    pub(super) fn held_review_head(&self, cx: &Context<Self>) -> Option<Div> {
        let (block, pushed) = self.held_file()?;
        let head = self.review_head(block, true, cx)?;
        Some(
            div()
                .debug_selector(|| "review-held-file".into())
                .absolute()
                .top(px(self.review.view.inset))
                .left_0()
                .w_full()
                .h(px(HEAD - pushed))
                .overflow_hidden()
                .occlude()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(-pushed))
                        .w_full()
                        .h(px(HEAD))
                        .child(head),
                ),
        )
    }
}
