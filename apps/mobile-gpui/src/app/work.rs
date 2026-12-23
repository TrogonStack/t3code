use super::*;
use crate::net::{
    activity::{Activity, Kind as Act, Stage},
    media::Request,
};
use appearance::tint;
use feed::{Item, Row, Shown};
use gpui::Div;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

pub(super) mod agents;
mod ask_text;
mod automation;
mod detail;
mod dividers;
mod images;
mod links;
mod logos;
mod opening;
mod plan;
mod setup;
mod shimmer;
mod sign_in;
mod stream;
mod terminal;

pub(super) use ask_text::ask_text;
pub(super) use sign_in::State as SignIns;

pub(super) const ROW: f32 = 28.;
const ICON: f32 = 21.;
const ICON_GAP: f32 = 5.25;
const LABEL: (f32, f32) = (14., 19.);
const INSET: f32 = 1.75;
const GROUP_HEIGHT: f32 = 256.;
const THOUGHTS_HEIGHT: f32 = 336.;
const EDGE: f32 = 12.;

#[derive(Default)]
pub(super) struct State {
    source: Option<Vec<Entry>>,
    pub(super) rows: Vec<Shown>,
    pub(super) open: HashSet<String>,
    /// The user messages long enough to fold, with what their height was measured for.
    pub(super) tall: HashMap<String, ((usize, u32, u32), bool)>,
    outputs: HashMap<String, Output>,
    thoughts: HashMap<SharedString, gpui::ScrollHandle>,
    code: HashMap<String, Rc<draft::syntax::Source>>,
    latest: Option<(String, bool)>,
    since: Option<i64>,
    pub(super) started_here: bool,
    /// How much of the list's top and bottom the header and the composer cover.
    pub(super) insets: Rc<Cell<(f32, f32)>>,
    shimmer: shimmer::Ticker,
    setup: setup::State,
    automation: automation::State,
    opening: opening::State,
    plans: plan::State,
    streams: HashMap<String, stream::Stream>,
}

impl State {
    pub(super) fn is_open(&self, key: &str) -> bool {
        self.open.contains(key)
    }
}

enum Output {
    Loading,
    Failed(String),
    Ready(Arc<Activity>),
    Gone,
}

fn icon_and_label(icon: Div, label: Div) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(ICON_GAP))
        .child(slot(icon))
        .child(div().min_w_0().truncate().child(label))
}

fn slot(icon: Div) -> Div {
    div()
        .size(px(ICON))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(icon)
}

/// The red that stays readable on both page colors.
pub(super) fn rose(light: bool) -> u32 {
    if light { 0xe11d48 } else { 0xfb7185 }
}

pub(super) fn emerald(light: bool) -> u32 {
    if light { 0x059669 } else { 0x34d399 }
}

impl App {
    pub(super) fn present_entries(&mut self, entries: Vec<Entry>) {
        self.work.source = Some(entries);
        self.refresh_feed();
        if let Some(message) = self.media.jump.take() {
            self.show_message(&message);
        }
    }

    /// Brings a message near the top of the feed, and unfolds the turn that hides it.
    pub(super) fn show_message(&mut self, message: &str) {
        let known = self.work.source.iter().flatten().find_map(|entry| {
            let extras = self.media.rows.get(&entry.id);
            let own = extras.and_then(|extras| extras.message.as_deref());
            (own.unwrap_or(&entry.id) == message).then(|| {
                (
                    entry.id.clone(),
                    extras.and_then(|extras| extras.run.clone()),
                )
            })
        });
        let Some((id, run)) = known else {
            return;
        };
        if self.row_index(&id).is_none()
            && let Some(run) = run
        {
            self.work.open.insert(run);
            self.refresh_feed();
        }
        self.put_row(
            &id,
            0.2 * f32::from(self.scroll.viewport_bounds().size.height),
        );
    }

    /// When the work under way started. Kept once known, so that the clock never jumps back.
    fn work_started(&self) -> Option<i64> {
        if !self.running_turn() || self.setup_holds_turn() {
            return None;
        }
        self.queue
            .state
            .as_ref()
            .and_then(|state| state.started_at.as_deref())
            .and_then(crate::shell_model::timestamp_ms)
            .or_else(|| self.open_row()?.working_since_ms)
            .or_else(|| {
                feed::latest(&self.media.runs)
                    .filter(|run| run.unsettled())
                    .and_then(|run| run.started_ms)
            })
            .or(self.work.since)
            .or_else(|| Some(now_ms()))
    }

