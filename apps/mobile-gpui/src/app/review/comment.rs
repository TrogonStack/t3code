//! "Add Comment": the sheet that writes a comment about chosen lines into the draft.
use super::Line;
use super::patch::Change;
use super::rows::change_bar;
use super::view::colors;
use crate::app::draft::attachments::Source;
use crate::app::draft::syntax::Span;
use crate::app::thread_sheet::{Kind, fit, text};
use crate::app::tiles;
use crate::app::*;
use crate::icons;
use crate::input::Edited;
use crate::net::uploads::{Files, Picked};
use gpui::{
    AnyElement, Div, ListHorizontalSizingBehavior, Stateful, StyledText, canvas, uniform_list,
};
use std::ops::Range;
use std::sync::Arc;

const ROW: f32 = 22.;
const MOST_ROWS: usize = 5;
const PILL: f32 = 44.;
/// Wide enough to cover what a square leaves outside a corner of 22.
const CORNER: f32 = 10.;

/// The lines that a comment is about, from a diff or from a file as it is.
#[derive(Clone)]
pub(in crate::app) struct Target {
    pub path: String,
    /// Names what the lines were read from, as the message records it.
    pub section: String,
    pub title: String,
    /// The chosen part of `lines`.
    pub range: Range<usize>,
    pub lines: Arc<[Line]>,
}

impl Target {
    pub fn quoted(&self) -> &[Line] {
        self.lines.get(self.range.clone()).unwrap_or_default()
    }
}

pub(in crate::app) struct Comment {
    target: Target,
    pub field: Entity<TextInput>,
    pub files: Files,
    pub picking: bool,
    colors: Arc<[Vec<Span>]>,
    _coloring: gpui::Task<()>,
    _edits: gpui::Subscription,
}

/// Shortens a path in its middle, where it says the least.
fn shortened(path: &str, room: usize) -> String {
    let count = path.chars().count();
    if count <= room {
        return path.to_owned();
    }
    let tail = room / 2;
    let head = room.saturating_sub(tail + 1);
    let start: String = path.chars().take(head).collect();
    let end: String = path.chars().skip(count - tail).collect();
    format!("{start}…{end}")
}

impl App {
    /// Opens the comment sheet over the thread. The finished comment goes into its draft.
    pub(in crate::app) fn open_comment(
        &mut self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_thread.sheet.is_some() || target.quoted().is_empty() {
            return;
        }
        self.open_thread_sheet(Kind::Comment, window, cx);
        let hint = self.local("Leave a comment...");
        let field = cx.new(|cx| {
            TextInput::new(&hint, "", cx)
                .prose()
                .multiline(px(fit(100.)), px(fit(230.)))
                .inline()
                .sized(fit(16.))
        });
        let edits = cx.subscribe(&field, |_, _, _: &Edited, cx| cx.notify());
        window.focus(&field.read(cx).focus_handle(cx), cx);
        let (path, lines) = (target.path.clone(), target.quoted().to_vec());
        let coloring = cx
            .background_executor()
            .spawn(async move { colors(&path, &lines) });
        let coloring = cx.spawn(async move |this, cx| {
            let colors = coloring.await;
            let _ = this.update(cx, |app, cx| {
                if let Some(comment) = &mut app.review.comment {
                    comment.colors = colors;
                    cx.notify();
                }
            });
        });
        self.review.comment = Some(Comment {
            target,
            field,
            files: vec![],
            picking: false,
            colors: Default::default(),
            _coloring: coloring,
            _edits: edits,
        });
    }

    pub(in crate::app) fn comment_files(&self) -> impl Iterator<Item = &Arc<Picked>> {
        let comment = self.review.comment.iter();
        comment.flat_map(|comment| &comment.files)
    }

