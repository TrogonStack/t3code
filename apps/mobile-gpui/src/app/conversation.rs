use super::*;
use appearance::tint;
use gpui::{
    AnyElement, AvailableSpace, Bounds, Div, PathBuilder, PathStyle, StrokeOptions, canvas, point,
    size,
};
use std::{cell::Cell, rc::Rc, time::Duration};

const GUTTER: f32 = 20.;
const FEED_EDGE: f32 = 16.;
const REPLY_INSET: f32 = 3.5;
const WORK_INSET: f32 = 1.75;
pub(super) const SPOKES: i64 = 8;
const SPOKE_FADE: [f32; SPOKES as usize] = [1., 0.76, 0.6, 0.42, 0.27, 0.27, 0.27, 0.27];

#[derive(Default)]
pub(super) struct State {
    pub(super) opened: Option<Opened>,
    pub(super) missing: bool,
    copied: Option<String>,
    spinner: Pulse,
    clock: Pulse,
}

pub(super) struct Opened {
    pub(super) owner: Owner,
    pub(super) id: String,
    pub(super) row: ThreadRow,
    pub(super) project: Option<Project>,
    pub(super) machine: String,
    pub(super) environment: Option<String>,
    pub(super) operate: bool,
}

#[derive(Default)]
struct Pulse {
    painted: Rc<Cell<bool>>,
    ticking: Cell<bool>,
}

pub(super) fn paint_spokes(
    bounds: gpui::Bounds<gpui::Pixels>,
    color: u32,
    window: &mut Window,
    alpha: impl Fn(i64) -> f32,
) {
    let center = bounds.center();
    let side = bounds.size.width;
    for spoke in 0..SPOKES {
        let angle = spoke as f32 * std::f32::consts::TAU / SPOKES as f32;
        let at = |radius: f32| {
            center
                + point(
                    side * (angle.sin() * radius),
                    side * (-angle.cos() * radius),
                )
        };
        let mut line = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
            line_width: f32::from(side) * 0.133,
            line_cap: gpui::LineCap::Round,
            ..Default::default()
        }));
        line.move_to(at(0.233));
        line.line_to(at(0.433));
        if let Ok(path) = line.build() {
            window.paint_path(path, tint(color, alpha(spoke)));
        }
    }
}

impl App {
    pub(super) fn reset_transcript(&mut self) {
        self.transcript = None;
        self.markdown.clear();
        self.media = Default::default();
        self.scroll.reset_with_uniform_height(1, px(60.));
        self.scroll.set_follow_mode(gpui::FollowMode::Tail);
    }

    pub(super) fn set_transcript(&mut self, entries: Vec<Entry>) {
        if let Some(old) = &self.transcript {
            let shared = old.len().min(entries.len());
            if let Some(first) = old.iter().zip(&entries).position(|(a, b)| a != b) {
                self.scroll.remeasure_items(first..shared);
            }
            if old.len() != entries.len() {
                self.scroll
                    .remeasure_items(shared.saturating_sub(1)..shared);
                self.scroll
                    .splice(shared..old.len(), entries.len() - shared);
            }
        } else {
            self.scroll
                .reset_with_uniform_height(entries.len() + 1, px(60.));
            self.scroll.set_follow_mode(gpui::FollowMode::Tail);
        }
        self.transcript = Some(entries);
    }

    pub(super) fn remeasure_tail(&self) {
        if let Some(last) = self.scroll.item_count().checked_sub(1) {
            self.scroll.remeasure_items(last..last + 1);
        }
    }

    // The connection drops its rows and permissions when it fails, while the
    // thread on screen keeps its name, project and draft until it is back.
    pub(super) fn remember_open(&mut self, owner: Owner) {
        let Screen::Thread {
            owner: current, id, ..
        } = &self.screen
        else {
            return;
        };
        let Some(env) = self.environments.iter().find(|e| e.id == owner) else {
            return;
        };
        if *current != owner || env.status != Status::Connected {
            return;
        }
        if let Some(row) = env.rows.iter().find(|row| row.id == *id) {
            // Threads can arrive before the server names itself again.
            let environment = env
                .info
                .as_ref()
                .and_then(|i| i.environment_id.clone())
                .or_else(|| self.opened().and_then(|o| o.environment.clone()));
            self.conversation.opened = Some(Opened {
                owner,
                id: id.clone(),
                project: env
                    .projects
                    .iter()
                    .find(|p| p.id == row.project_id)
                    .cloned(),
                row: row.clone(),
                machine: draft::machine_name(env),
                environment,
                operate: env.access.read && env.access.operate,
            });
        }
    }