    /// Rebuilds the feed when the turn started, ended or got its start time.
    pub(super) fn follow_turn(&mut self) {
        if self.work.source.is_some() && self.work_started() != self.work.since {
            self.refresh_feed();
        }
    }

    pub(super) fn refresh_feed(&mut self) {
        self.follow_latest_run();
        self.work.since = self.work_started();
        let Some(entries) = self.work.source.take() else {
            return;
        };
        let mut rows = feed::present(&feed::Source {
            entries: &entries,
            extras: &self.media.rows,
            runs: &self.media.runs,
            agents: &self.media.agents,
            providers: self.providers(),
            tools: self.settings.prefs.appearance.tools,
            open: &self.work.open,
            since: self.work.since,
            say: &|text| self.local(text),
            count: &|text, n| self.local_count(text, n),
        });
        self.place_setup(&entries, &mut rows);
        self.work.source = Some(entries);
        self.set_rows(rows);
    }

    /// A stopped turn unfolds so that its work can be read, until another turn follows it.
    fn follow_latest_run(&mut self) {
        let Some(run) = feed::latest(&self.media.runs) else {
            return;
        };
        let now = (run.id.clone(), run.unsettled());
        let interrupted = run.interrupted();
        if let Some((id, unsettled)) = self.work.latest.replace(now.clone()) {
            if id != now.0 {
                self.work.open.remove(&id);
            } else if unsettled && interrupted {
                self.work.open.insert(id);
            }
        }
    }

    pub(super) fn row_index(&self, id: &str) -> Option<usize> {
        self.transcript.as_ref()?.iter().position(|e| e.id == id)
    }

    pub(super) fn remeasure_row(&self, id: &str) {
        if let Some(index) = self.row_index(id) {
            self.scroll.remeasure_items(index..index + 1);
        }
    }

    /// Opens or closes part of the feed while the tapped row stays where it is.
    pub(super) fn toggle(&mut self, key: &str, row: &str, cx: &mut Context<Self>) {
        crate::phone::selection_tick();
        let follows = self.scroll.is_following_tail()
            && self.work.since.is_some()
            && self
                .row_index(row)
                .and_then(|index| self.work.rows.get(index))
                .is_some_and(|shown| {
                    matches!(shown.row, Row::Fold { .. }) || key.starts_with("message:")
                });
        let place = (!follows).then(|| self.row_place(row)).flatten();
        if !self.work.open.remove(key) {
            self.work.open.insert(key.to_owned());
        }
        self.refresh_feed();
        self.follow_outputs(cx);
        self.fetch_thoughts(Some(row), cx);
        self.remeasure_row(row);
        if let Some(place) = place {
            self.put_row(row, place);
        }
        cx.notify();
    }

    /// How far below the top of the list a visible row starts.
    fn row_place(&self, id: &str) -> Option<f32> {
        let index = self.row_index(id)?;
        let viewport = self.scroll.viewport_bounds();
        if viewport.size.height <= px(0.) {
            return None;
        }
        let (top, bottom) = self.work.insets.get();
        if self.scroll.logical_scroll_top().item_ix >= self.scroll.item_count() {
            self.scroll
                .scroll_by(px(top + bottom) - viewport.size.height);
        }
        let last = self.scroll.item_count().checked_sub(1)?;
        // Rows that do not fill the list sit at its end, which their bounds leave out.
        let spare = if self.work.started_here {
            px(0.)
        } else {
            let end = self.scroll.bounds_for_item(last)?.bottom();
            (viewport.bottom() - px(bottom) - end).max(px(0.))
        };
        let bounds = self.scroll.bounds_for_item(index)?;
        Some(f32::from(bounds.top() - viewport.top() + spare) - top)
    }

