//! Everything between the conversation and the composer: request cards, banners and their sheets.
use super::*;
use crate::app::appearance::{Palette, tint};
use crate::app::requests::{Tone, action, card, small};
use crate::net::{
    notices,
    thread_calls::{self, Answer, Failure, Method},
};
use gpui::{Div, Stateful};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

mod asks;
mod background;
mod banners;
mod commands;
mod guest;
mod handoff;
mod limits;
mod link;
mod linked;
mod place;
mod sheet;
mod side_chat;
mod subagent;
mod workspace;

pub(super) use linked::is_linked_row;

/// The sheets a thread in the list can open.
#[derive(Clone, Copy)]
pub(super) enum RowSheet {
    Project,
    Handoff,
    Guest,
}

#[derive(Default)]
pub(super) struct State {
    notices: Arc<notices::State>,
    /// Replaced with every opened thread, so an answer to the thread before it is dropped.
    visit: Rc<()>,
    busy: HashSet<String>,
    asks: HashMap<String, asks::Form>,
    /// The parts of a feedback card that are open, by item id.
    parts: HashSet<(String, asks::Part)>,
    linked: HashSet<String>,
    link: Option<link::Form>,
    sheet: Option<sheet::Sheet>,
    /// The thread a sheet is about when it was opened from the list instead of from the thread.
    about: Option<(Owner, String)>,
    handoff: handoff::Choice,
    outputs: HashMap<String, background::Output>,
    work: Option<Answer>,
    workspace: workspace::State,
    /// The names of the machines the thread's environment is linked to, by their id.
    links: Option<HashMap<String, String>>,
    reading: Option<linked::Reading>,
    place: place::Choice,
    guest: guest::Share,
    dismissed: Option<String>,
    /// The background work that was told to stop, and until when it is given time to end.
    stopped: Option<(Vec<String>, i64)>,
    limit: limits::Note,
    /// The approval of a thread below that could not be answered, and why.
    refusal: Option<(String, String)>,
    clock: Option<gpui::Task<()>>,
    shown_limits: Option<commands::Shown>,
    commands: commands::State,
}

impl State {
    /// Everything but what a command left behind belongs to one visit of a thread.
    pub(super) fn reopened(&mut self) {
        *self = Self {
            commands: std::mem::take(&mut self.commands),
            ..Default::default()
        };
    }

    pub(super) fn disconnected(&mut self) {
        self.notices = Default::default();
        self.busy.clear();
        if self.reading.is_none() {
            self.sheet = None;
        }
        self.links = None;
        self.link = None;
        self.outputs.clear();
        self.workspace = Default::default();
        self.stopped = None;
        self.clock = None;
    }
}

fn column(gap: f32) -> Div {
    div().flex().flex_col().min_w_0().gap(px(gap))
}

fn body(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .text_size(px(14.))
        .line_height(px(20.))
        .text_color(rgb(color))
        .child(text.into())
}

/// A button as wide as its label.
fn pill(id: &str, title: String, tone: Tone, enabled: bool, p: Palette) -> Stateful<Div> {
    action(id.to_owned(), title, tone, enabled, p)
        .w_auto()
        .self_start()
}

fn compact(id: &str, title: String, tone: Tone, enabled: bool, p: Palette) -> Stateful<Div> {
    pill(id, title, tone, enabled, p)
        .min_h(px(35.))
        .px(px(17.5))
}

fn title(text: impl Into<SharedString>, p: Palette) -> Div {
    div()
        .text_size(px(16.))
        .line_height(px(23.))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb(p.text))
        .child(text.into())
}

fn note_text(text: impl Into<SharedString>, color: u32) -> Div {
    body(text, color).line_height(px(19.))
}

fn ask_frame(p: Palette) -> Div {
    card(p).gap(px(10.5))
}

fn chip(id: &str, label: String, selected: bool, p: Palette) -> Stateful<Div> {
    let id = id.to_owned();
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .aria_selected(selected)
        .flex_none()
        .px(px(10.5))
        .py(px(3.5))
        .rounded(px(14.))
        .bg(rgb(if selected { p.accent } else { p.panel }))
        .child(small(label, if selected { p.on_accent() } else { p.muted }))
}