    pub(super) fn opened(&self) -> Option<&Opened> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        self.conversation
            .opened
            .as_ref()
            .filter(|o| o.owner == *owner && o.id == *id)
    }

    pub(super) fn open_row(&self) -> Option<&ThreadRow> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        self.environments
            .iter()
            .find(|e| e.id == *owner)
            .and_then(|e| e.rows.iter().find(|row| row.id == *id))
            .or_else(|| self.opened().map(|o| &o.row))
    }

    fn online(&self, owner: Owner) -> bool {
        self.environments
            .iter()
            .any(|e| e.id == owner && e.status == Status::Connected)
    }

    fn pulse(&self, clock: bool, cx: &Context<Self>) -> Rc<Cell<bool>> {
        let pulse = if clock {
            &self.conversation.clock
        } else {
            &self.conversation.spinner
        };
        if !pulse.ticking.get() && (clock || !motion::reduce_motion(cx)) {
            pulse.ticking.set(true);
            let every = Duration::from_millis(if clock { 1000 } else { 125 });
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(every).await;
                    let visible = this.update(cx, |app, cx| {
                        let pulse = if clock {
                            &app.conversation.clock
                        } else {
                            &app.conversation.spinner
                        };
                        let visible = pulse.painted.replace(false);
                        pulse.ticking.set(visible);
                        if visible {
                            cx.notify();
                        }
                        visible
                    });
                    if !visible.unwrap_or(false) {
                        return;
                    }
                }
            })
            .detach();
        }
        pulse.painted.clone()
    }

    pub(super) fn spinner(&self, side: f32, color: u32, cx: &Context<Self>) -> Div {
        self.spinner_fading(side, color, cx, |age| SPOKE_FADE[age as usize])
    }

    /// `fade` maps how many steps ago a spoke was the brightest to its opacity.
    pub(super) fn spinner_fading(
        &self,
        side: f32,
        color: u32,
        cx: &Context<Self>,
        fade: fn(i64) -> f32,
    ) -> Div {
        let painted = self.pulse(false, cx);
        let step = if motion::reduce_motion(cx) {
            0
        } else {
            now_ms() / 125 % SPOKES
        };
        div()
            .size(px(side))
            .flex_none()
            .debug_selector(|| "spinner".into())
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        if window.content_mask().bounds.intersects(&bounds) {
                            painted.set(true);
                        }
                        paint_spokes(bounds, color, window, |spoke| {
                            fade((step - spoke).rem_euclid(SPOKES))
                        });
                    },
                )
                .size_full(),
            )
    }

    fn answered_at(&self, index: usize) -> Option<i64> {
        let entries = self.transcript.as_ref()?;
        let entry = &entries[index];
        let extras = self.media.rows.get(&entry.id)?;
        if extras.streaming || extras.asynchronous || extras.run.is_none() {
            return None;
        }
        let rest = &entries[index + 1..];
        let turn = rest
            .iter()
            .position(|e| e.kind == Kind::User)
            .unwrap_or(rest.len());
        let last = turn == rest.len() && self.running_turn();
        let later = rest[..turn].iter().any(|e| {
            e.kind == Kind::Assistant && self.media.rows.get(&e.id).is_none_or(|m| !m.asynchronous)
        });
        (!last && !later).then_some(extras.updated_ms).flatten()
    }

    pub(super) fn clock_time(&self, at: i64) -> String {
        crate::usage_data::format_clock_time(at, &swipe::zone(), crate::phone::twelve_hour())
    }

    fn message_meta(
        &self,
        entry: &Entry,
        time: Option<i64>,
        user: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let copy = !entry.text.trim().is_empty();
        if time.is_none() && (!user || !copy) {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        Some(
            meta_row(user, p)
                .when(!user && copy, |d| {
                    d.child(self.copy_text(entry.id.clone(), entry.text.to_string(), cx))
                })
                .when_some(time, |d, at| {
                    d.child(
                        div()
                            .debug_selector(|| format!("time-{}", entry.id))
                            .child(self.clock_time(at)),
                    )
                })
                .when(user && copy, |d| {
                    d.child(self.copy_text(entry.id.clone(), entry.text.to_string(), cx))
                }),
        )
    }

    pub(super) fn copy_text(
        &self,
        id: String,
        text: String,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let copied = self.conversation.copied.as_ref() == Some(&id);
        meta_button(
            format!("copy-{id}"),
            self.local(if copied { "Copied" } else { "Copy message" }),
            if copied {
                crate::icons::Icon::Projects.sized_symbol("checkmark", 13., p.muted)
            } else {
                crate::icons::copy(13., p.muted)
            },
        )
        .on_click(cx.listener(move |app, _, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
            app.conversation.copied = Some(id.clone());
            cx.notify();
            let id = id.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1200))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    if app.conversation.copied.as_ref() == Some(&id) {
                        app.conversation.copied = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }))
    }

    fn transcript_item(&mut self, index: usize, width: f32, cx: &Context<Self>) -> Div {
        let row = div().px(px(FEED_EDGE));
        let Some(entry) = self
            .transcript
            .as_ref()
            .and_then(|entries| entries.get(index))
            .cloned()
        else {
            return row.children(self.waiting_messages(width, cx));
        };
        let palette = self.settings.prefs.appearance.palette();
        let next_is_work = self
            .transcript
            .as_ref()
            .and_then(|entries| entries.get(index + 1))
            .is_some_and(|next| next.kind == Kind::Work);
        let inset = match &entry.kind {
            Kind::User => 0.,
            Kind::Work => WORK_INSET,
            Kind::Assistant | Kind::HtmlRender(_) => REPLY_INSET,
        };
        let width = width - 2. * inset;
        let (content, gap) = match &entry.kind {
            Kind::HtmlRender(reference) => (
                self.inline_html(reference, width, cx).into_any_element(),
                14.,
            ),
            Kind::User | Kind::Assistant => {
                let user = entry.kind == Kind::User;
                let blocks = self.markdown.blocks(
                    index,
                    &entry,
                    !user && self.settings.prefs.appearance.math,
                );
                let measure = if user { bubble_measure(width) } else { width };
                let body = transcript::message(&blocks, self, index, user, measure, cx);
                let (pictures, body) = self.message_media(index, &entry, body, cx);
                if user {
                    let time = self
                        .media
                        .rows
                        .get(&entry.id)
                        .and_then(|extras| extras.created_ms);
                    (
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .children(pictures.map(|d| d.justify_end().mb(px(7.))))
                            .children(body.map(|body| user_bubble(body, palette)))
                            .children(self.message_meta(&entry, time, true, cx))
                            .into_any_element(),
                        8.,
                    )
                } else {
                    let time = self.answered_at(index);
                    let meta = time.and_then(|at| self.message_meta(&entry, Some(at), false, cx));
                    let gap = if meta.is_some() { 14. } else { 8. };
                    (
                        div()
                            .flex()
                            .flex_col()
                            .children(pictures.map(|d| d.mb(px(7.))))
                            .children(
                                body.map(|d| d.debug_selector(|| format!("message-{}", entry.id))),
                            )
                            .children(meta)
                            .into_any_element(),
                        gap,
                    )
                }
            }
            Kind::Work => (
                self.work_row(&entry, cx).into_any_element(),
                if next_is_work { 1. } else { 8. },
            ),
        };
        row.pb(px(gap)).when(index == 0, |d| d.pt(px(10.))).child(
            div()
                .id(("transcript-row", index))
                .px(px(inset))
                .child(content),
        )
    }

    pub(super) fn thread_screen(
        &mut self,
        owner: Owner,
        title: String,
        glass: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width);
        let page = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.conversation_header(owner, title, glass, cx));
        if let Some(picker) = self.thread_composer_picker(cx) {
            return page.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px(px(10.))
                    .child(picker),
            );
        }
        let empty = self.transcript.as_ref().is_none_or(Vec::is_empty) && !self.has_waiting();
        let feed = (!empty).then(|| {
            let row = cx.processor(move |app: &mut Self, index, _, cx| {
                app.transcript_item(index, width - 2. * FEED_EDGE, cx)
                    .into_any_element()
            });
            (self.scroll.clone(), row)
        });
        let notice = empty.then(|| self.empty_conversation(owner, cx));
        let p = self.settings.prefs.appearance.palette();
        let footer = self.conversation_footer(owner, width, cx);
        page.children(notice).child(
            canvas(
                move |bounds: Bounds<gpui::Pixels>, window, cx| {
                    let mut overlay = div()
                        .w_full()
                        .max_h(bounds.size.height)
                        .flex()
                        .flex_col()
                        .child(footer)
                        .into_any_element();
                    let height = overlay
                        .layout_as_root(
                            size(
                                AvailableSpace::Definite(bounds.size.width),
                                AvailableSpace::MaxContent,
                            ),
                            window,
                            cx,
                        )
                        .height;
                    let mut feed = feed.map(|(scroll, row)| {
                        list(scroll, row)
                            .size_full()
                            .pb(height + px(4.))
                            .into_any_element()
                    });
                    if let Some(feed) = &mut feed {
                        feed.layout_as_root(bounds.size.map(AvailableSpace::Definite), window, cx);
                        feed.prepaint_at(bounds.origin, window, cx);
                    }
                    overlay.prepaint_at(point(bounds.left(), bounds.bottom() - height), window, cx);
                    (feed, overlay, height)
                },
                move |bounds,
                      (mut feed, mut overlay, height): (Option<AnyElement>, AnyElement, _),
                      window,
                      cx| {
                    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                        if let Some(feed) = &mut feed {
                            feed.paint(window, cx);
                        }
                        let fade = height + px(24.);
                        window.paint_quad(gpui::fill(
                            Bounds::new(
                                point(bounds.left(), bounds.bottom() - fade),
                                size(bounds.size.width, fade),
                            ),
                            gpui::linear_gradient(
                                180.,
                                gpui::linear_color_stop(tint(p.bg, 0.), 0.),
                                gpui::linear_color_stop(rgb(p.bg), 1. - px(30.) / fade),
                            ),
                        ));
                    });
                    overlay.paint(window, cx);
                },
            )
            .when(empty, |d| {
                d.absolute().left_0().right_0().bottom_0().top(px(HEADER))
            })
            .when(!empty, |d| d.flex_1().min_h_0().w_full()),
        )
    }

    fn conversation_status(&self, owner: Owner) -> Option<&'static str> {
        if !self.online(owner) {
            Some("Reconnecting")
        } else if self.transcript.is_some()
            && self.thread_error.is_some()
            && !self.conversation.missing
        {
            Some("Syncing messages…")
        } else {
            None
        }
    }

    fn conversation_header(
        &self,
        owner: Owner,
        title: String,
        glass: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let status = self.conversation_status(owner);
        let subtitle = status.map(|label| self.local(label)).unwrap_or_else(|| {
            let opened = self.opened();
            let machine = opened.map(|o| o.machine.clone()).or_else(|| {
                self.environments
                    .iter()
                    .find(|e| e.id == owner)
                    .map(draft::machine_name)
            });
            opened
                .and_then(|o| o.project.as_ref().map(|p| p.title.clone()))
                .into_iter()
                .chain(machine)
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        });
        let back = self.glass_back_button("back", "Back", glass, cx);
        div()
            .flex_none()
            .h(px(HEADER))
            .px(px(GUTTER))
            .flex()
            .items_start()
            .gap(px(12.5))
            .child(back)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(44.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(18.))
                            .line_height(px(23.))
                            .font_weight(crate::HEAVY)
                            .text_color(rgb(p.text))
                            .child(title),
                    )
                    .child(
                        div()
                            .debug_selector(|| "thread-subtitle".into())
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(17.))
                            .text_color(rgb(if status.is_some() { p.accent } else { p.muted }))
                            .child(subtitle),
                    ),
            )
    }

    fn empty_conversation(&mut self, owner: Owner, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let page = div()
            .flex_1()
            .min_h_0()
            .pb(px(80.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(17.5))
            .text_size(px(18.))
            .line_height(px(23.))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(p.text));
        if self.transcript.is_some() {
            return page.child(self.local("No conversation yet"));
        }
        if let Some(error) = &self.thread_error {
            let text = if self.online(owner) {
                error.clone()
            } else {
                self.local("Environment offline")
            };
            return page.child(div().w(px(256.)).text_center().child(text));
        }
        page.child(
            gpui::svg()
                .data(thread_header::WORDMARK)
                .w(px(53.))
                .h(px(32.))
                .text_color(rgb(p.text)),
        )
        .child(self.spinner(36., p.muted, cx))
        .child(self.local("Opening thread…"))
    }

    fn working(&self, owner: Owner) -> Option<(&'static str, Option<i64>)> {
        let state = self.queue.state.as_ref()?;
        if !self.online(owner) || !self.approvals().is_empty() || self.asks_question() {
            return None;
        }
        let label = if state.stopping {
            "Stopping…"
        } else if state.compacting {
            "Compacting…"
        } else if state.active.is_some() {
            "Working"
        } else {
            return None;
        };
        Some((
            label,
            state
                .started_at
                .as_deref()
                .and_then(crate::shell_model::timestamp_ms)
                .or_else(|| self.opened()?.row.working_since_ms)
                .filter(|_| label == "Working"),
        ))
    }

    fn working_row(&mut self, owner: Owner, cx: &Context<Self>) -> Option<Div> {
        let p = self.settings.prefs.appearance.palette();
        let light = self.settings.prefs.appearance.is_light();
        let working = self.working(owner);
        let below = self.scroll.is_scrolled_to_end() == Some(false)
            && self.transcript.as_ref().is_some_and(|t| !t.is_empty());
        if working.is_none() && !below {
            return None;
        }
        let surface = |d: Div| {
            d.h(px(38.5))
                .rounded_full()
                .occlude()
                .bg(rgb(if light { 0xffffff } else { 0x292929 }))
                .border_1()
                .border_color(rgb(if light { 0xe4e4e7 } else { 0x3c3c3d }))
                .flex()
                .items_center()
                .justify_center()
        };
        let mut row = div()
            .flex_none()
            .pb(px(2.))
            .flex()
            .justify_center()
            .gap(px(16.));
        if let Some((label, since)) = working {
            let painted = since.map(|_| self.pulse(true, cx));
            row = row.child(
                surface(div())
                    .debug_selector(|| "working".into())
                    .px(px(14.))
                    .gap(px(7.))
                    .text_size(px(13.))
                    .line_height(px(17.))
                    .font_weight(crate::MEDIUM)
                    .text_color(rgb(p.muted))
                    .when(since.is_none(), |d| d.child(self.spinner(16., p.muted, cx)))
                    .child(self.local(label))
                    .when_some(since, |d, since| {
                        d.child(
                            div()
                                .relative()
                                .font_features(tabular())
                                .child(elapsed(now_ms() - since))
                                .child(
                                    canvas(
                                        |_, _, _| (),
                                        move |_, _, _, _| {
                                            if let Some(painted) = &painted {
                                                painted.set(true);
                                            }
                                        },
                                    )
                                    .absolute()
                                    .size_full(),
                                ),
                        )
                    }),
            );
        }
        if below {
            row = row.child(
                surface(div().w(px(44.)))
                    .id("scroll-to-end")
                    .debug_selector(|| "scroll-to-end".into())
                    .role(gpui::Role::Button)
                    .aria_label(self.local("Scroll to end"))
                    .child(crate::icons::Icon::Projects.sized_symbol("chevron.down", 14., p.text))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.scroll.set_follow_mode(gpui::FollowMode::Tail);
                        app.scroll.scroll_to_end();
                        cx.notify();
                    })),
            );
        }
        Some(row)
    }

    fn conversation_footer(&mut self, owner: Owner, width: f32, cx: &mut Context<Self>) -> Div {
        let cards = self.request_cards(width - 28., cx);
        let working = self.working_row(owner, cx);
        div()
            .min_h_0()
            .flex()
            .flex_col()
            .children(working)
            .when(!cards.is_empty(), |d| {
                d.child(
                    div()
                        .id("requests")
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(14.))
                        .pt(px(6.))
                        .pb(px(10.5))
                        .flex()
                        .flex_col()
                        .gap(px(10.5))
                        .children(cards),
                )
            })
            .when(!self.asks_question(), |d| {
                let bg = self.settings.prefs.appearance.palette().bg;
                d.relative()
                    .child(self.composer(cx))
                    .child(draft::shadow_edge(bg, 6.))
            })
    }
}