    fn put_row(&self, id: &str, place: f32) {
        if let Some(index) = self.row_index(id) {
            self.scroll.scroll_to(gpui::ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
            self.scroll.scroll_by(px(-place));
        }
    }

    pub(super) fn feed_row(&mut self, index: usize, width: f32, cx: &Context<Self>) -> Option<Div> {
        let shown = self.work.rows.get(index)?.clone();
        let id = shown.entry.id.clone();
        let gap = if shown.continues { 0. } else { 3.5 };
        let p = self.settings.prefs.appearance.palette();
        Some(match shown.row {
            Row::User { .. } | Row::Reply { .. } | Row::Sent | Row::Render => return None,
            Row::Fold {
                key,
                label,
                since,
                open,
            } => self.fold_row(&id, key, label, since, open, cx).mb(px(3.5)),
            Row::Group {
                key,
                symbol,
                logo,
                label,
                shimmer,
                failed,
                open,
                thought,
            } => {
                let spoken = if failed {
                    self.failed_call(&label)
                } else {
                    label.clone()
                };
                let icon = crate::icons::feed(symbol, 14., p.tertiary);
                let icon = self.logo_or(logo.as_ref(), icon, cx);
                let content = if shimmer {
                    self.shimmering(icon, &label, cx)
                } else {
                    icon_and_label(icon, div().child(label))
                };
                let head = self
                    .pressable(format!("work-{key}"), spoken, cx)
                    .child(content)
                    .child(trailing(Some(open), p))
                    .on_click(cx.listener({
                        let (key, id) = (key.clone(), id.clone());
                        move |app, _, _, cx| app.toggle(&key, &id, cx)
                    }));
                div()
                    .when(!thought.is_empty(), |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("thought-{key}")))
                                .px(px(INSET))
                                .flex()
                                .items_start()
                                .gap(px(ICON_GAP))
                                .text_size(px(LABEL.0))
                                .line_height(px(LABEL.1))
                                .text_color(rgb(p.muted))
                                .child(slot(crate::icons::feed("brain", 14., p.tertiary)))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .py(px(1.75))
                                        .line_clamp(4)
                                        .text_ellipsis()
                                        .child(thought),
                                )
                                .on_click(
                                    cx.listener(move |app, _, _, cx| app.toggle(&key, &id, cx)),
                                ),
                        )
                    })
                    .child(head)
            }
            Row::Details(items) => self.group_box(&id, items, width, cx).mb(px(gap)),
            Row::Step {
                item,
                label,
                shimmer,
            } => self
                .step(&item, &label, shimmer, &id, width, cx)
                .mb(px(gap)),
            Row::Question(item) => {
                let label = item.activity.row.clone();
                self.step(&item, &label, false, &id, width, cx).mb(px(gap))
            }
            Row::Notice(item) if item.activity.ask.is_some() => div().children(
                item.activity
                    .ask
                    .as_ref()
                    .map(|ask| self.ask_row(ask, cx).mb(px(gap))),
            ),
            Row::Notice(item) if item.activity.kind == Act::Error => {
                self.failure(&item, cx).mb(px(gap))
            }
            Row::Notice(item) => {
                let label = item.activity.label.clone();
                self.step(&item, &label, false, &id, width, cx).mb(px(gap))
            }
            Row::Plan(item) => self.plan_card(&item, &id, width, cx).mb(px(10.5)),
            Row::Images(images) => self.images_row(&id, images, width, cx).mb(px(7.)),
            Row::Mark(mark) => self.mark(&id, mark, cx).mb(px(10.5)),
            Row::App(app) => self.app_row(&app, width, cx),
            Row::Setup(look) => self.setup_row(&look, cx),
            Row::Agents(items) => self.agents(&id, items, cx).mb(px(3.5)),
            Row::Thinking(label) => self.thinking(&label, cx),
        })
    }

    fn thinking(&self, label: &str, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        div()
            .min_h(px(ROW))
            .px(px(INSET))
            .flex()
            .items_center()
            .text_size(px(LABEL.0))
            .line_height(px(LABEL.1))
            .text_color(rgb(p.muted))
            .debug_selector(|| "thinking".into())
            .child(self.shimmering(crate::icons::feed("brain", 14., p.tertiary), label, cx))
    }

    /// The rows that a turn will fill, while the message that starts it is on its way.
    pub(super) fn pending_turn(&self, cx: &Context<Self>) -> Option<Div> {
        let working = self.work.rows.iter().any(|shown| {
            matches!(
                shown.row,
                Row::Fold { since: Some(_), .. } | Row::Thinking(_)
            )
        });
        (!working).then(|| {
            let fold = self.fold_line().debug_selector(|| "pending-fold".into());
            div()
                .child(fold.mb(px(3.5)).child(self.local("Pending")))
                .child(self.thinking(&self.local("Sending…"), cx))
        })
    }

    fn fold_line(&self) -> Div {
        let p = self.settings.prefs.appearance.palette();
        div()
            .min_h(px(39.5))
            .w_full()
            .px(px(7.))
            .flex()
            .items_center()
            .gap(px(7.))
            .border_b(px(1.))
            .border_color(tint(p.line, 0.7))
            .text_size(px(LABEL.0))
            .line_height(px(LABEL.1))
            .font_weight(crate::MEDIUM)
            .font_features(conversation::tabular())
            .text_color(rgb(p.muted))
    }

    /// A rounded button with a word on it, which does nothing while `busy`.
    pub(in crate::app) fn text_button(
        &self,
        id: &str,
        symbol: Option<&'static str>,
        label: &str,
        busy: bool,
    ) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let color = if busy { p.muted } else { p.text };
        let label = self.local(label);
        let id = id.to_owned();
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .min_h(px(44.))
            .px(px(21.))
            .rounded_full()
            .bg(rgb(if busy { p.subtle_strong } else { p.subtle }))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .text_size(px(16.))
            .line_height(px(23.))
            .font_weight(crate::MEDIUM)
            .text_color(rgb(color))
            .children(symbol.map(|symbol| crate::icons::feed(symbol, 18., color)))
            .child(label)
            .when(!busy, |d| d.active(|d| d.opacity(0.7)))
    }

    fn failed_call(&self, preview: &str) -> String {
        self.local("{preview}, tool call failed")
            .replace("{preview}", preview)
    }

    /// The tappable line that every kind of work shares.
    fn pressable(&self, id: String, label: String, _: &Context<Self>) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id)
            .role(gpui::Role::Button)
            .aria_label(label)
            .min_h(px(ROW))
            .px(px(INSET))
            .rounded(px(5.25))
            .flex()
            .items_center()
            .gap(px(ICON_GAP))
            .text_size(px(LABEL.0))
            .line_height(px(LABEL.1))
            .text_color(rgb(p.muted))
            .active(|d| d.bg(rgb(p.subtle)))
    }

    fn fold_row(
        &self,
        row: &str,
        key: String,
        label: String,
        since: Option<i64>,
        open: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let line = self.fold_line();
        if let Some(since) = since {
            let seconds = (now_ms() - since) / 1000;
            let time = if seconds > 0 {
                feed::duration(seconds * 1000)
            } else {
                "0s".into()
            };
            let chip = self.work.setup.chip(row).then(|| self.setup_chip(cx));
            return line
                .relative()
                .debug_selector(|| "working-fold".into())
                .child(
                    self.local("Working for {duration}")
                        .replace("{duration}", &time),
                )
                .child(self.ticking(cx))
                .children(chip.flatten());
        }
        let id = format!("fold-{key}");
        let row = row.to_owned();
        div().child(
            line.id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .active(|d| d.opacity(0.6))
                .child(label)
                .child(crate::icons::feed(
                    if open {
                        "chevron.down"
                    } else {
                        "chevron.right"
                    },
                    15.,
                    p.tertiary,
                ))
                .on_click(cx.listener(move |app, _, _, cx| app.toggle(&key, &row, cx))),
        )
    }

    fn group_box(&mut self, row: &str, items: Vec<Item>, width: f32, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        if items
            .iter()
            .all(|item| item.activity.kind == Act::Reasoning)
        {
            return self.thoughts(&items, row, THOUGHTS_HEIGHT, width, cx);
        }
        let steps: Vec<_> = items
            .iter()
            .map(|item| {
                let label = item.activity.row.clone();
                self.step(item, &label, false, row, width, cx)
            })
            .collect();
        let edge = |top: bool| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .h(px(EDGE))
                .map(|d| if top { d.top_0() } else { d.bottom_0() })
                .bg(gpui::linear_gradient(
                    if top { 0. } else { 180. },
                    gpui::linear_color_stop(tint(p.bg, 0.), 0.),
                    gpui::linear_color_stop(rgb(p.bg), 1.),
                ))
        };
        let tall = steps.len() as f32 * (ROW + 1.) > GROUP_HEIGHT;
        div()
            .relative()
            .child(
                div()
                    .id(SharedString::from(format!("group-{row}")))
                    .max_h(px(GROUP_HEIGHT))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .when(tall, |d| d.py(px(EDGE)))
                    .children(steps.into_iter().map(|step| step.flex_none())),
            )
            .when(tall, |d| d.child(edge(true)).child(edge(false)))
    }

    /// One tool call, with its input and output below once it is open.
    fn step(
        &mut self,
        item: &Item,
        label: &str,
        shimmer: bool,
        row: &str,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let light = self.settings.prefs.appearance.is_light();
        let activity = &item.activity;
        let signed_in = self.signed_in(activity);
        let turned_off = signed_in == Some(false) && self.server_off(activity);
        let signs_in = signed_in == Some(false) && !turned_off;
        let expands = activity.expands && !signs_in;
        let open = expands && self.work.open.contains(&item.id);
        let destructive = activity.kind != Act::Notice
            && !activity.limited
            && matches!(activity.symbol, "exclamationmark.triangle" | "xmark");
        let failed = activity.failed || activity.stage == Stage::Failed;
        let icon = if activity.limited {
            rgb(p.warning)
        } else if destructive {
            rgb(rose(light))
        } else if failed {
            tint(p.danger, 0.4)
        } else {
            rgb(p.tertiary)
        };
        let title = self.linked_title(activity);
        let (label, preview) = match &title {
            Some(title) => (title.as_str(), String::new()),
            None => (label, activity.preview.clone()),
        };
        let mut spoken = label.to_owned();
        if !preview.is_empty() {
            spoken = format!("{spoken}: {preview}");
        }
        if failed {
            spoken = self.failed_call(&spoken);
        }
        if signed_in == Some(true) {
            spoken = self
                .local("{preview}, signed in")
                .replace("{preview}", &spoken);
        } else if turned_off {
            spoken = self
                .local("{preview}, turned off")
                .replace("{preview}", &spoken);
        }
        let copied = self.is_copied(&item.id);
        let label = match activity.stage {
            _ if !open || activity.kind != Act::Reasoning => label.to_owned(),
            Stage::Running => self.local("Thinking"),
            _ => self.local("Thought"),
        };
        let label = label.as_str();
        let logo = activity
            .logo
            .as_ref()
            .or_else(|| activity.origin.as_ref()?.logo.as_ref());
        let symbol = crate::icons::feed(activity.symbol, 14., p.tertiary).text_color(icon);
        let symbol = self.logo_or(logo, symbol, cx);
        let content = if shimmer && !open {
            self.shimmering(symbol, label, cx)
        } else {
            icon_and_label(
                symbol,
                div()
                    .truncate()
                    .when(activity.limited || destructive, |d| {
                        d.font_weight(crate::MEDIUM).text_color(icon)
                    })
                    .child(if preview.is_empty() {
                        gpui::StyledText::new(label.to_owned())
                    } else {
                        let end = label.len();
                        let text = format!("{label}  {preview}");
                        let size = text.len();
                        gpui::StyledText::new(text).with_highlights([(
                            end..size,
                            gpui::HighlightStyle {
                                color: Some(
                                    rgb(if open || activity.answers.is_empty() {
                                        p.muted
                                    } else {
                                        p.text
                                    })
                                    .into(),
                                ),
                                ..Default::default()
                            },
                        )])
                    }),
            )
        };
        let id = item.id.clone();
        let head = self
            .pressable(format!("work-{id}"), spoken, cx)
            .child(content)
            .when(copied, |d| d.child(self.copied_mark(light)))
            .children(signed_in.filter(|_| !copied).map(|done| {
                let (text, color) = if done {
                    ("Signed in", emerald(light))
                } else if turned_off {
                    ("Turned off", p.muted)
                } else {
                    ("Sign in", p.accent)
                };
                div()
                    .flex_none()
                    .pr(px(3.5))
                    .font_weight(crate::MEDIUM)
                    .text_color(rgb(color))
                    .child(self.local(text))
            }))
            .children(
                activity
                    .link
                    .as_ref()
                    .zip(title.as_deref())
                    .and_then(|(link, title)| {
                        (!link.whole)
                            .then(|| self.thread_link(&id, link, title, cx))
                            .flatten()
                    }),
            )
            .children(
                (activity.kind == Act::Interrupt)
                    .then(|| self.retry_preparation(&item.id, cx))
                    .flatten(),
            )
            .when(failed && logo.is_some(), |d| {
                d.child(
                    div()
                        .size(px(14.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            crate::icons::feed("xmark", 11., p.danger)
                                .text_color(tint(p.danger, 0.4)),
                        ),
                )
            })
            .child(trailing(expands.then_some(open), p))
            .when_some(
                activity.sign_in.clone().filter(|_| signs_in),
                |d, target| {
                    d.on_click(cx.listener(move |app, _, window, cx| {
                        app.open_sign_in(target.clone(), window, cx)
                    }))
                },
            )
            .when_some(
                activity.link.clone().filter(|link| link.whole),
                |d, link| {
                    d.role(gpui::Role::Link)
                        .on_click(cx.listener(move |app, _, _, cx| app.open_linked(&link, cx)))
                },
            )
            .when(expands, |d| {
                let (key, row, item) = (id.clone(), row.to_owned(), activity.clone());
                d.on_click(cx.listener(move |app, _, _, cx| {
                    app.toggle(&key, &row, cx);
                    if item.body.omitted
                        && app.work.open.contains(&key)
                        && !app.streams_output(&item)
                    {
                        app.fetch_output(&key, &row, cx);
                    }
                }))
            });
        let copy = cx.listener({
            let item = item.clone();
            move |app: &mut Self, _: &(), _, cx| {
                let text = match app.work.outputs.get(&item.id) {
                    Some(Output::Ready(full)) => full.copy(),
                    _ => item.activity.copy(),
                };
                app.copy_as(item.id.clone(), text, cx);
            }
        });
        div()
            .child(media::on_hold(div().child(head), copy))
            .when(open, |d| d.child(self.detail(item, row, width, cx)))
    }

    fn copied_mark(&self, light: bool) -> Div {
        div()
            .flex_none()
            .pr(px(3.5))
            .text_size(px(11.))
            .line_height(px(14.))
            .font_weight(crate::MEDIUM)
            .text_color(rgb(emerald(light)))
            .child(self.local("Copied"))
    }

    /// An error that ended the turn, with what the provider said.
    fn usage_limit(&self, resets: Option<i64>) -> String {
        let Some(at) = resets else {
            return self.local("Usage limit reached.");
        };
        let zone = iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into());
        let time = format!("{}, {} ({zone})", day(at), self.clock_time(at));
        self.local("Usage limit reached. Retry after {resetTime}.")
            .replace("{resetTime}", &time)
    }

    fn failure(&self, item: &Item, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let light = self.settings.prefs.appearance.is_light();
        let activity = &item.activity;
        let (icon, text) = if activity.limited {
            (p.warning, p.warning)
        } else {
            (p.danger, rose(light))
        };
        let time = item.created.or(activity.ended_ms);
        let body = div()
            .py(px(3.5))
            .px(px(INSET))
            .text_size(px(LABEL.0))
            .line_height(px(LABEL.1))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(ICON_GAP))
                    .child(slot(crate::icons::feed(
                        "exclamationmark.circle",
                        14.,
                        icon,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(crate::MEDIUM)
                            .text_color(rgb(text))
                            .child(if activity.limited {
                                self.usage_limit(activity.resets_ms)
                            } else {
                                activity.label.clone()
                            }),
                    )
                    .when(self.is_copied(&item.id), |d| {
                        d.child(self.copied_mark(light))
                    })
                    .children(time.map(|at| {
                        div()
                            .flex_none()
                            .text_size(px(13.))
                            .line_height(px(17.))
                            .text_color(rgb(p.muted))
                            .child(format!("{} at {}", day(at), self.clock_time(at)))
                    })),
            )
            .when(!activity.limited && !activity.message.is_empty(), |d| {
                d.child(
                    div()
                        .ml(px(24.5))
                        .text_color(rgb(p.text))
                        .child(activity.message.clone()),
                )
            })
            .children(
                self.retry_preparation(&item.id, cx)
                    .map(|retry| div().ml(px(24.5)).mt(px(7.)).flex().child(retry)),
            )
            .children(activity.verify.clone().map(|url| {
                let label = self.local("Verify Google account");
                div().ml(px(24.5)).mt(px(5.25)).pb(px(3.5)).flex().child(
                    controls::row_button("verify-account", label.into())
                        .px(px(12.))
                        .rounded_full()
                        .bg(rgb(p.subtle_strong))
                        .text_color(rgb(p.text))
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            }));
        let copy = cx.listener({
            let item = item.clone();
            move |app: &mut Self, _: &(), _, cx| {
                app.copy_as(item.id.clone(), item.activity.copy(), cx)
            }
        });
        media::on_hold(
            div()
                .debug_selector({
                    let id = item.id.clone();
                    move || format!("work-{id}")
                })
                .child(body),
            copy,
        )
    }
}

/// The month and the day, such as "Mar 14".
pub(super) fn day(at: i64) -> String {
    let date = crate::usage_data::format_date_time_medium(at, &swipe::zone());
    date.split(", ").next().unwrap_or_default().to_owned()
}

/// The column on the right that holds the chevron of rows that open.
fn trailing(open: Option<bool>, p: appearance::Palette) -> Div {
    div()
        .size(px(14.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .children(open.map(|open| {
            crate::icons::feed(
                if open { "chevron.up" } else { "chevron.down" },
                11.,
                p.tertiary,
            )
        }))
}

#[cfg(test)]
mod tests;
