use super::*;
use crate::shell_model::open::Origin;
use appearance::tint;
use gpui::{
    AnyElement, AvailableSpace, Bounds, Div, PathBuilder, PathStyle, StrokeOptions, canvas, point,
    size,
};
use message_files::Place;
use std::{cell::Cell, rc::Rc, time::Duration};

const GUTTER: f32 = 20.;
const FEED_EDGE: f32 = 16.;
const REPLY_INSET: f32 = 3.5;
pub(super) const SPOKES: i64 = 8;
const SPOKE_FADE: [f32; SPOKES as usize] = [1., 0.76, 0.6, 0.42, 0.27, 0.27, 0.27, 0.27];

#[derive(Default)]
pub(super) struct State {
    pub(super) opened: Option<Opened>,
    pub(super) missing: bool,
    pub(super) copied: Option<String>,
    pub(super) fork: Option<message_footer::Fork>,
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

pub(super) fn under_header(scroll: &gpui::ListState, above: f32) -> bool {
    let offset = scroll.logical_scroll_top();
    (scroll.max_offset_for_scrollbar().y > px(0.) || scroll.is_scrolled_to_end().is_some())
        && (offset.item_ix > 0 || offset.offset_in_item > px(above))
}

/// Whether part of the feed is below the visible end of the list. Rows that were never
/// measured have no bounds, so they count as below it.
fn is_away(scroll: &gpui::ListState, bottom: gpui::Pixels) -> bool {
    let viewport = scroll.viewport_bounds();
    if scroll.is_following_tail() || viewport.size.height <= px(0.) {
        return false;
    }
    let end = viewport.bottom() - bottom + px(1.);
    (scroll.logical_scroll_top().item_ix..scroll.item_count()).any(|index| {
        scroll
            .bounds_for_item(index)
            .is_none_or(|b| b.bottom() > end)
    })
}

impl App {
    pub(super) fn reset_transcript(&mut self) {
        self.transcript = None;
        self.markdown.clear();
        self.media.clear();
        self.clips = Default::default();
        self.drop_reading();
        self.drop_apps();
        self.work = Default::default();
        self.align_feed(gpui::ListAlignment::Bottom);
    }

    /// A thread that starts on this screen reads from the top, any other one ends at the composer.
    pub(super) fn start_at_top(&mut self) {
        self.work.started_here = true;
        self.align_feed(gpui::ListAlignment::Top);
    }

    fn align_feed(&mut self, alignment: gpui::ListAlignment) {
        let count = self.work.rows.len() + 1;
        self.scroll = gpui::ListState::new(0, alignment, px(300.));
        self.scroll.reset_with_uniform_height(count, px(60.));
        self.scroll.set_follow_mode(gpui::FollowMode::Tail);
    }

