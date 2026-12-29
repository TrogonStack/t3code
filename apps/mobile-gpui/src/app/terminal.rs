//! The open thread's terminal: one page over the thread that follows one session at a time.
mod attach;
mod input;
mod menu;
mod screen;
mod surface;
mod writer;

use super::*;
use crate::net::review::OFFLINE;
use crate::net::terminal::{Ask, News};
use crate::terminal::Grid;
use crate::terminal_session::{self as session, Buffer, Ending, Modifier, Summary, Typed};
use gpui::Task;
use gpui::{Bounds, Pixels, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase};
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use surface::Painted;
use writer::{Kind, Line, Writer};

/// A resize that follows a keyboard or a rotation waits for the last size.
const SETTLE: Duration = Duration::from_millis(50);
const RETRY: Duration = Duration::from_secs(1);
/// How long a program may keep an unfinished frame from the screen.
const HOLD: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct State {
    list: Option<Listed>,
    session: Option<Session>,
    output: Option<attach::Output>,
}

struct Listed {
    owner: Owner,
    thread: String,
    sessions: Result<Vec<Summary>, String>,
}

struct Session {
    thread: String,
    field: Option<input::Field>,
    _events: Option<Task<()>>,
    focused: bool,
    keyboard: bool,
    modifier: Option<Modifier>,
    /// Where the cells are, and how far a pan is into its next row. None once the pan is over.
    area: Rc<Cell<Bounds<Pixels>>>,
    pan: Option<f32>,
    keys: gpui::ScrollHandle,
    run: Run,
}

#[derive(Clone)]
struct Place {
    cwd: String,
    worktree: Option<String>,
}

/// A project script that starts in a terminal of its own.
struct Launch {
    place: Place,
    env: Value,
    input: String,
    stop_on_settle: bool,
}

/// One terminal on the page. Another one takes a new `Run`.
#[derive(Default)]
struct Run {
    terminal: Option<String>,
    launch: Option<Launch>,
    place: Option<Place>,
    buffer: Buffer,
    stream: Option<Task<()>>,
    /// The connection that refused the stream, which is not asked again.
    refused: Option<u64>,
    retry: Option<Task<()>>,
    reopening: Option<Task<()>>,
    hold: Option<Task<()>>,
    /// The attachment and grid the server has, and those on their way.
    sized: Option<(u32, Grid)>,
    sizing: Option<((u32, Grid), Task<()>)>,
    /// What a script types once its shell has its size.
    typed: Option<String>,
    writer: Option<Writer>,
    painted: Option<Rc<Painted>>,
    ended: bool,
}

impl Run {
    fn new(terminal: Option<String>, launch: Option<Launch>) -> Self {
        Self {
            terminal,
            place: launch.as_ref().map(|launch| launch.place.clone()),
            typed: launch.as_ref().map(|launch| launch.input.clone()),
            launch,
            ..Default::default()
        }
    }
}

struct Reach {
    line: Line,
    read: bool,
    operate: bool,
}

impl State {
    pub(super) fn is_open(&self) -> bool {
        self.session.is_some()
    }

    pub(super) fn close(&mut self) {
        self.session = None;
        self.output = None;
    }

    pub(super) fn forget_output(&mut self) {
        self.output = None;
    }
}

impl App {
    fn terminal_reach(&self) -> Option<Reach> {
        let env = self.thread_env()?;
        Some(Reach {
            line: Line {
                commands: self.commands.clone(),
                owner: env.id,
                epoch: env.access.epoch,
            },
            read: env.access.terminal_read,
            operate: env.access.terminal_operate,
        })
    }

