use super::popup::Kind;
use super::*;
use crate::icons;
use crate::net::queue::{Action, Row};
use crate::net::transcript::{File, Sender};
use gpui::{
    Bounds, DispatchPhase, Div, Pixels, Point, ScrollDelta, ScrollEvent, ScrollSource, Stateful,
    TouchPhase,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) const SLIDE: Duration = Duration::from_millis(300);
pub(super) const RETURN: Duration = Duration::from_millis(200);
pub(super) const INSET: f32 = 8.;
const HEADER: f32 = 70.6;
const PULL_TO_CLOSE: f32 = 100.;
const REMOVE_WIDTH: f32 = 76.;
const REMOVE_AT: f32 = 40.;
/// A remove swipe follows half of the finger's way, as in the React Native list.
const FRICTION: f32 = 2.;

type Preview = (File, Option<Arc<gpui::RenderImage>>);

/// iOS draws a sheet that floats above the screen's edges a little smaller than its content asks.
pub(super) const SCALE: f32 = 0.9636;

fn fit(size: f32) -> f32 {
    size * SCALE
}

#[derive(Default)]
pub(super) struct Sheet {
    /// Where the running slide started: 0 is open, 1 is off screen.
    slide: Option<(Instant, f32)>,
    closing: bool,
    pull: f32,
    touch: Option<Touch>,
    swipe: Option<Swipe>,
    places: Rc<RefCell<Places>>,
}

#[derive(Default)]
struct Places {
    header: Bounds<Pixels>,
    height: f32,
    rows: Vec<(String, Bounds<Pixels>)>,
}

struct Touch {
    from: Point<Pixels>,
    total: Point<Pixels>,
    claim: Option<Claim>,
}

#[derive(Clone, Copy, PartialEq)]
enum Claim {
    Pull,
    Swipe,
    Scroll,
}

struct Swipe {
    run: String,
    shown: f32,
    released: Option<Instant>,
}

pub(super) fn ease(since: Instant, now: Instant, length: Duration) -> f32 {
    let t = now.saturating_duration_since(since).as_secs_f32() / length.as_secs_f32();
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

/// The grabber and the title of a sheet.
pub(super) fn sheet_bar(p: appearance::Palette, scale: f32, title: SharedString) -> Div {
    div()
        .relative()
        .flex_none()
        .child(
            div()
                .absolute()
                .top(px(4.9 * scale))
                .left_0()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .w(px(60. * scale))
                        .h(px(4.))
                        .rounded_full()
                        .bg(rgb(if p.light { 0xc4c4c6 } else { 0x515153 })),
                ),
        )
        .child(
            div()
                .absolute()
                .top(px(19.4 * scale))
                .left_0()
                .w_full()
                .h(px(43.6 * scale))
                .px(px(76. * scale))
                .flex()
                .justify_center()
                .items_center()
                .text_size(px(18. * scale))
                .text_color(rgb(p.label()))
                .font_weight(crate::HEAVY)
                .child(div().min_w_0().truncate().child(title)),
        )
}

pub(super) fn sheet_button(
    id: &'static str,
    p: appearance::Palette,
    label: String,
    side: f32,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .absolute()
        .size(px(side))
        .rounded_full()
        .bg(rgb(if p.light { 0xffffff } else { 0x2a2a2a }))
        .border_1()
        .border_color(rgb(if p.light { 0xe4e4e7 } else { 0x3c3c3d }))
        .flex()
        .items_center()
        .justify_center()
        .child(icons::symbol(
            "xmark",
            22.,
            false,
            if p.light { 0x111111 } else { p.text },
            icons::X,
        ))
}

/// Drops the speed a pull leaves behind, which would scroll what is under the sheet and swallow
/// the next tap. GPUI only lets go of it when another touch begins.
pub(super) fn stop_fling(position: Point<Pixels>, window: &Window, cx: &mut Context<App>) {
    window.defer(cx, move |window, cx| {
        for phase in [TouchPhase::Started, TouchPhase::Cancelled] {
            let touch = gpui::TouchEvent {
                id: gpui::TouchId(u64::MAX),
                phase,
                position,
                predicted_position: None,
                force: None,
            };
            window.dispatch_event(gpui::PlatformInput::Touch(touch), cx);
        }
    });
}