    /// Shows `rows` without moving what the reader is looking at.
    pub(super) fn set_rows(&mut self, rows: Vec<feed::Shown>) {
        let old = &self.work.rows;
        if self.transcript.is_none() {
            self.warm_reading();
            self.scroll
                .reset_with_uniform_height(rows.len() + 1, px(60.));
            self.scroll.set_follow_mode(gpui::FollowMode::Tail);
        } else {
            let start = old.iter().zip(&rows).take_while(|(a, b)| a == b).count();
            let (gone, new) = (
                old.get(start..).unwrap_or_default(),
                rows.get(start..).unwrap_or_default(),
            );
            let same = gone.iter().rev().zip(new.iter().rev());
            let tail = same.take_while(|(a, b)| a == b).count();
            let gone = gone.get(..gone.len() - tail).unwrap_or_default();
            let new = new.get(..new.len() - tail).unwrap_or_default();
            // A row that only changed keeps its place even while its neighbors come and go.
            let is_same = |(a, b): &(&feed::Shown, &feed::Shown)| a.entry.id == b.entry.id;
            let head = gone.iter().zip(new).take_while(is_same).count();
            let rest = gone
                .iter()
                .skip(head)
                .rev()
                .zip(new.iter().skip(head).rev());
            let foot = rest.take_while(is_same).count();
            self.scroll.remeasure_items(start..start + head);
            let end = start + gone.len();
            self.scroll.remeasure_items(end - foot..end);
            if gone.len() + new.len() > 2 * (head + foot) {
                self.scroll
                    .splice(start + head..end - foot, new.len() - head - foot);
            }
        }
        self.transcript = Some(rows.iter().map(|row| row.entry.clone()).collect());
        self.work.rows = rows;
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

    pub(super) fn online(&self, owner: Owner) -> bool {
        self.environments
            .iter()
            .any(|e| e.id == owner && e.status == Status::Connected)
    }

    pub(super) fn pulse(&self, clock: bool, cx: &Context<Self>) -> Rc<Cell<bool>> {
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

    pub(super) fn clock_time(&self, at: i64) -> String {
        crate::usage_data::format_clock_time(at, &swipe::zone(), crate::phone::twelve_hour())
    }

    /// Time only for today's messages; older ones lead with the day and month.
    pub(super) fn sent_label(&self, at: i64, now: i64) -> String {
        let zone = swipe::zone();
        let time = self.clock_time(at);
        let (sent, today) = (zone.local_input_value(at), zone.local_input_value(now));
        if sent[..10] == today[..10] {
            return time;
        }
        let pattern = crate::phone::day_pattern(sent[..4] != today[..4]);
        format!(
            "{} {time}",
            numeric_day(pattern, &sent[..4], &sent[5..7], &sent[8..10])
        )
    }

    fn transcript_item(&mut self, index: usize, width: f32, cx: &Context<Self>) -> Div {
        let row = div().px(px(FEED_EDGE));
        let Some(shown) = self.work.rows.get(index) else {
            let waiting = self.waiting_messages(width, cx);
            return row.children(waiting).children(self.feed_tail(width, cx));
        };
        let (entry, kind) = (shown.entry.clone(), shown.row.clone());
        let row = row.id(("transcript-row", index));
        let content = match (&entry.kind, kind) {
            (Kind::HtmlRender(reference), _) => div()
                .px(px(REPLY_INSET))
                .pb(px(8.))
                .child(self.inline_html(reference, width - 2. * REPLY_INSET, cx)),
            (Kind::User, _) if self.opens_workflow(&entry) => self.workflow_opening(&entry, cx),
            (Kind::User, kind) => {
                let joined = matches!(kind, feed::Row::User { joined: true });
                self.user_message(&entry, joined, width, cx)
            }
            (Kind::Assistant, kind) => {
                let width = width - 2. * REPLY_INSET;
                let math = self.settings.prefs.appearance.math;
                let linked = self.linked_entry(&entry);
                let blocks = self.markdown.blocks(&linked, math);
                let id = SharedString::from(entry.id.clone());
                let body = transcript::message(&blocks, self, &id, false, width, cx);
                let (files, body) = self.message_media(&entry, body, Place::Reply(width), cx);
                let footer = matches!(kind, feed::Row::Reply { footer: true });
                let gap = if footer && !self.run_failed(&entry.id) {
                    17.5
                } else {
                    3.5
                };
                div()
                    .px(px(REPLY_INSET))
                    .pb(px(gap))
                    .flex()
                    .flex_col()
                    .children(body.map(|d| d.debug_selector(|| format!("message-{}", entry.id))))
                    .children(files.map(|d| d.mt(px(5.25))))
                    .when(footer, |d| d.children(self.reply_footer(&entry, cx)))
            }
            (Kind::Work, _) => self.feed_row(index, width, cx).unwrap_or_else(div),
        };
        div().child(row.child(content))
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
        let top = motion::safe_area(window, cx).top + px(HEADER);
        let rest = motion::bottom_inset(window, cx);
        let page = div().size_full().relative();
        if let Some(picker) = self.thread_composer_picker(cx) {
            let header = self.conversation_header(owner, title, top, false, false, cx);
            return page
                .child(
                    div()
                        .size_full()
                        .pt(top)
                        .pb(rest)
                        .px(px(10.))
                        .flex()
                        .flex_col()
                        .child(picker),
                )
                .child(header);
        }
        if let Some(notice) = self.thread_page() {
            let header = self.bar(
                ("Back", self.local("Thread")),
                (notice.machine().to_owned(), false),
                (top, false),
                None,
                glass,
                cx,
            );
            return page
                .child(
                    self.thread_page_view(&notice, cx)
                        .absolute()
                        .inset_0()
                        .py(top),
                )
                .child(header);
        }
        let empty = self.transcript.as_ref().is_none_or(Vec::is_empty) && !self.has_waiting();
        let blank = empty && !self.has_feed_tail();
        let above = if self.work.started_here { 16. } else { 12. };
        let under = !blank && under_header(&self.scroll, above);
        let away = self.is_away();
        let feed = (!blank).then(|| {
            let row = cx.processor(move |app: &mut Self, index, window, cx| {
                let width = width - 2. * FEED_EDGE;
                app.measure_message(index, width, window, cx);
                div()
                    .when(index == 0, |d| d.pt(top + px(above)))
                    .child(app.transcript_item(index, width, cx))
                    .into_any_element()
            });
            (self.scroll.clone(), row)
        });
        let notice = (empty && !self.starting()).then(|| {
            self.empty_conversation(owner, cx)
                .pt(top)
                .pb(rest + px(80.))
        });
        let in_the_way = self.has_pill();
        let floating = self.floating_row(glass, cx);
        let room = f32::from(window.viewport_size().height - top - rest);
        let footer = self.conversation_footer(width, room, cx);
        let spare = if self.asks_question() {
            let bottom = motion::safe_area(window, cx).bottom;
            px(12.) + if rest > bottom { bottom } else { px(0.) }
        } else {
            px(0.)
        };
        let insets = self.work.insets.clone();
        let placed = self.scroll.clone();
        let clear = self.media.clear.clone();
        let hidden = self.covers_thread();
        let header = self.conversation_header(owner, title, top, under, glass, cx);
        let float = self.float_view(top);
        let progress = self.git_progress_view(top, cx);
        page.children(notice.map(|d| d.absolute().inset_0()))
            .child(
                canvas(
                    move |bounds: Bounds<gpui::Pixels>, window, cx| {
                        let mut overlay = div()
                            .w_full()
                            .max_h((bounds.size.height - top - rest - spare).max(px(0.)))
                            .flex()
                            .flex_col()
                            .child(footer)
                            .into_any_element();
                        let across = AvailableSpace::Definite(bounds.size.width);
                        let height = overlay
                            .layout_as_root(size(across, AvailableSpace::MaxContent), window, cx)
                            .height;
                        let gap = if in_the_way { 48.5 } else { 12. };
                        let covered = height + rest + px(gap);
                        insets.set((0., f32::from(covered)));
                        let mut feed = feed.map(|(scroll, row)| {
                            list(scroll, row).size_full().pb(covered).into_any_element()
                        });
                        if let Some(feed) = &mut feed {
                            feed.layout_as_root(
                                bounds.size.map(AvailableSpace::Definite),
                                window,
                                cx,
                            );
                            feed.prepaint_at(bounds.origin, window, cx);
                            if (under_header(&placed, above), is_away(&placed, covered))
                                != (under, away)
                            {
                                window.request_animation_frame();
                            }
                        }
                        let from = bounds.bottom() - rest - height;
                        overlay.prepaint_at(point(bounds.left(), from), window, cx);
                        let end = if floating.is_some() {
                            from - px(FLOAT_ABOVE)
                        } else {
                            from
                        };
                        clear.set(if hidden {
                            Bounds::default()
                        } else {
                            Bounds::from_corners(
                                point(bounds.left(), bounds.top() + top),
                                point(bounds.right(), end),
                            )
                        });
                        let floating = floating.map(|row| {
                            let mut row = row.into_any_element();
                            row.layout_as_root(
                                size(across, AvailableSpace::MaxContent),
                                window,
                                cx,
                            );
                            row.prepaint_at(
                                point(bounds.left(), from - px(FLOAT_ABOVE)),
                                window,
                                cx,
                            );
                            row
                        });
                        (feed, overlay, floating)
                    },
                    move |bounds,
                          (mut feed, mut overlay, mut floating): (
                        Option<AnyElement>,
                        AnyElement,
                        Option<AnyElement>,
                    ),
                          window,
                          cx| {
                        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                            if let Some(feed) = &mut feed {
                                feed.paint(window, cx);
                            }
                        });
                        overlay.paint(window, cx);
                        if let Some(floating) = &mut floating {
                            floating.paint(window, cx);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(header)
            .children(float)
            .children(progress)
    }

    fn conversation_status(&self, owner: Owner) -> Option<&'static str> {
        let status = self
            .environments
            .iter()
            .find(|e| e.id == owner)
            .map(|e| &e.status);
        if matches!(status, Some(Status::Failed(_))) {
            Some("Retrying connection…")
        } else if status != Some(&Status::Connected) {
            Some("Reconnecting…")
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
        height: gpui::Pixels,
        covered: bool,
        glass: bool,
        cx: &Context<Self>,
    ) -> Div {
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
                .chain(self.origin_label())
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        });
        let actions = self.header_capsule(glass, cx);
        self.bar(
            ("Back", title),
            (subtitle, status.is_some()),
            (height, covered),
            actions,
            glass,
            cx,
        )
    }

    fn origin_label(&self) -> Option<String> {
        Some(match self.thread_detail()?.facts.origin.as_ref()? {
            Origin::Subagent(title) => self.local("Subagent of {title}").replace("{title}", title),
            Origin::Link(origin) => self.local("From {origin}").replace("{origin}", origin),
        })
    }

    pub(super) fn bar(
        &self,
        (back, title): (&'static str, String),
        (subtitle, urgent): (String, bool),
        (height, covered): (gpui::Pixels, bool),
        actions: Option<header_actions::Capsule>,
        glass: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let back = self.glass_back_button("back", back, glass, cx);
        let tint = if urgent {
            p.accent
        } else {
            p.secondary_label()
        };
        let bar = div()
            .debug_selector(|| "thread-header".into())
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(height)
            .pt(height - px(HEADER));
        #[cfg(all(target_os = "ios", not(test)))]
        if self.shows_native_thread_header() {
            let trailing = actions.as_ref().map_or(0., |actions| actions.width + 14.);
            return bar
                .px(px(GUTTER))
                .flex()
                .items_start()
                .child(
                    native_controls::ThreadHeader {
                        title,
                        subtitle,
                        ink: p.label(),
                        tint,
                        top: height - px(HEADER),
                        trailing,
                        light: p.light,
                        covered,
                    }
                    .element(),
                )
                .child(back)
                .child(div().flex_1())
                .children(actions.map(|actions| actions.view.w(px(actions.width))));
        }
        bar.when(covered, |d| {
            d.bg(rgb(if p.light { 0xffffff } else { 0x151515 })).child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .w_full()
                    .h(px(0.5))
                    .bg(rgb(p.line)),
            )
        })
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
                        .line_height(px(21.5))
                        .font_weight(crate::HEAVY)
                        .text_color(rgb(p.label()))
                        .child(title),
                )
                .child(
                    div()
                        .debug_selector(|| "thread-subtitle".into())
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(14.5))
                        .text_color(rgb(tint))
                        .child(subtitle),
                ),
        )
        .children(actions.map(|actions| actions.view.w(px(actions.width))))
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
            return page.gap(px(7.)).child(self.local("No conversation yet")).child(
                div()
                    .max_w(px(320.))
                    .text_center()
                    .text_size(px(14.))
                    .line_height(px(21.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(p.muted))
                    .child(self.local("Ask the agent to inspect the repo, run a command, or continue the active thread.")),
            );
        }
        if let Some(error) = self.thread_error.as_ref().filter(|_| self.online(owner)) {
            return page.child(div().w(px(256.)).text_center().child(error.clone()));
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

    pub(super) fn stopping(&self) -> bool {
        self.queue.state.as_ref().is_some_and(|s| s.stopping)
    }

    pub(super) fn queued(&self) -> usize {
        self.queue.state.as_ref().map_or(0, |s| s.rows.len())
    }

    fn floating_row(&self, glass: bool, cx: &Context<Self>) -> Option<Div> {
        let p = self.settings.prefs.appearance.palette();
        let pill = self.has_pill();
        let away = self.is_away();
        if !pill && !away {
            return None;
        }
        let surface = |d: Div| {
            d.h(px(38.5))
                .flex_none()
                .rounded_full()
                .occlude()
                .bg(rgb(if p.light { 0xffffff } else { 0x292929 }))
                .border_1()
                .border_color(rgb(if p.light { 0xe4e4e7 } else { 0x3c3c3d }))
        };
        let pill = pill.then(|| {
            surface(div())
                .flex_shrink(1.)
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .text_size(px(13.))
                .line_height(px(17.))
                .font_weight(crate::MEDIUM)
                .text_color(rgb(p.text))
                .children(self.pill_segments(cx))
        });
        let end = away.then(|| {
            surface(div())
                .w(px(38.5))
                .relative()
                .map(|d| {
                    let icon = glass::Layer::ScrollEnd {
                        light: p.light,
                        tint: p.label(),
                    };
                    if glass {
                        d.bg(gpui::transparent_black())
                            .border_0()
                            .child(icon.element())
                    } else {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(crate::icons::feed("chevron.down", 15., p.text)),
                        )
                    }
                })
                .id("scroll-to-end")
                .debug_selector(|| "scroll-to-end".into())
                .role(gpui::Role::Button)
                .aria_label(self.local("Scroll to end"))
                .on_click(cx.listener(|app, _, _, cx| {
                    crate::phone::selection_tick();
                    app.follow_end();
                    cx.notify();
                }))
        });
        Some(
            div()
                .w_full()
                .px(px(12.))
                .flex()
                .justify_center()
                .px(px(14.))
                .gap(px(16.))
                .children(pill)
                .children(end),
        )
    }