    /// The open thread's sessions, once the server has listed them.
    fn terminal_list(&self) -> Option<Result<&[Summary], &str>> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        let list = self.terminal.list.as_ref()?;
        (list.owner == *owner && list.thread == *id).then_some(match &list.sessions {
            Ok(sessions) => Ok(sessions.as_slice()),
            Err(error) => Err(error.as_str()),
        })
    }

    fn terminal_sessions(&self) -> &[Summary] {
        self.terminal_list()
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    fn terminal_place(&self) -> Option<Place> {
        let facts = &self.thread_detail()?.facts;
        Some(Place {
            cwd: facts.workspace()?.to_owned(),
            worktree: facts.worktree.clone(),
        })
    }

    fn terminal_mac(&self) -> bool {
        let env = self.thread_env();
        env.and_then(|env| env.info.as_ref())
            .is_some_and(|info| info.features.mac)
    }

    fn open_terminal(
        &mut self,
        terminal: Option<String>,
        launch: Option<Launch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Thread { id, .. } = &self.screen else {
            return;
        };
        let thread = id.clone();
        let run = Run::new(terminal, launch);
        if let Some(session) = &mut self.terminal.session {
            if run.launch.is_some() || run.terminal != session.run.terminal {
                session.run = run;
                session.modifier = None;
            }
        } else {
            let behind = self.face();
            window.dismiss_virtual_keyboard();
            window.blur(cx);
            let (field, events) = input::Field::open(window).unzip();
            let events = events.map(|events: async_channel::Receiver<input::Event>| {
                cx.spawn(async move |this, cx| {
                    while let Ok(event) = events.recv().await {
                        let heard = this.update(cx, |app, cx| app.hear_terminal(event, cx));
                        if heard.is_err() {
                            return;
                        }
                    }
                })
            });
            self.terminal.session = Some(Session {
                thread,
                field,
                _events: events,
                focused: false,
                keyboard: false,
                modifier: None,
                area: Default::default(),
                pan: None,
                keys: Default::default(),
                run,
            });
            self.slide_in(behind, cx);
        }
        self.sync_terminal(cx);
        cx.notify();
    }

    pub(super) fn receive_terminals(
        &mut self,
        owner: Owner,
        (thread, sessions): News,
        cx: &mut Context<Self>,
    ) {
        self.terminal.list = Some(Listed {
            owner,
            thread,
            sessions,
        });
        self.sync_terminal(cx);
        if self.terminal.is_open() {
            cx.notify();
        }
    }

    /// Attaches the page to its terminal as soon as the connection, the thread, the list of
    /// sessions and the size of the page allow it.
    pub(super) fn sync_terminal(&mut self, cx: &mut Context<Self>) {
        if !self.terminal.is_open() {
            return;
        }
        let reach = self.terminal_reach();
        let place = self.terminal_place();
        let wanted = self.terminal.session.as_ref().and_then(|session| {
            let reach = reach.as_ref()?;
            session.run.terminal.clone().or_else(|| {
                let sessions = match self.terminal_list() {
                    _ if !reach.read => &[],
                    Some(Ok(sessions)) => sessions,
                    _ => return None,
                };
                session::preferred(sessions, reach.operate)
            })
        });
        let known = wanted.as_ref().and_then(|id| {
            let summary = self.terminal_sessions().iter().find(|s| s.id == *id)?;
            Some(Place {
                cwd: summary.cwd.clone(),
                worktree: summary.worktree.clone(),
            })
        });
        let Some(session) = &mut self.terminal.session else {
            return;
        };
        let run = &mut session.run;
        let reach = reach.filter(|reach| reach.read || reach.operate);
        let Some(reach) = reach else {
            run.stream = None;
            run.retry = None;
            run.sizing = None;
            run.sized = None;
            if let Some(field) = &session.field {
                field.writable(false);
                field.focus(false);
            }
            return;
        };
        run.terminal = wanted;
        let Some(terminal) = run.terminal.clone() else {
            return;
        };
        run.place = run.place.take().or(known).or(place);
        if let Some(field) = &session.field {
            field.writable(reach.operate);
        }
        let Some(grid) = run.buffer.fitted() else {
            return;
        };
        if let Some(writer) = &run.writer {
            writer.reconnected(reach.line.epoch);
        }
        if run.stream.is_none() && run.refused != Some(reach.line.epoch) {
            let Some(input) = attach_input(&session.thread, &terminal, run, grid, reach.operate)
            else {
                return;
            };
            let ask = if reach.operate {
                Ask::Attach
            } else {
                Ask::Observe
            };
            let events = reach.line.start(ask, input);
            run.retry = None;
            run.sized = None;
            run.sizing = None;
            run.stream = Some(cx.spawn(async move |this, cx| {
                while let Ok(first) = events.recv().await {
                    let mut batch = vec![first];
                    while let Ok(next) = events.try_recv() {
                        batch.push(next);
                    }
                    let shown = this.update(cx, |app, cx| app.receive_terminal(batch, cx));
                    if shown.is_err() {
                        return;
                    }
                }
                let _ = this.update(cx, |app, cx| app.retry_terminal(cx));
            }));
        }
        if reach.operate && !session.focused {
            session.focused = true;
            if let Some(field) = &session.field {
                field.focus(true);
            }
        }
        self.size_terminal(cx);
    }

    fn retry_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.terminal.session else {
            return;
        };
        session.run.retry = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RETRY).await;
            let _ = this.update(cx, |app, cx| app.sync_terminal(cx));
        }));
        session.run.stream = None;
    }

    fn receive_terminal(&mut self, batch: Vec<Result<Value, String>>, cx: &mut Context<Self>) {
        let Some(reach) = self.terminal_reach() else {
            return;
        };
        let Some(session) = &mut self.terminal.session else {
            return;
        };
        let run = &mut session.run;
        let before = (run.buffer.status, run.buffer.error.clone());
        let (mut repaint, mut replies, mut lost) = (false, vec![], false);
        for event in batch {
            match event {
                Ok(event) => {
                    let change = run.buffer.apply(&event);
                    repaint |= change.repaint;
                    replies.extend(change.replies);
                }
                Err(error) if error == OFFLINE => lost = true,
                Err(error) => {
                    run.buffer.status = session::Status::Error;
                    run.buffer.error = Some(error);
                    run.refused = Some(reach.line.epoch);
                }
            }
        }
        if before != (run.buffer.status, run.buffer.error.clone()) {
            cx.notify();
        }
        if repaint && run.buffer.held() {
            run.hold.get_or_insert_with(|| {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(HOLD).await;
                    let _ = this.update(cx, |app, cx| {
                        if let Some(session) = &mut app.terminal.session {
                            session.run.buffer.release();
                            session.run.painted = None;
                            session.run.hold = None;
                            cx.notify();
                        }
                    });
                })
            });
        } else if repaint {
            run.hold = None;
            run.painted = None;
            cx.notify();
        }
        let ending = run.buffer.ending(!reach.operate);
        for reply in replies {
            self.write_terminal(Kind::Reply, reply, cx);
        }
        if lost {
            self.retry_terminal(cx);
        }
        match ending {
            Some(Ending::Leave) => self.leave_terminal(&reach, cx),
            Some(Ending::Reopen) => self.reopen_terminal(&reach, cx),
            None => {}
        }
        self.size_terminal(cx);
    }

    /// Follows a finished shell out: to another live session, else back to the thread.
    fn leave_terminal(&mut self, reach: &Reach, cx: &mut Context<Self>) {
        let Some(session) = &self.terminal.session else {
            return;
        };
        let Some(ended) = session.run.terminal.clone() else {
            return;
        };
        if reach.operate {
            let input = json!({ "threadId": session.thread, "terminalId": ended });
            drop(reach.line.start(Ask::Close, input));
        }
        let next = session::after_exit(self.terminal_sessions(), &ended);
        if let Some(session) = &mut self.terminal.session {
            match next {
                Some(next) => session.run = Run::new(Some(next), None),
                None => session.run.ended = true,
            }
        }
        cx.notify();
    }

    fn reopen_terminal(&mut self, reach: &Reach, cx: &mut Context<Self>) {
        let Some(session) = &mut self.terminal.session else {
            return;
        };
        let run = &mut session.run;
        let (Some(terminal), Some(grid)) = (run.terminal.clone(), run.buffer.fitted()) else {
            return;
        };
        let Some(input) = open_input(&session.thread, &terminal, run, grid) else {
            return;
        };
        let line = reach.line.clone();
        run.reopening = Some(cx.spawn(async move |this, cx| {
            let opened = line.call(Ask::Open, input).await;
            let _ = this.update(cx, |app, cx| {
                let session = app.terminal.session.as_mut();
                if let (Some(session), Err(error)) = (session, opened) {
                    session.run.buffer.reopen_failed();
                    session.run.buffer.status = session::Status::Error;
                    session.run.buffer.error = Some(error);
                    cx.notify();
                }
            });
        }));
    }

    /// The page can show another grid. Called from its layout, so only when that changed.
    fn fit_terminal(&mut self, grid: Grid, cx: &mut Context<Self>) {
        let Some(session) = &mut self.terminal.session else {
            return;
        };
        if session.run.buffer.fit(grid) {
            session.run.painted = None;
            cx.notify();
            self.sync_terminal(cx);
        }
    }

    /// Tells the server the size of this viewer, once for each attachment and each change.
    fn size_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(reach) = self.terminal_reach().filter(|reach| reach.operate) else {
            return;
        };
        let Some(session) = &mut self.terminal.session else {
            return;
        };
        let run = &mut session.run;
        let (Some(terminal), Some(grid)) = (&run.terminal, run.buffer.fitted()) else {
            return;
        };
        let want = (run.buffer.attachment, grid);
        if want.0 == 0
            || run.stream.is_none()
            || run.buffer.status != session::Status::Running
            || run.sized == Some(want)
            || run.sizing.as_ref().is_some_and(|(on, _)| *on == want)
        {
            return;
        }
        let input = json!({
            "threadId": session.thread,
            "terminalId": terminal,
            "cols": grid.cols,
            "rows": grid.rows,
        });
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let mut done = reach.line.call(Ask::Resize, input.clone()).await.is_ok();
            if !done {
                cx.background_executor().timer(RETRY).await;
                done = reach.line.call(Ask::Resize, input).await.is_ok();
            }
            let _ = this.update(cx, |app, cx| {
                let Some(session) = app.terminal.session.as_mut().filter(|_| done) else {
                    return;
                };
                session.run.sized = Some(want);
                if let Some(typed) = session.run.typed.take() {
                    app.write_terminal(Kind::Typed, typed, cx);
                }
            });
        });
        run.sizing = Some((want, task));
    }

    fn write_terminal(&mut self, kind: Kind, data: String, cx: &mut Context<Self>) {
        let Some(reach) = self.terminal_reach().filter(|reach| reach.operate) else {
            return;
        };
        let Some(session) = &mut self.terminal.session else {
            return;
        };
        let run = &mut session.run;
        let Some(terminal) = &run.terminal else {
            return;
        };
        if run.buffer.status != session::Status::Running {
            return;
        }
        run.writer
            .get_or_insert_with(|| {
                Writer::new(reach.line, session.thread.clone(), terminal.clone(), cx)
            })
            .push(kind, data);
        if kind != Kind::Reply {
            run.buffer.snap_to_bottom();
            run.painted = None;
            cx.notify();
        }
    }

    fn hear_terminal(&mut self, event: input::Event, cx: &mut Context<Self>) {
        match event {
            input::Event::Typed(text) => self.type_terminal(text, cx),
            input::Event::Pasted(text) => self.paste_terminal(&text, cx),
            input::Event::Focus(on) => {
                if let Some(session) = &mut self.terminal.session {
                    session.keyboard = on;
                    cx.notify();
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn show_keyboard(&mut self, on: bool, cx: &mut Context<Self>) {
        self.hear_terminal(input::Event::Focus(on), cx);
    }

    fn type_terminal(&mut self, text: String, cx: &mut Context<Self>) {
        let mac = self.terminal_mac();
        let Some(session) = &mut self.terminal.session else {
            return;
        };
        let typed = match session.modifier.take() {
            Some(modifier) => session::modified(&text, modifier, mac),
            None => Typed::Write(text),
        };
        match typed {
            Typed::Write(text) => self.write_terminal(Kind::Typed, text, cx),
            Typed::Paste => self.paste_clipboard(cx),
        }
        cx.notify();
    }

    fn paste_terminal(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.terminal.session {
            session.modifier = None;
        }
        self.write_terminal(Kind::Pasted, session::paste(text), cx);
        cx.notify();
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let text = cx
            .read_clipboard(gpui::ClipboardKind::Standard)
            .and_then(|item| item.text());
        self.paste_terminal(&text.unwrap_or_default(), cx);
    }

    fn clear_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(reach) = self.terminal_reach().filter(|reach| reach.operate) else {
            return;
        };
        let Some(session) = &mut self.terminal.session else {
            return;
        };
        session.modifier = None;
        cx.notify();
        if let Some(terminal) = &session.run.terminal {
            let input = json!({ "threadId": session.thread, "terminalId": terminal });
            drop(reach.line.start(Ask::Clear, input));
        }
    }

    /// One finger moves through the history, a row for each step of the finger.
    fn pan_terminal(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let covered = self.covers_thread() || self.face() != Screen::Terminal;
        let size = self.settings.prefs.appearance.terminal_size();
        let Some(session) = self.terminal.session.as_mut().filter(|_| !covered) else {
            return;
        };
        let area = session.area.get();
        let inside = area.contains(&event.position);
        if event.source != ScrollSource::Touch {
            if inside {
                queue_sheet::stop_fling(event.position, window, cx);
            }
            return;
        }
        if event.touch_phase == TouchPhase::Started {
            session.pan = inside.then_some(0.);
        }
        let Some(pan) = &mut session.pan else {
            return;
        };
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        let step = (size * 1.15).max(18.);
        *pan += f32::from(delta.y);
        let rows = (*pan / step).trunc();
        *pan -= rows * step;
        if matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            session.pan = None;
        }
        if rows == 0. {
            return;
        }
        let run = &mut session.run;
        let at = run.painted.as_ref().map_or((0, 0), |painted| {
            let cell = painted.look.cell(window);
            let from = event.position - area.origin;
            (
                (f32::from(from.x) / cell.width).max(0.) as usize,
                (f32::from(from.y) / cell.height).max(0.) as usize,
            )
        });
        match run.buffer.swipe(rows as i32, at) {
            Some(input) => self.write_terminal(Kind::Typed, input, cx),
            None => {
                run.painted = None;
                cx.notify();
            }
        }
    }
}

fn open_input(thread: &str, terminal: &str, run: &Run, grid: Grid) -> Option<Value> {
    let place = run.place.as_ref()?;
    let mut input = json!({
        "threadId": thread,
        "terminalId": terminal,
        "cwd": place.cwd,
        "worktreePath": place.worktree,
        "cols": grid.cols,
        "rows": grid.rows,
    });
    if let Some(launch) = &run.launch {
        input["env"] = launch.env.clone();
        input["stopOnSettle"] = json!(launch.stop_on_settle);
    }
    Some(input)
}

fn attach_input(
    thread: &str,
    terminal: &str,
    run: &Run,
    grid: Grid,
    operate: bool,
) -> Option<Value> {
    if !operate {
        return Some(json!({ "threadId": thread, "terminalId": terminal }));
    }
    let mut input = open_input(thread, terminal, run, grid)?;
    if run.launch.is_some() {
        input["restartIfNotRunning"] = json!(true);
    }
    if let Some((sequence, generation)) = run.buffer.cursor() {
        input["afterSequence"] = json!(sequence);
        input["sessionGeneration"] = json!(generation);
    }
    Some(input)
}