/// Hands every pan to `follow` before the content of the sheet can scroll.
pub(super) fn touches(
    cx: &Context<App>,
    follow: fn(&mut App, &ScrollEvent, &mut Window, &mut Context<App>),
) -> impl IntoElement {
    let app = cx.weak_entity();
    gpui::canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = app.update(cx, |app, cx| follow(app, event, window, cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}

impl Sheet {
    fn hidden(&self, now: Instant) -> f32 {
        let target = if self.closing { 1. } else { 0. };
        match self.slide {
            Some((since, from)) => from + (target - from) * ease(since, now, SLIDE),
            None => target,
        }
    }

    fn slide(&mut self, closing: bool, now: Instant, height: f32) {
        let from = (self.hidden(now) + self.pull / height.max(1.)).min(1.);
        self.pull = 0.;
        self.closing = closing;
        self.slide = Some((now, from));
    }

    fn swiped(&self, run: &str, now: Instant) -> f32 {
        match &self.swipe {
            Some(swipe) if swipe.run == run => {
                let back = swipe.released.map_or(0., |at| ease(at, now, RETURN));
                swipe.shown * (1. - back)
            }
            _ => 0.,
        }
    }

    fn moving(&self) -> bool {
        self.slide.is_some() || self.swipe.as_ref().is_some_and(|s| s.released.is_some())
    }
}

impl App {
    pub(super) fn open_queue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.queue.sheet.is_some() {
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.popup = None;
        let now = cx.background_executor().now();
        self.queue.sheet = Some(Sheet {
            slide: (!motion::reduce_motion(cx)).then_some((now, 1.)),
            ..Default::default()
        });
        cx.notify();
    }

    pub(super) fn close_queue(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if motion::reduce_motion(cx) {
            self.queue.sheet = None;
        } else if let Some(sheet) = self.queue.sheet.as_mut().filter(|sheet| !sheet.closing) {
            let height = sheet.places.borrow().height;
            sheet.slide(true, now, height);
        }
        cx.notify();
    }

    fn advance_queue_sheet(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(sheet) = &mut self.queue.sheet else {
            return;
        };
        if sheet
            .slide
            .is_some_and(|(since, _)| now.saturating_duration_since(since) >= SLIDE)
        {
            sheet.slide = None;
        }
        if sheet.swipe.as_ref().is_some_and(|swipe| {
            swipe
                .released
                .is_some_and(|at| now.saturating_duration_since(at) >= RETURN)
        }) {
            sheet.swipe = None;
        }
        if sheet.closing && sheet.slide.is_none() {
            self.queue.sheet = None;
        }
        cx.notify();
    }

    fn sheet_touch(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        if event.source != ScrollSource::Touch || self.popup.is_some() {
            return;
        }
        let now = cx.background_executor().now();
        let Some(sheet) = &mut self.queue.sheet else {
            return;
        };
        let places = sheet.places.clone();
        if event.touch_phase == TouchPhase::Started {
            sheet.touch = (!sheet.closing).then_some(Touch {
                from: event.position,
                total: delta,
                claim: None,
            });
            return;
        }
        let Some(touch) = &mut sheet.touch else {
            return;
        };
        touch.total += delta;
        let total = touch.total;
        let from = touch.from;
        if touch.claim.is_none() && total != Point::default() {
            let places = places.borrow();
            let row = places.rows.iter().find(|(_, place)| place.contains(&from));
            let claim = if places.header.contains(&from) {
                Claim::Pull
            } else if let Some((run, _)) =
                row.filter(|_| total.x.abs() > total.y.abs() && total.x < px(0.))
            {
                sheet.swipe = Some(Swipe {
                    run: run.clone(),
                    shown: 0.,
                    released: None,
                });
                Claim::Swipe
            } else {
                Claim::Scroll
            };
            touch.claim = Some(claim);
        }
        let claim = touch.claim;
        let ended = matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled);
        if ended {
            sheet.touch = None;
        }
        let mut remove = None;
        match claim {
            Some(Claim::Pull) => {
                sheet.pull = f32::from(total.y).max(0.);
                if ended {
                    let close =
                        event.touch_phase == TouchPhase::Ended && sheet.pull > PULL_TO_CLOSE;
                    let height = places.borrow().height;
                    sheet.slide(close, now, height);
                }
            }
            Some(Claim::Swipe) => {
                if let Some(swipe) = &mut sheet.swipe {
                    swipe.shown = (f32::from(total.x) / FRICTION).clamp(-REMOVE_WIDTH, 0.);
                    if ended {
                        if event.touch_phase == TouchPhase::Ended && swipe.shown < -REMOVE_AT {
                            remove = Some(swipe.run.clone());
                        }
                        swipe.released = Some(now);
                    }
                }
            }
            _ => return,
        }
        if ended {
            stop_fling(event.position, window, cx);
        }
        cx.stop_propagation();
        if let Some(run) = remove
            && self
                .queue
                .row(&run)
                .is_some_and(|row| self.queue_allowed(row).remove)
        {
            crate::phone::selection_tick();
            self.control_queue(Action::Remove(run), window, cx);
        }
        cx.notify();
    }

    /// Fills the window. The sheet keeps the size of the native one at its only height.
    pub(super) fn queue_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let empty = self.queued() == 0;
        if empty && self.queue.sheet.as_ref().is_some_and(|s| !s.closing) {
            self.close_queue(cx);
        }
        let now = cx.background_executor().now();
        self.queue.sheet.as_ref()?;
        let previews = self.queue_previews(cx);
        let sheet = self.queue.sheet.as_ref()?;
        if sheet.moving() {
            cx.on_next_frame(window, Self::advance_queue_sheet);
        }
        let p = self.settings.prefs.appearance.palette();
        let view = window.viewport_size();
        let safe = motion::safe_area(window, cx);
        let height = (f32::from(view.height - safe.top) * 0.648 - INSET).max(200.);
        let hidden = sheet.hidden(now);
        let drop = hidden * (height + INSET) + sheet.pull;
        let places = sheet.places.clone();
        {
            let mut places = places.borrow_mut();
            places.height = height;
            places.rows.clear();
        }
        let dim = if p.light { 0.2 } else { 0.5 } * (1. - (drop / (height + INSET)).clamp(0., 1.));
        let rows: Vec<_> = self
            .queue
            .state
            .iter()
            .flat_map(|state| state.rows.iter().enumerate())
            .zip(&previews)
            .map(|((index, row), previews)| {
                self.queue_row(
                    index,
                    row,
                    previews,
                    sheet.swiped(&row.id, now),
                    &places,
                    cx,
                )
            })
            .collect();
        let header_place = places.clone();
        let header = sheet_bar(p, SCALE, self.local("Queued").into())
            .h(px(HEADER))
            .child(
                gpui::canvas(
                    move |bounds, _, _| header_place.borrow_mut().header = bounds,
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                sheet_button("close-queue", p, self.local("Close"), 45. * SCALE)
                    .top(px(18.7))
                    .left(px(18.4))
                    .on_click(cx.listener(|app, _, _, cx| app.close_queue(cx))),
            );
        let note = |text: String| {
            div()
                .py(px(fit(10.5)))
                .text_size(px(fit(14.)))
                .line_height(px(fit(19.)))
                .text_color(rgb(p.muted))
                .child(text)
        };
        let paused = self.queue.waits() && !empty;
        let body = div()
            .id("queue-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(15.9))
            .pb(safe.bottom.max(px(16.)) + px(8.))
            .children(
                self.send_error
                    .clone()
                    .map(|text| note(text).text_color(rgb(p.danger))),
            )
            .when(paused, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(fit(7.)))
                        .py(px(fit(10.5)))
                        .child(
                            div()
                                .text_size(px(fit(14.)))
                                .line_height(px(fit(19.)))
                                .text_color(rgb(p.muted))
                                .child(self.local("Queue paused")),
                        )
                        .child(self.resume_button(cx)),
                )
            })
            .when(self.queue.asks() && !empty, |d| {
                d.child(note(
                    self.local("Answer the question to edit queued messages"),
                ))
            })
            .when(empty, |d| {
                d.child(
                    note(self.local("No messages waiting in this queue."))
                        .py(px(fit(21.)))
                        .text_center(),
                )
            })
            .children(rows);
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .child(touches(cx, Self::sheet_touch))
                .child(
                    div()
                        .id("queue-backdrop")
                        .debug_selector(|| "queue-backdrop".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Close"))
                        .absolute()
                        .inset_0()
                        .bg(gpui::black().opacity(dim))
                        .on_click(cx.listener(|app, _, _, cx| app.close_queue(cx))),
                )
                .child(
                    div()
                        .debug_selector(|| "queue-sheet".into())
                        .absolute()
                        .left(px(INSET))
                        .w(view.width - px(2. * INSET))
                        .bottom(px(INSET - drop))
                        .h(px(height))
                        .occlude()
                        .overflow_hidden()
                        .rounded_t(px(38.))
                        .rounded_b(px(47.))
                        .bg(rgb(p.bg))
                        .border_1()
                        .border_color(appearance::tint(p.line, 0.5))
                        .flex()
                        .flex_col()
                        .child(header)
                        .child(body),
                ),
        )
    }

    fn resume_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let enabled = !self.queue.pending
            && self.destination(false).is_ok()
            && self.workspace_missing().is_none();
        div()
            .id("resume-queue")
            .debug_selector(|| "resume-queue".into())
            .role(gpui::Role::Button)
            .aria_label(self.local("Resume queue"))
            .self_start()
            .min_h(px(fit(44.)))
            .px(px(fit(21.)))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgb(p.subtle_strong))
            .text_size(px(fit(14.)))
            .line_height(px(fit(19.)))
            .font_weight(crate::MEDIUM)
            .text_color(rgb(if enabled { p.text } else { p.muted }))
            .child(self.local("Resume queue"))
            .when(enabled, |d| {
                d.on_click(
                    cx.listener(|app, _, window, cx| app.control_queue(Action::Resume, window, cx)),
                )
            })
    }

    fn queue_row(
        &self,
        index: usize,
        row: &Row,
        previews: &[Preview],
        shift: f32,
        places: &Rc<RefCell<Places>>,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let allowed = self.queue_allowed(row);
        let editing = self.queue.edit.as_ref().is_some_and(|d| d.id == row.id);
        let number = (index + 1).to_string();
        let title = if !row.text.is_empty() && row.text != crate::net::uploads::ONLY_FILES {
            row.text.split_whitespace().collect::<Vec<_>>().join(" ")
        } else if row.attachments.is_empty() {
            self.local("Queued message")
        } else {
            self.local("Attachments")
        };
        let run = row.id.clone();
        let place = places.clone();
        let placed = row.id.clone();
        let sender = row.sender.as_ref();
        let guest = sender.and_then(|sender| match sender {
            Sender::Guest(name) => Some(name.clone()),
            _ => None,
        });
        let from = sender
            .filter(|_| guest.is_none())
            .map(|sender| self.sender_label(sender));
        let message = div()
            .id(format!("edit-queued-{index}"))
            .debug_selector(|| format!("edit-queued-{index}"))
            .role(gpui::Role::Button)
            .aria_label(title.clone())
            .aria_description(self.local("Opens this message in the composer for editing"))
            .flex_1()
            .min_w_0()
            .min_h(px(fit(49.)))
            .py(px(fit(8.75)))
            .flex()
            .items_center()
            .gap(px(fit(8.75)))
            .children(self.queue_files(row, previews, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(fit(2.4)))
                    .children(from.map(|(icon, label)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(fit(3.5)))
                            .text_size(px(fit(12.)))
                            .line_height(px(fit(16.)))
                            .font_weight(crate::MEDIUM)
                            .text_color(rgb(p.muted))
                            .children(icon.map(|icon| icons::feed(icon, fit(11.), p.muted)))
                            .child(div().min_w_0().truncate().child(label))
                    }))
                    .child(
                        div()
                            .flex()
                            .text_size(px(fit(14.)))
                            .line_height(px(fit(19.)))
                            .text_color(rgb(if editing { p.muted } else { p.text }))
                            .children(guest.map(|name| {
                                div()
                                    .flex_none()
                                    .mr(px(fit(7.)))
                                    .font_weight(crate::MEDIUM)
                                    .text_color(rgb(user_message::guest_color(p.light)))
                                    .child(name)
                            }))
                            .child(div().min_w_0().truncate().child(title)),
                    ),
            )
            .when(editing, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(fit(12.)))
                        .line_height(px(fit(16.)))
                        .text_color(rgb(p.accent))
                        .child(self.local("Editing").to_uppercase()),
                )
            })
            .when(allowed.edit, |d| {
                d.on_click(cx.listener(move |app, _, window, cx| app.edit_queued(&run, window, cx)))
            });
        let run = row.id.clone();
        let send = self.can_send_queued(row).then(|| {
            div()
                .id(format!("send-queued-{index}"))
                .debug_selector(|| format!("send-queued-{index}"))
                .role(gpui::Role::Button)
                .aria_label(
                    self.local("Send now, queued message {number}")
                        .replace("{number}", &number),
                )
                .ml(px(fit(14.)))
                .flex_none()
                .h(px(fit(31.5)))
                .px(px(fit(14.)))
                .flex()
                .items_center()
                .gap(px(fit(5.25)))
                .rounded_full()
                .bg(rgb(p.accent))
                .text_size(px(fit(14.)))
                .line_height(px(fit(19.)))
                .font_weight(crate::MEDIUM)
                .text_color(rgb(p.on_accent()))
                .child(icons::feed("arrow.up", fit(13.), p.on_accent()))
                .child(self.local("Send now"))
                .when(!allowed.send, |d| d.opacity(0.4))
                .when(allowed.send, |d| {
                    d.on_click(
                        cx.listener(move |app, _, window, cx| app.send_queued(&run, window, cx)),
                    )
                })
        });
        let content = div()
            .id(format!("queued-{index}"))
            .debug_selector(|| format!("queued-{index}"))
            .aria_label(
                self.local("Actions for queued message {number}")
                    .replace("{number}", &number),
            )
            .w_full()
            .flex()
            .items_center()
            .bg(rgb(p.bg))
            .child(self.opens_popup(message, Kind::Queued(row.id.clone()), true, cx))
            .children(send);
        div()
            .relative()
            .overflow_hidden()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                gpui::canvas(
                    move |bounds, _, _| place.borrow_mut().rows.push((placed, bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .when(shift < 0., |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .h_full()
                        .w(px(REMOVE_WIDTH))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(3.5))
                        .bg(rgb(p.danger_bg))
                        .text_size(px(fit(12.)))
                        .line_height(px(fit(16.)))
                        .font_weight(crate::MEDIUM)
                        .text_color(rgb(p.danger))
                        .child(icons::feed("trash", 16., p.danger))
                        .child(self.local("Remove")),
                )
            })
            .child(content.relative().left(px(shift)))
    }

    fn queue_previews(&mut self, cx: &Context<Self>) -> Vec<Vec<Preview>> {
        let state = self.queue.state.clone();
        state
            .iter()
            .flat_map(|state| &state.rows)
            .map(|row| {
                let files = row.attachments.iter().filter_map(File::read);
                files
                    .filter(|file| file.mime.starts_with("image/"))
                    .take(3)
                    .map(|file| {
                        let image = self.thumbnail(&file, cx);
                        (file, image)
                    })
                    .collect()
            })
            .collect()
    }

    fn queue_files(&self, row: &Row, previews: &[Preview], cx: &Context<Self>) -> Option<Div> {
        let rest = row.attachments.len() - previews.len();
        if row.attachments.is_empty() {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        let id = SharedString::from(row.id.clone());
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(fit(3.5)))
                .children(previews.iter().map(|(file, image)| {
                    let (id, file, name) = (id.clone(), file.clone(), file.name.clone());
                    div()
                        .id(SharedString::from(format!("queued-file-{}", file.id)))
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Open {name}").replace("{name}", &name))
                        .size(px(fit(24.)))
                        .rounded(px(fit(4.)))
                        .overflow_hidden()
                        .bg(rgb(p.subtle))
                        .children(image.clone().map(|image| {
                            gpui::img(image)
                                .size_full()
                                .rounded(px(fit(4.)))
                                .object_fit(gpui::ObjectFit::Cover)
                        }))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            cx.stop_propagation();
                            app.open_media(file.clone(), &id, window, cx);
                        }))
                }))
                .when(rest > 0, |d| {
                    d.child(
                        div()
                            .h(px(fit(21.)))
                            .min_w(px(fit(21.)))
                            .px(px(fit(3.5)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(fit(4.)))
                            .bg(rgb(p.subtle))
                            .text_size(px(fit(12.)))
                            .line_height(px(fit(16.)))
                            .text_color(rgb(p.muted))
                            .child(if previews.is_empty() {
                                rest.to_string()
                            } else {
                                format!("+{rest}")
                            }),
                    )
                }),
        )
    }
}