    fn is_away(&self) -> bool {
        is_away(&self.scroll, px(self.work.insets.get().1))
    }

    pub(super) fn follow_end(&self) {
        self.scroll.set_follow_mode(gpui::FollowMode::Tail);
        self.scroll.scroll_to_end();
    }

    fn conversation_footer(&mut self, width: f32, room: f32, cx: &mut Context<Self>) -> Div {
        self.drop_stale_limits();
        let (cards, question) = self.request_cards(width - 28., cx);
        let asks = self.asks_question();
        div()
            .occlude()
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .children(self.thread_banners(room, cx))
            .children(self.reading_bar(cx))
            .when(!cards.is_empty(), |d| {
                d.child(
                    div()
                        .id("requests")
                        .min_h_0()
                        .max_h(px(560.))
                        .overflow_y_scroll()
                        .px(px(14.))
                        .pb(px(10.5))
                        .flex()
                        .flex_col()
                        .gap(px(10.5))
                        .children(cards),
                )
            })
            .children(
                question.map(|card| div().min_h_0().flex().flex_col().px(px(14.)).child(card)),
            )
            .when(
                !asks && !self.opening_unlisted() && !self.is_read_only(),
                |d| match self.subagent_bar(cx) {
                    Some(bar) => d.child(bar),
                    None => d.child(self.composer(cx)),
                },
            )
    }