    fn submit_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shows_thread_sheet(Kind::Comment) {
            return;
        }
        let Some(comment) = &self.review.comment else {
            return;
        };
        let words = comment.field.read(cx).text();
        if words.trim().is_empty() || comment.picking {
            return;
        }
        let (target, files) = (comment.target.clone(), comment.files.clone());
        if self.add_review_comment(&target, words.trim(), files, window, cx) {
            self.review.selection = None;
            self.close_thread_sheet(cx);
            self.arrange_review(cx);
        }
    }

    fn comment_label(&self, lines: &[Line]) -> String {
        let ends = (lines.first(), lines.last());
        match ends {
            (Some(line), _) if lines.len() == 1 => match line.number() {
                Some(number) => self
                    .local("Line {line}")
                    .replace("{line}", &number.to_string()),
                None => self.local("File comment"),
            },
            (Some(first), Some(last)) => match (first.number(), last.number()) {
                (Some(first), Some(last)) if first < last => self
                    .local("Lines {first}-{last}")
                    .replace("{first}", &first.to_string())
                    .replace("{last}", &last.to_string()),
                _ => self.local_count("{count} lines selected", lines.len() as i64),
            },
            _ => self.local("File comment"),
        }
    }

    fn comment_preview(&self, comment: &Comment, cx: &Context<Self>) -> Div {
        let look = self.review_look();
        let p = look.p;
        let lines = comment.target.quoted();
        let widest = (0..lines.len()).max_by_key(|at| lines[*at].shown().len());
        let row = cx.processor(move |app: &mut Self, rows: Range<usize>, _, _| {
            let Some(comment) = &app.review.comment else {
                return vec![];
            };
            let lines = comment.target.quoted();
            rows.filter_map(|at| {
                let line = lines.get(at)?;
                let change = line.change;
                let shown = line.shown();
                let spans = comment.colors.get(at).map_or(&[][..], Vec::as_slice);
                let runs = look.runs(shown, &(0..shown.len()), spans);
                Some(
                    div()
                        .h(px(fit(ROW)))
                        .min_w_full()
                        .flex()
                        .items_center()
                        .map(|d| match change {
                            Change::Same => d,
                            Change::Added => d.bg(appearance::tint(0x00bc7d, 0.1)),
                            Change::Deleted => d.bg(appearance::tint(0xff2056, 0.1)),
                        })
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    change_bar(change, fit(4.), bounds, window)
                                },
                            )
                            .w(px(fit(4.)))
                            .h_full()
                            .flex_none(),
                        )
                        .child(
                            text(12., 16., p.muted)
                                .w(px(fit(31.5)))
                                .flex_none()
                                .pr(px(fit(3.5)))
                                .text_right()
                                .font_family(look.mono)
                                .children(line.number().map(|number| number.to_string())),
                        )
                        .child(
                            text(12., ROW, p.code_text)
                                .flex_none()
                                .px(px(fit(3.5)))
                                .font_family(look.mono)
                                .whitespace_nowrap()
                                .child(StyledText::new(shown.to_owned()).with_runs(runs)),
                        ),
                )
            })
            .collect::<Vec<_>>()
        });
        div()
            .debug_selector(|| "comment-preview".into())
            .flex_none()
            .overflow_hidden()
            .rounded(px(fit(22.)))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.card))
            .child(
                uniform_list("comment-preview-lines", lines.len(), row)
                    .h(px(fit(ROW) * lines.len().clamp(1, MOST_ROWS) as f32))
                    .w_full()
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .with_width_from_item(widest),
            )
            // `overflow_hidden` clips to the square, so a ring in the sheet's color rounds the rows.
            .child(
                div()
                    .absolute()
                    .inset(px(-CORNER))
                    .rounded(px(fit(22.) + CORNER))
                    .border(px(CORNER))
                    .border_color(rgb(p.bg)),
            )
    }

    fn comment_field(&self, comment: &Comment, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.review_look().p;
        let files = comment.files.iter().enumerate().map(|(n, file)| {
            let picked = file.clone();
            self.removable(
                self.tile(file, format!("comment-file-{n}"), false, cx),
                format!("comment-remove-file-{n}"),
                &file.name,
                cx.listener(move |app, _: &ClickEvent, _, cx| {
                    if let Some(comment) = &mut app.review.comment {
                        comment.files.retain(|file| !Arc::ptr_eq(file, &picked));
                        cx.notify();
                    }
                }),
            )
        });
        let files: Vec<_> = files.collect();
        let show = cx.listener(|app, event: &gpui::LongPressEvent, window, cx| {
            app.show_comment_menu(event.start_position, window, cx);
        });
        let field = comment.field.clone();
        div()
            .id("comment-field")
            .debug_selector(|| "comment-field".into())
            .flex_1()
            .min_h(px(fit(132.)))
            .overflow_hidden()
            .rounded(px(fit(20.)))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.card))
            .flex()
            .flex_col()
            .on_click(move |_, window, cx| {
                let focus = field.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            })
            .child(
                text(16., 23., p.text)
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .px(px(fit(14.)))
                    .pt(px(fit(12.25)))
                    .child(comment.field.clone())
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                window.on_mouse_event(
                                    move |event: &gpui::LongPressEvent, phase, window, cx| {
                                        if phase == gpui::DispatchPhase::Capture
                                            && event.phase == gpui::TouchPhase::Started
                                            && bounds.contains(&event.start_position)
                                        {
                                            window.prevent_default();
                                            show(event, window, cx);
                                        }
                                    },
                                );
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    ),
            )
            .when(!files.is_empty(), |d| {
                d.child(
                    tiles::strip("comment-files".into(), files)
                        .px(px(fit(14.)))
                        .pt(px(fit(7.)))
                        .pb(px(fit(10.5))),
                )
            })
    }

    fn comment_toolbar(&self, comment: &Comment, below: f32, cx: &Context<Self>) -> Div {
        let p = self.review_look().p;
        let ready = !comment.field.read(cx).text().trim().is_empty() && !comment.picking;
        let ink = if ready { p.on_primary } else { p.muted };
        let pill = |id: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .role(gpui::Role::Button)
                .h(px(fit(PILL)))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(fit(7.)))
                .rounded_full()
        };
        div()
            .flex_none()
            .px(px(fit(17.5)))
            .pt(px(fit(7.)))
            .pb(px(below))
            .flex()
            .items_center()
            .justify_between()
            .child(
                pill("comment-add-image")
                    .w(px(fit(PILL)))
                    .aria_label(self.local("Add image"))
                    .bg(rgb(p.subtle))
                    .child(icons::feed("plus", fit(16.), p.text))
                    .active(|d| d.opacity(0.7))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.pick_comment_files(Source::Library, window, cx)
                    })),
            )
            .child(
                pill("comment-submit")
                    .px(px(fit(17.5)))
                    .bg(rgb(if ready { p.accent } else { p.subtle_strong }))
                    .child(icons::feed("arrow.up", fit(16.), ink))
                    .child(
                        text(13., 17., ink)
                            .font_weight(FontWeight::BOLD)
                            .child(self.local("Comment")),
                    )
                    .when(ready, |d| {
                        d.active(|d| d.opacity(0.7)).on_click(
                            cx.listener(|app, _, window, cx| app.submit_comment(window, cx)),
                        )
                    }),
            )
    }

    /// `below` is what the screen's edge or the keyboard covers of the sheet.
    pub(in crate::app) fn comment_body(
        &self,
        below: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let look = self.review_look();
        let p = look.p;
        let body = div()
            .id("comment-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(fit(17.5)))
            .pt(px(fit(8.)));
        let Some(comment) = &self.review.comment else {
            return body
                .child(
                    div()
                        .debug_selector(|| "comment-no-selection".into())
                        .rounded(px(fit(22.)))
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.card))
                        .px(px(fit(14.)))
                        .py(px(fit(17.5)))
                        .child(
                            text(16., 23., p.text)
                                .font_weight(FontWeight::BOLD)
                                .child(self.local("No selection")),
                        )
                        .child(
                            text(14., 19., p.muted)
                                .mt(px(fit(3.5)))
                                .child(self.local("Select a diff line or range first.")),
                        ),
                )
                .into_any_element();
        };
        let letter = look.width("0", fit(13.), FontWeight::NORMAL, window);
        let wide = f32::from(window.viewport_size().width) - fit(2. * (17.5 + 3.5)) - 12.;
        let room = 2 * (wide / letter.max(1.)) as usize;
        let noun = match self.local("comment-field") {
            key if key == "comment-field" => self.local("Comment"),
            noun => noun,
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                body.child(
                    div()
                        .min_h_full()
                        .flex()
                        .flex_col()
                        .gap(px(fit(14.)))
                        .child(
                            div()
                                .flex_none()
                                .px(px(fit(3.5)))
                                .flex()
                                .flex_col()
                                .gap(px(fit(3.5)))
                                .child(text(12., 16., p.muted).font_weight(FontWeight::BOLD).child(
                                    self.comment_label(comment.target.quoted()).to_uppercase(),
                                ))
                                .child(
                                    text(13., 17.875, p.muted)
                                        .font_family(look.mono)
                                        .child(shortened(&comment.target.path, room)),
                                ),
                        )
                        .child(self.comment_preview(comment, cx))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(fit(7.)))
                                .child(
                                    text(14., 19., p.text)
                                        .flex_none()
                                        .font_weight(FontWeight::BOLD)
                                        .child(noun),
                                )
                                .child(self.comment_field(comment, cx)),
                        ),
                ),
            )
            .child(self.comment_toolbar(comment, below, cx))
            .into_any_element()
    }
}