const HEADER: f32 = 54.;

pub(super) fn tabular() -> gpui::FontFeatures {
    gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

const BUBBLE_PART: f32 = 0.85;
const BUBBLE_INSET: f32 = 12.25;

pub(super) fn bubble_measure(width: f32) -> f32 {
    width * BUBBLE_PART - 2. * BUBBLE_INSET
}

pub(super) fn user_bubble(body: Div, p: appearance::Palette) -> Div {
    body.max_w(gpui::relative(BUBBLE_PART))
        .px(px(BUBBLE_INSET))
        .py(px(8.75))
        .rounded(px(20.))
        .bg(rgb(p.bubble))
        .text_color(rgb(p.bubble_text))
}

pub(super) fn meta_row(user: bool, p: appearance::Palette) -> Div {
    div()
        .mt(px(3.5))
        .h(px(28.))
        .flex()
        .items_center()
        .gap(px(3.5))
        .when(user, |d| d.pr(px(2.)))
        .text_size(px(13.))
        .line_height(px(17.))
        .font_weight(crate::MEDIUM)
        .font_features(tabular())
        .text_color(rgb(p.muted))
}

pub(super) fn meta_button(id: String, label: String, icon: Div) -> gpui::Stateful<Div> {
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .child(icon)
}

fn elapsed(ms: i64) -> String {
    let seconds = (ms / 1000).max(0);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}
