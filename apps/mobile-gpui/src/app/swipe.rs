use super::*;
use crate::icons::Icon;
use crate::net::lifecycle::{Action, Reply, Request};
use crate::shell_model::Section;
use crate::snooze::{Choice, Label};
use crate::usage_data::{Zone, format_clock_time};
use gpui::{
    Anchor, DispatchPhase, Div, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, PlatformInput,
    Point, Role, ScrollDelta, ScrollEvent, ScrollSource, Stateful, TouchPhase,
};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const SLOT: f32 = 58.;
/// GPUI's own allowance for a tap, which it drops for a touch that stops momentum.
const SLOP: f64 = 8.;
const SETTLE: Duration = Duration::from_millis(220);
/// How long a confirmed row waits for the list to move it before it returns.
const GRACE: Duration = Duration::from_secs(3);

pub(super) type Key = (Owner, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Archive,
    Settle,
    Unsettle,
    Wake,
    Snooze,
    Unarchive,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Actions {
    pub primary: Act,
    pub secondary: Option<Act>,
}

#[derive(Default)]
struct Row {
    offset: f32,
    motion: Option<(Instant, f32)>,
    sent: Option<Act>,
    armed: bool,
}

struct SnoozeMenu {
    key: Key,
    at: Point<Pixels>,
    choices: Vec<Choice>,
}

struct Drag {
    key: Key,
    actions: Actions,
    /// False until the touch has moved sideways.
    claimed: bool,
}

#[derive(Default)]
pub(super) struct State {
    rows: HashMap<Key, Row>,
    drag: Option<Drag>,
    /// How far a touch that stopped momentum has moved without picking a direction.
    undecided: Option<Point<Pixels>>,
    /// The last touch was a swipe, so any momentum still running moves nothing.
    coasting: bool,
    menu: Option<SnoozeMenu>,
    /// How far a row travels to leave the screen.
    width: f32,
    warning: Option<String>,
}

impl Act {
    fn of(action: &Action) -> Self {
        match action {
            Action::Archive => Self::Archive,
            Action::Settle => Self::Settle,
            Action::Unsettle => Self::Unsettle,
            Action::Snooze(_) => Self::Snooze,
            Action::Wake | Action::Fork { .. } => Self::Wake,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Archive => "Archive",
            Self::Settle => "Settle",
            Self::Unsettle => "Un-settle",
            Self::Wake => "Wake",
            Self::Snooze => "Snooze",
            Self::Unarchive => "Unarchive",
            Self::Delete => "Delete",
        }
    }

    fn icon(self, size: f32, color: u32) -> Div {
        let (icon, symbol) = match self {
            Self::Archive => (Icon::Rows, "archivebox"),
            Self::Settle => (Icon::Check, "checkmark"),
            Self::Unsettle | Self::Unarchive => (Icon::Compose, "arrow.uturn.backward"),
            Self::Wake | Self::Snooze => (Icon::Clock, "clock"),
            Self::Delete => (Icon::Close, "trash"),
        };
        icon.sized_symbol(symbol, size, color)
    }
}

impl Actions {
    fn width(self) -> f32 {
        if self.secondary.is_some() {
            SLOT * 2.
        } else {
            SLOT
        }
    }

    fn full(self, width: f32) -> f32 {
        (self.width() + 44.).max(width * 0.58)
    }
}

impl Row {
    /// `offset` is where the row comes to rest, and `motion` where it started from.
    fn offset(&self, now: Instant) -> f32 {
        let Some((start, from)) = self.motion else {
            return self.offset;
        };
        let t = now.duration_since(start).as_secs_f32() / SETTLE.as_secs_f32();
        self.offset + (from - self.offset) * (1. - t.min(1.)).powi(3)
    }

    fn settle(&mut self, to: f32, now: Instant, still: bool) {
        self.motion = (!still).then(|| (now, self.offset(now)));
        self.offset = to;
        self.armed = false;
    }
}

impl State {
    pub(super) fn has_menu(&self) -> bool {
        self.menu.is_some()
    }

    pub(super) fn moving(&self) -> bool {
        self.rows.values().any(|row| row.motion.is_some())
    }

    pub(super) fn clear(&mut self) {
        *self = Self {
            width: self.width,
            // Momentum belongs to the window and outlives the screen.
            coasting: self.coasting,
            warning: self.warning.take(),
            ..Self::default()
        };
    }

    pub(super) fn resize(&mut self, width: f32) {
        if self.width != width {
            self.width = width;
            for row in self.rows.values_mut().filter(|row| row.sent.is_some()) {
                row.offset = width;
            }
        }
    }

    fn sent(&self, key: &Key) -> bool {
        self.rows.get(key).is_some_and(|row| row.sent.is_some())
    }

    pub(super) fn disconnected(&mut self, owner: Owner) {
        self.rows.retain(|(id, _), _| *id != owner);
        self.drag.take_if(|drag| drag.key.0 == owner);
        self.menu.take_if(|menu| menu.key.0 == owner);
    }

    /// Only `keep` may stay open; a row whose request is out stays until its answer.
    fn close(&mut self, keep: Option<&Key>, now: Instant, still: bool) -> bool {
        let mut closed = false;
        for (key, row) in &mut self.rows {
            if row.sent.is_none() && Some(key) != keep && row.offset > 0. {
                row.settle(0., now, still);
                closed = true;
            }
        }
        closed
    }
}

pub(super) fn zone() -> Zone {
    iana_time_zone::get_timezone()
        .map(Zone::Local)
        .unwrap_or(Zone::Utc)
}

fn sideways(delta: Point<Pixels>) -> bool {
    delta.x.abs() > delta.y.abs()
}

fn click(position: Point<Pixels>, window: &mut Window, cx: &mut gpui::App) {
    let down = MouseDownEvent {
        button: MouseButton::Left,
        position,
        click_count: 1,
        ..Default::default()
    };
    let up = MouseUpEvent {
        button: MouseButton::Left,
        position,
        click_count: 1,
        ..Default::default()
    };
    window.dispatch_event(PlatformInput::MouseDown(down), cx);
    window.dispatch_event(PlatformInput::MouseUp(up), cx);
}

pub(super) fn thread_actions(
    env: &Environment,
    row: &ThreadRow,
    section: Section,
    now: i64,
) -> Option<Actions> {
    if env.status != Status::Connected
        || !env.access.operate
        || row.id.starts_with("coordination-project.")
    {
        return None;
    }
    let info = env.info.as_deref();
    if section == Section::Snoozed {
        return Some(Actions {
            primary: Act::Wake,
            secondary: None,
        });
    }
    let primary = match section {
        _ if !info.is_some_and(|i| i.settles) => Act::Archive,
        Section::Settled => Act::Unsettle,
        _ => Act::Settle,
    };
    let secondary = (info.is_some_and(|i| i.snoozes) && row.can_snooze(now)).then_some(Act::Snooze);
    Some(Actions { primary, secondary })
}

impl App {
    /// A tap while a row is open closes it and does nothing else.
    pub(super) fn close_swipes(&mut self, cx: &mut Context<Self>) -> bool {
        let still = motion::reduce_motion(cx);
        let closed = self
            .swipe
            .close(None, cx.background_executor().now(), still);
        if closed {
            cx.notify();
        }
        closed
    }

    pub(super) fn dismiss_snooze(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.swipe.menu.take().is_some();
        if open {
            self.close_swipes(cx);
            cx.notify();
        }
        open
    }

    pub(super) fn advance_swipes(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let dragging = self.swipe.drag.as_ref().map(|drag| drag.key.clone());
        self.swipe.rows.retain(|key, row| {
            row.motion
                .take_if(|(start, _)| now.duration_since(*start) >= SETTLE);
            row.motion.is_some()
                || row.offset > 0.
                || row.sent.is_some()
                || dragging.as_ref() == Some(key)
        });
        cx.notify();
    }

    /// A row that left the list, or moved to a section with other actions, is done.
    pub(super) fn reconcile_swipes(&mut self, now: i64) {
        if self.swipe.rows.is_empty() && self.swipe.drag.is_none() {
            return;
        }
        let mut current = HashMap::new();
        for item in &self.list_rows {
            if let inbox::Item::Thread(owner, row, section) = item
                && let Some(env) = self.environments.iter().find(|e| e.id == *owner)
                && let Some(actions) = thread_actions(env, row, *section, now)
            {
                current.insert((*owner, row.id.as_str()), actions.primary);
            }
        }
        let primary = |(owner, id): &Key| current.get(&(*owner, id.as_str())).copied();
        // A drag must not commit an action the row no longer shows.
        let ended = self
            .swipe
            .drag
            .take_if(|drag| primary(&drag.key) != Some(drag.actions.primary));
        self.swipe.rows.retain(|key, row| {
            ended.as_ref().is_none_or(|drag| drag.key != *key)
                && primary(key).is_some_and(|act| row.sent.is_none_or(|sent| sent == act))
        });
    }

    /// Sees every touch scroll first. GPUI sends a whole gesture to whatever is under its
    /// starting point, which changes when the list moves, so only the start belongs to a row.
    pub(super) fn swipe_touch(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        if event.source != ScrollSource::Touch {
            return;
        }
        let mut delta = delta;
        match event.touch_phase {
            TouchPhase::Started => {
                let moved = delta != Point::default();
                self.swipe.drag = None;
                self.swipe.undecided = (!moved).then(Point::default);
                self.swipe.coasting &= !moved;
                if moved && !sideways(delta) {
                    self.close_swipes(cx);
                }
                return;
            }
            TouchPhase::Cancelled => self.swipe.undecided = None,
            phase => {
                if let Some(total) = self.swipe.undecided {
                    delta += total;
                    // Nothing was seen moving under a swipe's momentum, so a touch that stops it
                    // can still be a tap. One that stops a visible scroll drags straight away.
                    let slop = if self.swipe.coasting { SLOP } else { 0. };
                    if delta.magnitude() > slop {
                        self.swipe.undecided = None;
                        self.swipe.coasting = false;
                        if sideways(delta) {
                            self.claim_swipe(cx);
                        } else {
                            self.swipe.drag = None;
                            self.close_swipes(cx);
                        }
                    } else if phase == TouchPhase::Ended {
                        self.swipe.undecided = None;
                        self.swipe.drag = None;
                        if self.swipe.coasting {
                            let position = event.position;
                            window.defer(cx, move |window, cx| click(position, window, cx));
                        }
                    } else {
                        self.swipe.undecided = Some(delta);
                    }
                }
                if self.swipe.coasting {
                    cx.stop_propagation();
                }
            }
        }
        if self.swipe.drag.as_ref().is_some_and(|drag| drag.claimed) {
            cx.stop_propagation();
            self.drag_swipe(f32::from(delta.x), event.touch_phase, cx);
        }
    }

    fn start_swipe(
        &mut self,
        key: &Key,
        actions: Actions,
        event: &ScrollEvent,
        cx: &mut Context<Self>,
    ) {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        if event.source != ScrollSource::Touch
            || event.touch_phase != TouchPhase::Started
            || self.swipe.sent(key)
        {
            return;
        }
        let sideways = sideways(delta);
        if !sideways && self.swipe.undecided.is_none() {
            return;
        }
        self.swipe.drag = Some(Drag {
            key: key.clone(),
            actions,
            claimed: false,
        });
        if sideways {
            cx.stop_propagation();
            self.claim_swipe(cx);
            self.drag_swipe(f32::from(delta.x), event.touch_phase, cx);
        }
    }

    fn claim_swipe(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let still = motion::reduce_motion(cx);
        if let Some(drag) = &mut self.swipe.drag {
            drag.claimed = true;
            let key = drag.key.clone();
            self.swipe.close(Some(&key), now, still);
        }
    }

    fn drag_swipe(&mut self, delta: f32, phase: TouchPhase, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let still = motion::reduce_motion(cx);
        let width = self.swipe.width;
        let Some(Drag { key, actions, .. }) = &self.swipe.drag else {
            return;
        };
        let (key, actions) = (key.clone(), *actions);
        let row = self.swipe.rows.entry(key.clone()).or_default();
        row.offset = (row.offset(now) - delta).clamp(0., width);
        row.motion = None;
        let armed = row.offset >= actions.full(width);
        if armed && !row.armed {
            crate::phone::selection_tick();
        }
        row.armed = armed;
        match phase {
            TouchPhase::Ended => {
                self.swipe.drag = None;
                self.swipe.coasting = true;
                if armed {
                    self.act(&key, actions.primary, cx);
                } else {
                    let open = row.offset >= actions.width() * 0.42;
                    row.settle(if open { actions.width() } else { 0. }, now, still);
                }
            }
            TouchPhase::Cancelled => {
                self.swipe.drag = None;
                row.settle(0., now, still);
            }
            _ => {}
        }
        cx.notify();
    }

    fn act(&mut self, key: &Key, act: Act, cx: &mut Context<Self>) {
        if self.swipe.sent(key) {
            return;
        }
        let action = match act {
            Act::Archive => Action::Archive,
            Act::Settle => Action::Settle,
            Act::Unsettle => Action::Unsettle,
            Act::Wake => Action::Wake,
            Act::Snooze => return,
            Act::Unarchive | Act::Delete => {
                self.close_swipes(cx);
                self.archive_swiped(key, act == Act::Delete);
                cx.notify();
                return;
            }
        };
        let now = cx.background_executor().now();
        let still = motion::reduce_motion(cx);
        let sent = self.organize(key, action);
        let row = self.swipe.rows.entry(key.clone()).or_default();
        row.sent = sent.then_some(act);
        row.settle(if sent { self.swipe.width } else { 0. }, now, still);
        cx.notify();
    }

    fn organize(&mut self, key: &Key, action: Action) -> bool {
        let (owner, thread) = key.clone();
        // Another part of the app may have replaced the warning since.
        if self
            .swipe
            .warning
            .take()
            .is_some_and(|w| self.save_warning.as_ref() == Some(&w))
        {
            self.save_warning = None;
        }
        let sent = self
            .environments
            .iter()
            .find(|e| e.id == owner && e.status == Status::Connected && e.access.operate)
            .is_some_and(|env| {
                let request = Request {
                    epoch: env.access.epoch,
                    thread,
                    action: action.clone(),
                };
                self.commands
                    .try_send((owner, Command::Lifecycle(request)))
                    .is_ok()
            });
        if !sent {
            self.organize_failed(&action);
        }
        sent
    }

    fn organize_failed(&mut self, action: &Action) {
        self.swipe_warning(match action {
            Action::Archive => "The thread could not be archived.",
            Action::Settle => "The thread could not be settled.",
            Action::Unsettle => "The thread could not be un-settled.",
            Action::Snooze(_) => "The thread could not be snoozed.",
            Action::Wake => "The thread could not be woken.",
            Action::Fork { .. } => "The thread could not be forked.",
        });
    }

    fn swipe_warning(&mut self, text: &'static str) {
        let text = self.local(text);
        self.swipe.warning = Some(text.clone());
        self.save_warning = Some(text);
    }

    pub(super) fn receive_lifecycle(&mut self, owner: Owner, reply: Reply, cx: &mut Context<Self>) {
        let current = self
            .environments
            .iter()
            .any(|e| e.id == owner && e.access.epoch == reply.request.epoch);
        if !current {
            return;
        }
        let key = (owner, reply.request.thread);
        let act = Act::of(&reply.request.action);
        if !reply.saved {
            self.organize_failed(&reply.request.action);
            self.return_row(&key, act, cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GRACE).await;
            let _ = this.update(cx, |app, cx| app.return_row(&key, act, cx));
        })
        .detach();
    }

    fn return_row(&mut self, key: &Key, act: Act, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let still = motion::reduce_motion(cx);
        if let Some(row) = self.swipe.rows.get_mut(key)
            && row.sent.take_if(|sent| *sent == act).is_some()
        {
            row.settle(0., now, still);
        }
        cx.notify();
    }

    fn open_snooze(&mut self, key: Key, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.swipe.sent(&key) {
            return;
        }
        let Some(info) = self
            .environments
            .iter()
            .find(|e| e.id == key.0)
            .and_then(|e| e.info.as_deref())
        else {
            return;
        };
        let choices = crate::snooze::menu(&info.snooze_presets, now_ms(), &zone());
        self.swipe.menu = Some(SnoozeMenu { key, at, choices });
        cx.notify();
    }

    fn pick_snooze(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(menu) = self.swipe.menu.take() else {
            return;
        };
        self.close_swipes(cx);
        if let Some(until) = menu.choices.get(index).and_then(|c| c.until(now_ms())) {
            self.organize(&menu.key, Action::Snooze(until));
        } else {
            self.swipe_warning("That snooze time has passed. Choose another time.");
        }
        cx.notify();
    }

    fn swipe_button(
        &self,
        key: &Key,
        act: Act,
        primary: bool,
        slim: bool,
        fade: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let (circle, icon) = if slim { (28., 13.) } else { (36., 15.) };
        let (bg, tint) = match act {
            Act::Delete => (rgb(0xff4545).into(), 0xffffff),
            _ if primary => (gpui::Hsla::from(rgb(p.accent)), 0xffffff),
            _ => (rgb(p.text).opacity(0.12).into(), p.text),
        };
        let label = self.local(act.label());
        let slot = if primary { "primary" } else { "secondary" };
        let id = format!("swipe-{slot}-{}-{}", key.0, key.1);
        let key = key.clone();
        div()
            .id(id.clone())
            .debug_selector(|| id)
            .role(Role::Button)
            .aria_label(label.clone())
            .h_full()
            .flex()
            .flex_col()
            .justify_center()
            .map(|d| {
                if primary {
                    d.flex_1().min_w(px(SLOT))
                } else {
                    d.w(px(SLOT)).flex_none().opacity(1. - fade)
                }
            })
            .child(
                div()
                    .mx(px((SLOT - circle) / 2.))
                    .h(px(circle))
                    .pl(px((circle - icon) / 2.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(bg)
                    .child(act.icon(icon, tint)),
            )
            .child(
                div()
                    .mt(px(2.))
                    .w_full()
                    .text_center()
                    .truncate()
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .text_color(rgb(p.muted))
                    .opacity(1. - fade)
                    .child(label),
            )
            .on_click(cx.listener(move |app, event: &ClickEvent, _, cx| {
                if act == Act::Snooze {
                    app.open_snooze(key.clone(), event.position(), cx);
                } else {
                    app.act(&key, act, cx);
                }
            }))
    }

    pub(super) fn swipe_row(
        &self,
        key: Key,
        actions: Option<Actions>,
        slim: bool,
        bg: u32,
        content: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Div {
        let row = div().relative().w_full().overflow_hidden();
        let Some(actions) = actions else {
            return row.child(content);
        };
        let state = self.swipe.rows.get(&key);
        let offset = state.map_or(0., |r| r.offset(cx.background_executor().now()));
        let width = self.swipe.width;
        let full = actions.full(width);
        let past = |from: f32, to: f32| ((offset - from) / (to - from).max(1.)).clamp(0., 1.);
        let sent = state.is_some_and(|r| r.sent.is_some());
        let target = key.clone();
        row.when(offset > 0., |d| {
            let fade = past(actions.width(), full);
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(offset.max(actions.width())))
                    .flex()
                    .when(sent, |d| d.opacity(1. - past(full, width)))
                    .child(self.swipe_button(&key, actions.primary, true, slim, fade, cx))
                    .children(
                        actions
                            .secondary
                            .map(|act| self.swipe_button(&key, act, false, slim, fade, cx)),
                    ),
            )
        })
        .child(content.when(offset > 0., |d| d.relative().left(px(-offset)).bg(rgb(bg))))
        .on_scroll(cx.listener(move |app, event: &ScrollEvent, _, cx| {
            app.start_swipe(&target, actions, event, cx)
        }))
    }

    pub(super) fn swipe_listener(&self, cx: &Context<Self>) -> impl IntoElement {
        let app = cx.weak_entity();
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = app.update(cx, |app, cx| app.swipe_touch(event, window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    pub(super) fn snooze_menu(&self, cx: &Context<Self>) -> Option<Div> {
        let menu = self.swipe.menu.as_ref()?;
        let p = self.settings.prefs.appearance.palette();
        let ink = rgb(p.text);
        let zone = zone();
        let twelve = crate::phone::twelve_hour();
        let heading = self.local("Snooze until");
        let options = menu.choices.iter().enumerate().map(|(index, choice)| {
            let label = match choice.label {
                Label::Text(text) => self.local(text),
                Label::Count(text, count) => self.local_count(text, count),
            };
            let when = choice.wake_ms.map(|at| {
                let time = format_clock_time(at, &zone, twelve);
                match choice.day {
                    Some(day) => format!("{} {time}", self.local(day)),
                    None => time,
                }
            });
            let id = format!("snooze-{index}");
            div()
                .id(id.clone())
                .debug_selector(|| id)
                .role(Role::MenuItem)
                .aria_label(label.clone())
                .min_h(px(42.))
                .px(px(17.))
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(17.))
                .text_color(ink)
                .child(div().flex_1().min_w_0().truncate().child(label))
                .children(when.map(|when| {
                    div()
                        .flex_none()
                        .text_size(px(14.))
                        .text_color(rgb(p.muted))
                        .child(when)
                }))
                .on_click(cx.listener(move |app, _, _, cx| app.pick_snooze(index, cx)))
        });
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("dismiss-snooze")
                        .debug_selector(|| "dismiss-snooze".into())
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_back_gesture(cx.listener(Self::back_gesture))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.dismiss_snooze(cx);
                        })),
                )
                .child(
                    gpui::anchored()
                        .anchor(Anchor::TopRight)
                        .position(menu.at)
                        .snap_to_window_with_margin(px(14.))
                        .child(
                            div()
                                .debug_selector(|| "snooze-menu".into())
                                .occlude()
                                .on_back_gesture(cx.listener(Self::back_gesture))
                                .w(px(280.))
                                .flex()
                                .flex_col()
                                .rounded(px(30.))
                                .shadow_lg()
                                .bg(rgb(p.panel).blend(ink.opacity(0.065)))
                                .border_1()
                                .border_color(ink.opacity(0.10))
                                .py(px(10.))
                                .child(
                                    div()
                                        .px(px(17.))
                                        .py(px(8.))
                                        .text_color(ink.opacity(0.58))
                                        .text_size(px(13.))
                                        .line_height(px(17.))
                                        .child(heading),
                                )
                                .children(options),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{advance_motion, draw, tap};
    use crate::net::archive;
    use gpui::{VisualTestContext, point, size};
    use serde_json::json;

    fn scroll(
        cx: &mut VisualTestContext,
        position: Point<Pixels>,
        phase: TouchPhase,
        x: f32,
        y: f32,
    ) {
        cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            source: ScrollSource::Touch,
            touch_phase: phase,
            ..Default::default()
        });
        draw(cx);
    }

    fn swipe(cx: &mut VisualTestContext, selector: &'static str, dx: f32, dy: f32) {
        let start = cx.debug_bounds(selector).unwrap().center();
        scroll(cx, start, TouchPhase::Started, dx / 2., dy / 2.);
        scroll(cx, start, TouchPhase::Moved, dx / 2., dy / 2.);
        scroll(cx, start, TouchPhase::Ended, 0., 0.);
        // Momentum after the finger lifts.
        scroll(cx, start, TouchPhase::Moved, dx, dy);
        advance_motion(cx, 300);
    }

    /// What GPUI sends when a touch lands while momentum is still running.
    fn catch(cx: &mut VisualTestContext, from: Point<Pixels>, at: Point<Pixels>) {
        scroll(cx, from, TouchPhase::Ended, 0., 0.);
        scroll(cx, at, TouchPhase::Started, 0., 0.);
    }

    fn left(cx: &mut VisualTestContext, selector: &'static str) -> f32 {
        f32::from(cx.debug_bounds(selector).unwrap().left())
    }

    fn rows(first: &str, second: &str) -> crate::shell_model::Shell {
        let mut shell = crate::shell_model::Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"Project"}],"threads":[
            {"id":"a","projectId":"p","title":"First","updatedAt":first},
            {"id":"b","projectId":"p","title":"Second","updatedAt":second}]}}));
        shell
    }

    fn home(
        tx: async_channel::Sender<(Owner, Command)>,
        window: &mut Window,
        cx: &mut Context<App>,
    ) -> App {
        let shell = rows("2026-06-01T12:00:00Z", "2026-06-01T11:00:00Z");
        window.resize(size(px(390.), px(844.)));
        let mut app = App::new(tx, window, cx);
        let mut env = Environment::new(1, "https://one.test".into());
        env.status = Status::Connected;
        env.access = Access {
            epoch: 7,
            read: true,
            operate: true,
            ..Default::default()
        };
        env.info = Some(Box::new(crate::environment_settings::Info::decode(
            &json!({"environment":{"capabilities":{"threadSettlement":true,"threadSnooze":true}}}),
        )));
        env.projects = shell.projects();
        env.rows = shell.rows();
        app.environments.push(env);
        app.screen = Screen::List;
        app.list_dirty = true;
        app
    }

    #[gpui::test]
    fn home_rows_open_commit_and_return(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| home(tx, window, cx));
        draw(cx);
        while rx.try_recv().is_ok() {}

        swipe(cx, "thread-1-a", -20., 90.);
        assert_eq!(left(cx, "thread-1-a"), 0.);
        swipe(cx, "thread-1-a", -80., 0.);
        assert_eq!(left(cx, "thread-1-a"), -2. * SLOT);
        swipe(cx, "thread-1-b", -80., 0.);
        assert_eq!(left(cx, "thread-1-a"), 0., "one row opens at a time");
        tap(cx, "thread-1-a");
        advance_motion(cx, 300);
        assert_eq!(left(cx, "thread-1-b"), 0.);
        view.read_with(cx, |app, _| assert!(app.screen == Screen::List));
        assert!(rx.is_empty());

        swipe(cx, "thread-1-a", -80., 0.);
        tap(cx, "swipe-secondary-1-a");
        assert!(cx.debug_bounds("snooze-menu").is_some());
        tap(cx, "snooze-0");
        assert!(cx.debug_bounds("snooze-menu").is_none());
        assert!(matches!(
            rx.try_recv(),
            Ok((1, Command::Lifecycle(Request { epoch: 7, thread, action: Action::Snooze(_) })))
                if thread == "a"
        ));
        advance_motion(cx, 300);

        swipe(cx, "thread-1-a", -300., 0.);
        assert_eq!(left(cx, "thread-1-a"), -390.);
        let Ok((1, Command::Lifecycle(request))) = rx.try_recv() else {
            panic!("a full swipe settles");
        };
        assert_eq!(request.action, Action::Settle);
        assert!(rx.is_empty(), "momentum sends nothing more");
        view.update(cx, |app, cx| {
            let reply = Reply {
                request,
                saved: false,
            };
            app.receive_lifecycle(1, reply, cx);
            assert!(app.save_warning.is_some());
        });
        draw(cx);
        advance_motion(cx, 300);
        assert_eq!(left(cx, "thread-1-a"), 0.);
        view.read_with(cx, |app, _| assert!(app.swipe.rows.is_empty()));
    }

    #[gpui::test]
    fn touches_that_stop_momentum_still_tap_and_swipe(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| home(tx, window, cx));
        draw(cx);
        while rx.try_recv().is_ok() {}
        let a = cx.debug_bounds("thread-1-a").unwrap().center();
        let b = cx.debug_bounds("thread-1-b").unwrap().center();

        // A vertical fling, stopped by a sideways swipe.
        swipe(cx, "thread-1-b", 0., -40.);
        catch(cx, b, a);
        scroll(cx, a, TouchPhase::Moved, -80., 0.);
        scroll(cx, a, TouchPhase::Ended, 0., 0.);
        advance_motion(cx, 300);
        assert_eq!(left(cx, "thread-1-a"), -2. * SLOT);

        // A second flick on an open row carries on from where it rests.
        catch(cx, a, a);
        scroll(cx, a, TouchPhase::Moved, 20., 0.);
        scroll(cx, a, TouchPhase::Ended, 0., 0.);
        advance_motion(cx, 300);
        assert_eq!(left(cx, "thread-1-a"), -2. * SLOT);

        // The swipe's own momentum is still running when the button is tapped.
        let button = cx.debug_bounds("swipe-primary-1-a").unwrap().center();
        catch(cx, a, button);
        assert_eq!(left(cx, "thread-1-a"), -2. * SLOT);
        // Fingers drift during a tap.
        scroll(cx, button, TouchPhase::Moved, 0., 1.);
        scroll(cx, button, TouchPhase::Moved, -2., 0.);
        scroll(cx, button, TouchPhase::Ended, 0., 1.);
        assert!(matches!(
            rx.try_recv(),
            Ok((
                1,
                Command::Lifecycle(Request {
                    action: Action::Settle,
                    ..
                })
            ))
        ));
        cx.simulate_click(button, gpui::Modifiers::default());
        draw(cx);
        assert!(rx.is_empty(), "a double tap sends once");
        view.read_with(cx, |app, _| assert!(app.save_warning.is_none()));

        // Stopping a vertical fling opens nothing.
        swipe(cx, "thread-1-b", 0., -40.);
        catch(cx, b, b);
        scroll(cx, b, TouchPhase::Ended, 0., 0.);
        view.read_with(cx, |app, _| assert!(app.screen == Screen::List));

        // A swipe's momentum outlives its screen, and the next tap still counts.
        swipe(cx, "thread-1-b", -20., 0.);
        view.update(cx, |app, cx| {
            app.show_screen(Screen::Usage, cx);
            app.show_screen(Screen::List, cx);
            cx.notify();
        });
        advance_motion(cx, 300);
        let b = cx.debug_bounds("thread-1-b").unwrap().center();
        catch(cx, b, b);
        scroll(cx, b, TouchPhase::Ended, 0., 0.);
        view.read_with(cx, |app, _| assert!(app.screen != Screen::List));
    }

    #[gpui::test]
    fn a_drag_survives_the_list_reordering(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| home(tx, window, cx));
        draw(cx);
        while rx.try_recv().is_ok() {}
        let a = cx.debug_bounds("thread-1-a").unwrap().center();

        scroll(cx, a, TouchPhase::Started, -40., 0.);
        view.update(cx, |app, cx| {
            app.environments[0].rows = rows("2026-06-01T12:00:00Z", "2026-06-01T13:00:00Z").rows();
            app.list_dirty = true;
            cx.notify();
        });
        draw(cx);
        assert!(
            cx.debug_bounds("thread-1-b").unwrap().contains(&a),
            "the rows swapped"
        );
        scroll(cx, a, TouchPhase::Moved, -40., 0.);
        assert_eq!(left(cx, "thread-1-a"), -80.);
        scroll(cx, a, TouchPhase::Ended, 0., 0.);
        advance_motion(cx, 300);
        assert_eq!(left(cx, "thread-1-a"), -2. * SLOT);
        assert_eq!(left(cx, "thread-1-b"), 0.);
        assert!(rx.is_empty());
    }

    #[gpui::test]
    fn archive_rows_restore_on_a_full_swipe_and_confirm_deletion(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = async_channel::unbounded();
        let (_, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(size(px(390.), px(800.)));
            let mut app = App::new(tx, window, cx);
            let mut env = Environment::new(1, "https://one.test".into());
            env.status = Status::Connected;
            env.access = Access {
                epoch: 1,
                read: true,
                operate: true,
                ..Default::default()
            };
            app.environments.push(env);
            app.screen = Screen::SettingsPage(settings::Page::Archive);
            app.open_archive(cx);
            let item = archive::Item {
                id: "a".into(),
                title: "Task".into(),
                branch: String::new(),
                time: 0,
                pull_requests: vec![],
            };
            let group = archive::Group {
                id: "p".into(),
                title: "Project".into(),
                root: "/project".into(),
                items: vec![item],
            };
            let reply = archive::Reply {
                epoch: 1,
                result: Ok(Some(vec![group])),
            };
            app.receive_archive(1, reply, cx);
            app
        });
        draw(cx);
        while rx.try_recv().is_ok() {}

        swipe(cx, "archived-1-a", -80., 0.);
        tap(cx, "swipe-secondary-1-a");
        advance_motion(cx, 300);
        assert!(rx.is_empty());
        assert!(cx.debug_bounds("archive-confirm").is_some());

        swipe(cx, "archived-1-a", -300., 0.);
        assert!(matches!(
            rx.try_recv(),
            Ok((1, Command::Archive(archive::Request { epoch: 1, action: archive::Action::Unarchive(id) })))
                if id == "a"
        ));
    }
}