    #[cfg(all(target_os = "ios", not(test)))]
    pub(super) fn shows_native_thread_header(&self) -> bool {
        (matches!(self.screen, Screen::Thread { .. }) || self.files.is_open())
            && self.transition.is_none()
            && (self.reviewing() || self.terminal.is_open() || !self.draft.has_menu())
            && !self.covers_thread()
    }
}

const FLOAT_ABOVE: f32 = 40.5;
pub(super) const HEADER: f32 = 54.;

/// Fills a pattern such as `M/d` or `dd.MM.y` with the parts of an ISO day.
fn numeric_day(pattern: &str, year: &str, month: &str, day: &str) -> String {
    let short = |part: &str, len: usize| match len {
        2 => part.to_owned(),
        _ => part.trim_start_matches('0').to_owned(),
    };
    let letters: Vec<_> = pattern.chars().filter(|c| *c != '\'').collect();
    letters
        .chunk_by(|a, b| a == b)
        .map(|run| match (run[0], run.len()) {
            ('y', 2) => year[2..].to_owned(),
            ('y', _) => year.to_owned(),
            ('M', len) => short(month, len),
            ('d', len) => short(day, len),
            _ => run.iter().collect(),
        })
        .collect()
}

pub(super) fn tabular() -> gpui::FontFeatures {
    gpui::FontFeatures::new([(gpui::FontFeatureTag::expect_valid(*b"tnum"), 1)])
}

pub(super) const BUBBLE_PART: f32 = 0.85;
pub(super) const BUBBLE_INSET: f32 = 12.25;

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

#[cfg(test)]
mod tests {
    use super::numeric_day;

    #[test]
    fn a_day_reads_in_the_order_of_the_region() {
        for (pattern, day) in [
            ("M/d", "3/7"),
            ("dd.MM.y", "07.03.2025"),
            ("d/M/yy", "7/3/25"),
            ("M. d.", "3. 7."),
        ] {
            assert_eq!(numeric_day(pattern, "2025", "03", "07"), day);
        }
    }
}