/// A bordered text field. `locked` keeps touches from the text while an answer is on its way.
fn entry(
    id: &'static str,
    label: String,
    input: &Entity<TextInput>,
    toggle: Option<Stateful<Div>>,
    locked: bool,
    p: Palette,
) -> Div {
    div()
        .relative()
        .debug_selector(move || id.into())
        .flex()
        .items_center()
        .h(px(47.25))
        .pl(px(12.25))
        .pr(px(if toggle.is_some() { 5.25 } else { 12.25 }))
        .rounded(px(14.))
        .border_1()
        .border_color(rgb(p.input_border))
        .bg(rgb(p.card))
        .text_color(rgb(p.text))
        .child(
            div()
                .id(id)
                .aria_label(label)
                .flex_1()
                .min_w_0()
                .child(input.clone()),
        )
        .children(toggle)
        .when(locked, |field| {
            field
                .opacity(0.6)
                .child(div().absolute().inset_0().occlude())
        })
}

const ACCESS: [(&str, &str, &str); 5] = [
    (
        "read-only",
        "Read only",
        "Read projects and threads. Cannot start, message or change anything.",
    ),
    (
        "approval-required",
        "Supervised",
        "Ask before commands and file changes.",
    ),
    (
        "auto-accept-edits",
        "Auto-accept edits",
        "Auto-approve edits, ask before other actions.",
    ),
    (
        "auto",
        "Auto",
        "Supported providers approve routine actions; others still ask.",
    ),
    (
        "full-access",
        "Full access",
        "Allow commands and edits without prompts.",
    ),
];

#[derive(Default)]
struct Row {
    id: String,
    label: String,
    note: Option<String>,
    icon: Option<Div>,
    selected: bool,
    disabled: bool,
}

fn row(row: Row, first: bool, p: Palette) -> Stateful<Div> {
    let id = row.id;
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .role(gpui::Role::RadioButton)
        .aria_label(row.label.clone())
        .aria_selected(row.selected)
        .min_h(px(if row.note.is_some() { 63. } else { 49. }))
        .px(px(14.))
        .py(px(10.5))
        .flex()
        .items_center()
        .gap(px(10.5))
        .when(!first, |d| d.border_t_1().border_color(tint(p.line, 0.7)))
        .when(row.disabled, |d| d.opacity(0.45))
        .children(row.icon)
        .child(
            column(3.5)
                .flex_1()
                .child(
                    div()
                        .text_size(px(16.))
                        .line_height(px(23.))
                        .text_color(rgb(p.text))
                        .child(row.label),
                )
                .children(row.note.map(|note| note_text(note, p.muted))),
        )
        .child(
            div()
                .size(px(21.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .when(row.selected, |d| d.child(crate::icons::checkmark(p.accent))),
        )
}

fn group(rows: Vec<Stateful<Div>>, p: Palette) -> Div {
    column(0.)
        .rounded(px(24.))
        .overflow_hidden()
        .bg(rgb(p.panel))
        .children(rows)
}

fn section(title: String, rows: Vec<Stateful<Div>>, p: Palette) -> Div {
    column(7.)
        .child(
            note_text(title, p.muted)
                .px(px(7.))
                .font_weight(crate::MEDIUM),
        )
        .child(group(rows, p))
}

fn refused(message: String, p: Palette) -> Div {
    body(message, p.danger).debug_selector(|| "panel-error".into())
}

impl App {
    pub(super) fn receive_notices(&mut self, state: Arc<notices::State>, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.panels.notices, state);
        let now = self.panels.notices.clone();
        let limit = |notices: &notices::State| {
            let limit = notices.limit.as_ref()?;
            Some((limit.run.clone(), limit.reset_at.clone()))
        };
        if limit(&before) != limit(&now) {
            self.panels.limit = Default::default();
        }
        self.forget_stopped();
        self.read_details();
        self.check_folder(false, cx);
        self.know_links(cx);
        self.remeasure_tail();
        self.set_clock(cx);
        let handoff = |notices: &notices::State| notices.handoff.clone();
        if handoff(&before) != handoff(&now) {
            self.follow_moved(cx);
        }
    }

    /// Whether the open thread is one its provider runs on its own.
    pub(super) fn is_subagent(&self) -> bool {
        self.panels.notices.subagent.is_some()
    }

    /// What Pi's extensions say about the open thread.
    pub(super) fn extension_statuses(&self) -> &[String] {
        &self.panels.notices.extensions
    }

    pub(super) fn approvals_below(&self) -> Vec<notices::ChildApprovals> {
        self.panels.notices.approvals.clone()
    }

    /// Whether the thread is on its way to another machine, or already there.
    pub(super) fn is_read_only(&self) -> bool {
        let handoff = self.panels.notices.handoff.as_ref();
        handoff.is_some_and(notices::Handoff::read_only)
    }

    pub(super) fn panel_target(&self) -> Option<(Owner, String)> {
        match &self.screen {
            Screen::Thread { owner, id, .. } => Some((*owner, id.clone())),
            _ => self.panels.about.clone(),
        }
    }

    fn panel_row(&self) -> Option<&ThreadRow> {
        let (_, id) = self.panel_target()?;
        let rows = &self.panel_env()?.rows;
        rows.iter()
            .find(|row| row.id == id)
            .or_else(|| self.open_row())
    }

    fn panel_project(&self) -> Option<&Project> {
        let row = self.panel_row()?;
        let projects = &self.panel_env()?.projects;
        projects.iter().find(|project| project.id == row.project_id)
    }

    /// Whether a message to the thread exists only on this device, which a moved thread refuses.
    fn panel_waiting(&self) -> bool {
        self.panel_target()
            .is_some_and(|(owner, id)| self.waits_in(owner, &id))
    }

    pub(super) fn panel_env(&self) -> Option<&Environment> {
        let (owner, _) = self.panel_target()?;
        self.environments.iter().find(|env| env.id == owner)
    }

    pub(super) fn panel_allows(&self, scope: impl Fn(&Access) -> bool) -> bool {
        self.panel_env().is_some_and(|env| {
            env.status == Status::Connected && env.access.read && scope(&env.access)
        })
    }

    fn panel_operates(&self) -> bool {
        self.panel_allows(|access| access.operate)
    }

    /// The driver behind the provider instance the next message goes to.
    fn thread_driver(&self) -> Option<&str> {
        let instance = &self.panels.notices.row.provider;
        let providers = &self.panel_env()?.info.as_ref()?.providers;
        let provider = providers.iter().find(|p| p.instance == *instance)?;
        Some(&provider.driver)
    }

    fn features(&self) -> Option<&crate::thread_features::Features> {
        Some(&self.panel_env()?.info.as_ref()?.features)
    }

    pub(super) fn call_on(
        &self,
        owner: Owner,
        method: Method,
        payload: Value,
    ) -> Option<async_channel::Receiver<Answer>> {
        let env = self
            .environments
            .iter()
            .find(|env| env.id == owner && env.status == Status::Connected)?;
        let (reply, rx) = async_channel::unbounded();
        let request = thread_calls::Request {
            epoch: env.access.epoch,
            method,
            payload,
            reply,
        };
        self.commands
            .try_send((owner, Command::ThreadCall(Box::new(request))))
            .ok()?;
        Some(rx)
    }

    /// Runs one call for the open thread and hands its answer back, unless the same work is
    /// already under way or the user has left the thread by then.
    fn run(
        &mut self,
        key: &str,
        (owner, method, payload): (Owner, Method, Value),
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Answer, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if !self.panels.busy.insert(key.to_owned()) {
            return;
        }
        let rx = self.call_on(owner, method, payload);
        let (key, visit) = (key.to_owned(), self.panels.visit.clone());
        let window = cx.windows().first().copied();
        cx.spawn(async move |this, cx| {
            let answer = match rx {
                Some(rx) => rx.recv().await.unwrap_or_else(|_| Err(Failure::default())),
                None => Err(Failure::default()),
            };
            let _ = window?.update(cx, |_, window, cx| {
                this.update(cx, |app, cx| {
                    if Rc::ptr_eq(&app.panels.visit, &visit) {
                        app.panels.busy.remove(&key);
                        done(app, answer, window, cx);
                        cx.notify();
                    }
                })
            });
            Some(())
        })
        .detach();
        cx.notify();
    }

    /// Field and network events arrive without the window some follow-up work needs.
    pub(super) fn in_window(
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(window) = cx.windows().first().copied() else {
            return;
        };
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                app.update(cx, |app, cx| work(app, window, cx))
            });
        });
    }

    /// The access levels as a list of choices. `chosen` reports the one tapped.
    fn access_section(
        &self,
        current: &str,
        read_only: bool,
        locked: bool,
        cx: &Context<Self>,
        chosen: impl Fn(&mut Self, &'static str, &mut Context<Self>) + 'static,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let chosen = Rc::new(chosen);
        let rows = ACCESS
            .iter()
            .filter(|(access, ..)| read_only || *access != "read-only")
            .enumerate()
            .map(|(index, (access, label, note))| {
                let chosen = chosen.clone();
                row(
                    Row {
                        id: format!("access-{access}"),
                        label: self.local(label),
                        note: Some(self.local(note)),
                        selected: *access == current,
                        disabled: locked,
                        ..Default::default()
                    },
                    index == 0,
                    p,
                )
                .when(!locked, |row| {
                    row.on_click(cx.listener(move |app, _, _, cx| {
                        chosen(app, access, cx);
                        cx.notify();
                    }))
                })
            })
            .collect();
        section(self.local("What agents here may do there"), rows, p)
    }

    /// Shows a spinner in front of a button's label while its work is under way.
    fn loading(&self, button: Stateful<Div>, busy: bool, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        button.when(busy, |button| {
            button
                .flex_row_reverse()
                .gap(px(7.))
                .child(self.spinner(18., p.muted, cx))
        })
    }

    /// Keeps an elapsed time inside this element's parent moving while it is on screen.
    pub(super) fn ticking(&self, cx: &Context<Self>) -> Div {
        let painted = self.pulse(true, cx);
        div().absolute().inset_0().child(
            gpui::canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    if window.content_mask().bounds.intersects(&bounds) {
                        painted.set(true);
                    }
                },
            )
            .size_full(),
        )
    }

    fn open_here(&mut self, thread: String, title: String, cx: &mut Context<Self>) {
        if let Some((owner, _)) = self.panel_target() {
            self.open(owner, thread, title, cx);
        }
    }

    fn busy(&self, key: &str) -> bool {
        self.panels.busy.contains(key)
    }

    fn confirm(
        &self,
        question: (&str, &str),
        accept: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        accepted: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let answer = self.ask(question.0, question.1, accept, window, cx);
        let visit = self.panels.visit.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await {
                let _ = this.update_in(cx, |app, window, cx| {
                    if Rc::ptr_eq(&app.panels.visit, &visit) {
                        accepted(app, window, cx);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    /// Sends a command, and says why in a dialog when it fails.
    fn dispatch(
        &mut self,
        key: &str,
        command: Value,
        failure: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some((owner, _)) = self.panel_target() else {
            return;
        };
        self.run(
            key,
            (owner, Method::Dispatch, command),
            cx,
            move |app, answer, window, cx| {
                if let Err(error) = answer {
                    app.complain(failure, &error, window, cx);
                }
            },
        );
    }

    fn complain(&self, title: &str, error: &Failure, window: &mut Window, cx: &mut Context<Self>) {
        let retry = self.local("Try again.");
        self.alert_text(
            &self.local(title),
            error.text().unwrap_or(&retry),
            window,
            cx,
        );
    }
}
