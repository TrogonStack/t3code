//! A thread's terminals: the list the server keeps, one live screen, and what the keys send.
use crate::{
    terminal::{DEFAULT_TERMINAL_ID, FALLBACK_GRID, Grid},
    terminal_screen::{Palette, Row, Screen},
};
use alacritty_terminal::vte::{Params, Parser, Perform};
use serde_json::{Value, json};
use std::cmp::Ordering;

/// The longest text one `terminal.write` carries, in UTF-16 units.
const WRITE_MAX: usize = 65_536;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    Starting,
    Running,
    Exited,
    Error,
    #[default]
    Closed,
}

impl Status {
    fn read(value: &Value) -> Self {
        match value["status"].as_str() {
            Some("starting") => Self::Starting,
            Some("running") => Self::Running,
            Some("exited") => Self::Exited,
            Some("error") => Self::Error,
            _ => Self::Closed,
        }
    }

    pub fn live(self) -> bool {
        matches!(self, Self::Starting | Self::Running)
    }

    pub fn label(self, busy: bool) -> &'static str {
        match self {
            Self::Running if busy => "Task running",
            Self::Running => "Ready",
            Self::Starting => "Starting",
            Self::Exited => "Exited",
            Self::Error => "Error",
            Self::Closed => "Not started",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub thread: String,
    pub id: String,
    pub cwd: String,
    pub worktree: Option<String>,
    pub status: Status,
    pub busy: bool,
    pub label: String,
}

impl Summary {
    pub(crate) fn read(value: &Value) -> Option<Self> {
        Some(Self {
            thread: value["threadId"].as_str()?.into(),
            id: value["terminalId"].as_str()?.into(),
            cwd: value["cwd"].as_str()?.into(),
            worktree: value["worktreePath"].as_str().map(str::to_owned),
            status: Status::read(value),
            busy: value["hasRunningSubprocess"] == true,
            label: value["label"].as_str().unwrap_or_default().trim().into(),
        })
    }

    /// The process the terminal runs, unless the server only sent its idle default.
    pub fn process(&self) -> Option<&str> {
        let idle = !self.busy
            && number(&self.id).is_some_and(|number| self.label == format!("Terminal {number}"));
        (!self.label.is_empty() && !idle).then_some(&self.label)
    }
}

/// Every terminal of the environment, as `subscribeTerminalMetadata` reports them.
#[derive(Default)]
pub struct Directory(Vec<Summary>);

impl Directory {
    pub fn apply(&mut self, event: &Value) {
        match event["type"].as_str() {
            Some("snapshot") => {
                self.0 = event["terminals"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Summary::read)
                    .collect();
            }
            Some("upsert") => {
                if let Some(next) = Summary::read(&event["terminal"]) {
                    self.0
                        .retain(|old| old.thread != next.thread || old.id != next.id);
                    self.0.push(next);
                }
            }
            Some("remove") => self
                .0
                .retain(|old| event["threadId"] != old.thread || event["terminalId"] != old.id),
            _ => {}
        }
    }

    pub fn of(&self, thread: &str) -> Vec<Summary> {
        let mut found: Vec<_> = self
            .0
            .iter()
            .filter(|summary| summary.thread == thread)
            .cloned()
            .collect();
        found.sort_by(|a, b| natural(&a.id, &b.id));
        found
    }
}

/// Orders ids with their numbers by value, so `term-10` follows `term-9`.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
        let (left, right) = (digits(a), digits(b));
        if left > 0 && right > 0 {
            let (x, y) = (
                a[..left].trim_start_matches('0'),
                b[..right].trim_start_matches('0'),
            );
            let order = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
            if order.is_ne() {
                return order;
            }
            (a, b) = (&a[left..], &b[right..]);
            continue;
        }
        let (mut left, mut right) = (a.chars(), b.chars());
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x != y => return x.cmp(&y),
            _ => (a, b) = (left.as_str(), right.as_str()),
        }
    }
}

/// The number in `term-2`, `terminal-2` and `term-2-{uuid}`.
pub fn number(id: &str) -> Option<&str> {
    let rest = id
        .strip_prefix("terminal-")
        .or_else(|| id.strip_prefix("term-"))?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (number, suffix) = rest.split_at(digits);
    let suffixed = suffix.strip_prefix('-').is_some_and(|uuid| {
        uuid.split('-').map(str::len).eq([8, 4, 4, 4, 12])
            && uuid.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit())
    });
    (digits > 0 && (suffix.is_empty() || suffixed)).then_some(number)
}

/// The lowest free number. `unique` is added while the host's sessions are unknown, so the new
/// terminal can never land on one this client has not seen.
pub fn next_id<'a>(taken: impl Iterator<Item = &'a str>, unique: Option<&str>) -> String {
    let used: Vec<_> = taken.filter_map(number).map(str::to_owned).collect();
    let free = (1..=used.len() + 1)
        .find(|n| !used.contains(&n.to_string()))
        .unwrap_or(1);
    match unique {
        Some(unique) => format!("term-{free}-{unique}"),
        None => format!("term-{free}"),
    }
}

pub fn uuid() -> Option<String> {
    let id = crate::compose::new_id().ok()?;
    Some(format!(
        "{}-{}-{}-{}-{}",
        id.get(..8)?,
        id.get(8..12)?,
        id.get(12..16)?,
        id.get(16..20)?,
        id.get(20..)?
    ))
}

/// The terminal a thread opens on when none was asked for.
pub fn preferred(sessions: &[Summary], operate: bool) -> Option<String> {
    let running = || sessions.iter().filter(|s| s.status.live());
    running()
        .find(|s| s.id == DEFAULT_TERMINAL_ID)
        .or_else(|| running().next())
        .or_else(|| sessions.first().filter(|_| !operate))
        .map(|s| s.id.clone())
        .or_else(|| operate.then(|| DEFAULT_TERMINAL_ID.into()))
}

/// Where an exited terminal leaves its viewer: the live one before it, else any live one.
pub fn after_exit(sessions: &[Summary], exited: &str) -> Option<String> {
    let live = || {
        sessions
            .iter()
            .filter(|s| s.id != exited && s.status.live())
    };
    live()
        .rfind(|s| natural(&s.id, exited).is_lt())
        .or_else(|| live().next())
        .map(|s| s.id.clone())
}

pub fn basename(path: &str) -> &str {
    let bytes = path.as_bytes();
    let windows = path.starts_with("\\\\")
        || (bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':'));
    let ends: &[char] = if windows { &['/', '\\'] } else { &['/'] };
    let trimmed = path.trim_end_matches(ends);
    if trimmed.is_empty() {
        return if path.is_empty() { "" } else { "/" };
    }
    trimmed.rsplit(ends).next().unwrap_or(trimmed)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Script {
    pub id: String,
    pub name: String,
    pub command: String,
    pub icon: &'static str,
    pub setup: bool,
    pub on_settle: bool,
    pub stop_on_settle: bool,
    close_on_success: bool,
}

impl Script {
    fn read(value: &Value) -> Option<Self> {
        Some(Self {
            id: value["id"].as_str()?.into(),
            name: value["name"].as_str()?.into(),
            command: value["command"].as_str()?.into(),
            icon: match value["icon"].as_str() {
                Some("test") => "flask",
                Some("lint") => "checklist",
                Some("configure") => "wrench.and.screwdriver",
                Some("build") => "hammer",
                Some("debug") => "ladybug",
                _ => "play",
            },
            setup: value["runOnWorktreeCreate"] == true,
            on_settle: value["runOnSettle"] == true,
            stop_on_settle: value["stopOnSettle"] == true,
            close_on_success: value["closeOnSuccess"] == true,
        })
    }

    pub fn list(value: &Value) -> Vec<Self> {
        let scripts = value.as_array().into_iter().flatten();
        scripts.filter_map(Self::read).collect()
    }

    /// The leading space keeps the command out of shell history; lines end in the byte Enter sends.
    pub fn input(&self) -> String {
        let command = if self.close_on_success {
            let command = self
                .command
                .trim_end_matches(|c: char| c.is_whitespace() || c == ';');
            format!("{command} && exit")
        } else {
            self.command.clone()
        };
        format!(" {}\r", command.replace("\r\n", "\r").replace('\n', "\r"))
    }
}

/// The scripts settings give to projects, which win over a project's own.
#[derive(Default)]
pub struct Scripts {
    defaults: Vec<Script>,
    folded: bool,
    overrides: Value,
    legacy: Value,
}

impl Scripts {
    pub fn read(settings: &Value) -> Self {
        Self {
            defaults: Script::list(&settings["defaultProjectScripts"]),
            folded: settings["projectSettingsFolded"] == true,
            overrides: settings["projectSettingsOverrides"].clone(),
            legacy: settings["projectScriptOverrides"].clone(),
        }
    }

    pub fn of(&self, project: &str, own: &[Script]) -> Vec<Script> {
        let set = &self.overrides[project]["defaultProjectScripts"];
        if set.is_array() {
            return Script::list(set);
        }
        if self.folded {
            return self.defaults.clone();
        }
        match self.legacy.get(project) {
            Some(Value::Null) => self.defaults.clone(),
            Some(legacy) => Script::list(legacy),
            None if own.is_empty() => self.defaults.clone(),
            None => own.to_vec(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

/// The modes a swipe, the cursor and held frames depend on, which `Screen` keeps to itself.
#[derive(Default)]
struct Modes {
    mouse: Vec<u16>,
    sgr: bool,
    held: bool,
    cursor: CursorShape,
}

impl Perform for Modes {
    fn csi_dispatch(&mut self, params: &Params, marks: &[u8], _: bool, action: char) {
        let values = || params.iter().filter_map(|param| param.first().copied());
        match (marks, action) {
            (b"?", 'h' | 'l') => {
                for mode in values() {
                    let on = action == 'h';
                    match mode {
                        9 | 1000 | 1002 | 1003 => {
                            self.mouse.retain(|set| *set != mode);
                            if on {
                                self.mouse.push(mode);
                            }
                        }
                        1006 => self.sgr = on,
                        2026 => self.held = on,
                        _ => {}
                    }
                }
            }
            (b" ", 'q') => {
                self.cursor = match values().next().unwrap_or(0) {
                    3 | 4 => CursorShape::Underline,
                    5 | 6 => CursorShape::Bar,
                    _ => CursorShape::Block,
                };
            }
            (b"!", 'p') => *self = Self::default(),
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, marks: &[u8], _: bool, byte: u8) {
        if marks.is_empty() && byte == b'c' {
            *self = Self::default();
        }
    }
}

/// What an event asks of whoever shows the terminal.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub repaint: bool,
    /// Answers to the shell's own queries.
    pub replies: Vec<String>,
}

/// One terminal's screen, fed by `terminal.attach` or `terminal.observe`.
pub struct Buffer {
    screen: Screen,
    parser: Parser,
    modes: Modes,
    shared: Option<Grid>,
    fitted: Option<Grid>,
    pub status: Status,
    pub error: Option<String>,
    sequence: Option<i64>,
    generation: Option<String>,
    /// Counts server attachments. Each one needs the measured grid again; zero is before the first.
    pub attachment: u32,
    was_running: bool,
    reopened: bool,
}

/// What a finished shell means for its viewer.
#[derive(Debug, PartialEq, Eq)]
pub enum Ending {
    Leave,
    Reopen,
}

impl Default for Buffer {
    fn default() -> Self {
        Self {
            screen: Screen::new(FALLBACK_GRID),
            parser: Parser::new(),
            modes: Modes::default(),
            shared: None,
            fitted: None,
            status: Status::Closed,
            error: None,
            sequence: None,
            generation: None,
            attachment: 0,
            was_running: false,
            reopened: false,
        }
    }
}

fn read_grid(value: &Value) -> Option<Grid> {
    let read = |key: &str, max: u64| {
        let count = value[key].as_u64().filter(|n| (1..=max).contains(n))?;
        usize::try_from(count).ok()
    };
    Some(Grid {
        cols: read("cols", 1000)?,
        rows: read("rows", 500)?,
    })
}

impl Buffer {
    pub fn grid(&self) -> Grid {
        match (self.shared, self.fitted) {
            (Some(shared), Some(fitted)) => Grid {
                cols: shared.cols.min(fitted.cols),
                rows: shared.rows.min(fitted.rows),
            },
            (shared, fitted) => fitted.or(shared).unwrap_or(FALLBACK_GRID),
        }
    }

    pub fn fitted(&self) -> Option<Grid> {
        self.fitted
    }

    /// Whether the grid that fits the view changed.
    pub fn fit(&mut self, grid: Grid) -> bool {
        let changed = self.fitted != Some(grid);
        self.fitted = Some(grid);
        self.screen.resize(self.grid());
        changed
    }

    /// Where a new subscription may carry on instead of replaying the whole history.
    pub fn cursor(&self) -> Option<(i64, &str)> {
        self.sequence.zip(self.generation.as_deref())
    }

    fn feed(&mut self, data: &str) -> Vec<String> {
        self.parser.advance(&mut self.modes, data.as_bytes());
        self.screen.feed(data)
    }

    /// Whether a program holds its frame back until it is complete.
    pub fn held(&self) -> bool {
        self.modes.held
    }

    /// Shows a held frame whose program never finished it.
    pub fn release(&mut self) {
        self.feed("\x1b[?2026l");
    }

    pub fn apply(&mut self, event: &Value) -> Change {
        let sequence = event["sequence"].as_i64();
        let mut replies = Vec::new();
        match event["type"].as_str() {
            Some("snapshot") => self.attach(&event["snapshot"], self.attachment > 0),
            Some("restarted") => self.attach(&event["snapshot"], false),
            Some("output") => {
                if sequence
                    .zip(self.sequence)
                    .is_some_and(|(new, old)| new <= old)
                {
                    return Change::default();
                }
                replies = self.feed(event["data"].as_str().unwrap_or_default());
                if self.status == Status::Closed {
                    self.status = Status::Running;
                }
                self.error = None;
                self.sequence = self.sequence.max(sequence);
            }
            Some("cleared") => {
                self.feed("\x1b[H\x1b[2J\x1b[3J");
                if let Some(pending) = event["pendingControlSequence"].as_str() {
                    self.feed(pending);
                }
                self.error = None;
                (self.sequence, self.generation) = (None, None);
            }
            Some("exited") => (self.status, self.error) = (Status::Exited, None),
            Some("closed") => {
                (self.status, self.error) = (Status::Closed, None);
                (self.sequence, self.generation) = (None, None);
            }
            Some("error") => {
                self.status = Status::Error;
                self.error = event["message"].as_str().map(str::to_owned);
            }
            Some("activity") => {
                let Some(grid) = read_grid(event).filter(|grid| self.shared != Some(*grid)) else {
                    return Change::default();
                };
                self.shared = Some(grid);
                self.screen.resize(self.grid());
            }
            _ => return Change::default(),
        }
        Change {
            repaint: !self.held(),
            replies,
        }
    }

    fn attach(&mut self, snapshot: &Value, resumed: bool) {
        let history = snapshot["history"].as_str().unwrap_or_default();
        let sequence = snapshot["sequence"].as_i64();
        let generation = snapshot["sessionGeneration"].as_str();
        self.shared = read_grid(snapshot).or(self.shared);
        self.status = Status::read(snapshot);
        self.error = snapshot["error"].as_str().map(str::to_owned);
        self.attachment += 1;
        // Queries in replayed output were answered when they were asked.
        if resumed
            && snapshot["incremental"] == true
            && generation.is_some()
            && generation == self.generation.as_deref()
        {
            self.screen.resize(self.grid());
            if sequence
                .zip(self.sequence)
                .is_none_or(|(new, old)| new > old)
            {
                self.feed(history);
            }
            self.sequence = self.sequence.max(sequence);
            return;
        }
        self.parser = Parser::new();
        self.modes = Modes::default();
        self.parser.advance(&mut self.modes, history.as_bytes());
        self.screen.reset(history, self.grid());
        self.sequence = sequence;
        self.generation = generation.map(str::to_owned);
    }

    /// A shell that ends while it is watched closes its screen. One that had already ended is
    /// opened again, once.
    pub fn ending(&mut self, observing: bool) -> Option<Ending> {
        if self.attachment == 0 {
            return None;
        }
        if self.status.live() {
            (self.was_running, self.reopened) = (true, false);
            return None;
        }
        if self.status == Status::Error {
            return None;
        }
        if self.was_running {
            self.was_running = false;
            return Some(Ending::Leave);
        }
        (!observing && !std::mem::replace(&mut self.reopened, true)).then_some(Ending::Reopen)
    }

    pub fn reopen_failed(&mut self) {
        self.reopened = false;
    }

    pub fn rows(&self, palette: &Palette) -> (Vec<Row>, Option<(usize, usize)>) {
        self.screen.rows(palette)
    }

    pub fn cursor_shape(&self) -> CursorShape {
        self.modes.cursor
    }

    pub fn snap_to_bottom(&mut self) {
        self.screen.snap_to_bottom();
    }

    /// Moves the view by `rows` (positive is older) as a wheel would. A program that owns the
    /// screen or tracks the mouse gets the returned input instead.
    pub fn swipe(&mut self, rows: i32, at: (usize, usize)) -> Option<String> {
        let count = rows.unsigned_abs() as usize;
        let older = rows > 0;
        if !self.modes.mouse.is_empty() {
            let grid = self.grid();
            let column = at.0.min(grid.cols.saturating_sub(1)) + 1;
            let line = at.1.min(grid.rows.saturating_sub(1)) + 1;
            let button = if older { 64 } else { 65 };
            if self.modes.sgr {
                return Some(format!("\x1b[<{button};{column};{line}M").repeat(count));
            }
            // The older report is one byte per coordinate, and text stays one byte up to 127.
            let byte = |n: usize| u8::try_from(n + 32).ok().filter(u8::is_ascii);
            let report = byte(column).zip(byte(line)).map(|(column, line)| {
                format!(
                    "\x1b[M{}{}{}",
                    char::from(button + 32),
                    char::from(column),
                    char::from(line)
                )
            });
            return report.map(|report| report.repeat(count));
        }
        if self.screen.alternate_screen() {
            let intro = if self.screen.application_cursor() {
                "\x1bO"
            } else {
                "\x1b["
            };
            let key = if older { 'A' } else { 'B' };
            return Some(format!("{intro}{key}").repeat(count));
        }
        self.screen.scroll(rows);
        None
    }

    /// The rows on screen as text, without the blanks that fill each line.
    pub fn visible(&self) -> String {
        const ANY: alacritty_terminal::vte::ansi::Rgb =
            alacritty_terminal::vte::ansi::Rgb { r: 0, g: 0, b: 0 };
        let (rows, _) = self.rows(&Palette::dark(ANY, ANY));
        let rows: Vec<_> = rows
            .iter()
            .map(|row| row.text.trim_end_matches(|c: char| c.is_ascii_whitespace()))
            .collect();
        rows.join("\n")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    Ctrl,
    Meta,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    Write(String),
    Paste,
}

/// The paste chord reads this device's clipboard: the host's own would paste what is copied there.
pub fn modified(input: &str, modifier: Modifier, mac: bool) -> Typed {
    if (modifier == Modifier::Meta) == mac && input.eq_ignore_ascii_case("v") {
        return Typed::Paste;
    }
    if let Some(arrow @ ("A" | "B" | "C" | "D")) = input.strip_prefix("\x1b[") {
        let code = if modifier == Modifier::Ctrl { 5 } else { 3 };
        return Typed::Write(format!("\x1b[1;{code}{arrow}"));
    }
    Typed::Write(match modifier {
        Modifier::Meta => format!("\x1b{input}"),
        Modifier::Ctrl => control(input),
    })
}

fn control(input: &str) -> String {
    let Some(first) = input.chars().next() else {
        return String::new();
    };
    let code = match first {
        c if c.is_ascii_alphabetic() => c.to_ascii_lowercase() as u8 - b'a' + 1,
        '@' | ' ' => 0,
        '[' => 0x1b,
        '\\' => 0x1c,
        ']' => 0x1d,
        '^' => 0x1e,
        '_' => 0x1f,
        '?' => 0x7f,
        _ => match input {
            "/" | "7" => 0x1f,
            "2" => 0,
            "3" => 0x1b,
            "4" => 0x1c,
            "5" => 0x1d,
            "6" => 0x1e,
            "8" => 0x7f,
            _ => return input.into(),
        },
    };
    char::from(code).into()
}

/// Pasted text with the bytes that could act as commands taken out, its lines ended as Enter does.
pub fn paste(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' => c,
            c if c.is_ascii_control() => ' ',
            c => c,
        })
        .collect::<String>()
        .replace("\r\n", "\r")
        .replace('\n', "\r")
}

/// The `terminal.write` inputs that carry `data`, in order.
pub fn writes(thread: &str, terminal: &str, data: &str) -> Vec<Value> {
    let mut chunks = Vec::new();
    let (mut start, mut units) = (0, 0);
    for (at, c) in data.char_indices() {
        if units + c.len_utf16() > WRITE_MAX {
            chunks.push(&data[start..at]);
            (start, units) = (at, 0);
        }
        units += c.len_utf16();
    }
    if start < data.len() {
        chunks.push(&data[start..]);
    }
    let count = chunks.len();
    chunks
        .into_iter()
        .enumerate()
        .map(|(index, chunk)| {
            let mut input = json!({"threadId": thread, "terminalId": terminal, "data": chunk});
            if count > 1 {
                input["plainWrite"] = json!(match index {
                    0 => "start",
                    index if index + 1 == count => "end",
                    _ => "continue",
                });
            }
            input
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(history: &str, status: &str, sequence: i64) -> Value {
        json!({"type":"snapshot","snapshot":{"history":history,"status":status,
            "sequence":sequence,"sessionGeneration":"g","cols":20,"rows":4}})
    }

    fn output(data: &str, sequence: i64) -> Value {
        json!({"type":"output","data":data,"sequence":sequence})
    }

    #[test]
    fn a_resumed_stream_never_shows_output_twice() {
        let mut buffer = Buffer::default();
        buffer.apply(&snapshot("one ", "running", 3));
        buffer.apply(&output("lost ", 3));
        buffer.apply(&output("two ", 4));
        assert_eq!(buffer.cursor(), Some((4, "g")));
        let mut resumed = snapshot("three", "running", 6);
        resumed["snapshot"]["incremental"] = json!(true);
        buffer.apply(&resumed);
        assert_eq!(buffer.visible().trim_end(), "one two three");
        buffer.apply(&snapshot("fresh", "running", 9));
        assert_eq!(buffer.visible().trim_end(), "fresh");
        assert_eq!(buffer.attachment, 3);
    }

    #[test]
    fn a_shell_that_ends_leaves_and_one_already_ended_reopens_once() {
        let mut buffer = Buffer::default();
        assert_eq!(buffer.ending(false), None);
        buffer.apply(&snapshot("", "exited", 1));
        assert_eq!(buffer.ending(true), None);
        assert_eq!(buffer.ending(false), Some(Ending::Reopen));
        assert_eq!(buffer.ending(false), None);
        buffer.apply(&json!({"type":"restarted","snapshot":{"history":"","status":"running"}}));
        assert_eq!(buffer.ending(false), None);
        buffer.apply(&json!({"type":"exited","exitCode":0}));
        assert_eq!(buffer.ending(false), Some(Ending::Leave));
    }

    #[test]
    fn a_swipe_goes_to_whoever_owns_the_screen() {
        let mut buffer = Buffer::default();
        buffer.apply(&snapshot("1\r\n2\r\n3\r\n4\r\n5\r\n6", "running", 1));
        assert_eq!(buffer.swipe(2, (0, 0)), None);
        assert!(buffer.visible().starts_with('1'));
        // A mode split across two writes still counts.
        buffer.apply(&output("\x1b[?1049h\x1b[?1h\x1b[?10", 2));
        assert_eq!(buffer.swipe(-2, (0, 0)).as_deref(), Some("\x1bOB\x1bOB"));
        buffer.apply(&output("02;1006h", 3));
        assert_eq!(
            buffer.swipe(1, (4, 99)).as_deref(),
            Some("\x1b[<64;5;4M"),
            "the report stays inside the grid"
        );
    }

    #[test]
    fn a_held_frame_paints_once_it_is_complete() {
        let mut buffer = Buffer::default();
        buffer.apply(&snapshot("", "running", 1));
        assert!(!buffer.apply(&output("\x1b[?2026hhalf", 2)).repaint);
        assert!(buffer.apply(&output(" done\x1b[?2026l", 3)).repaint);
        assert_eq!(buffer.visible().trim_end(), "half done");
    }

    #[test]
    fn new_terminals_take_the_lowest_free_number() {
        let taken = ["term-1", "term-3", "shell"];
        assert_eq!(next_id(taken.into_iter(), None), "term-2");
        let unique = uuid().expect("id");
        let id = next_id(taken.into_iter(), Some(&unique));
        assert_eq!(number(&id), Some("2"));
        assert!(natural("term-9", "term-10").is_lt());
    }

    #[test]
    fn modifiers_and_pastes_send_what_a_keyboard_would() {
        use Modifier::*;
        let write = |text: &str| Typed::Write(text.into());
        assert_eq!(modified("c", Ctrl, true), write("\x03"));
        assert_eq!(modified("v", Ctrl, true), write("\x16"));
        assert_eq!(modified("v", Ctrl, false), Typed::Paste);
        assert_eq!(modified("V", Meta, true), Typed::Paste);
        assert_eq!(modified("\x1b[A", Meta, true), write("\x1b[1;3A"));
        assert_eq!(modified("6", Ctrl, true), write("\x1e"));
        assert_eq!(paste("a\x1b[b\r\nc\nd\te"), "a [b\rc\rd\te");
        let long = "é".repeat(WRITE_MAX * 2 + 1);
        let phases: Vec<_> = writes("t", "term-1", &long)
            .iter()
            .map(|w| w["plainWrite"].clone())
            .collect();
        assert_eq!(phases, ["start", "continue", "end"]);
        assert_eq!(writes("t", "term-1", "x")[0].get("plainWrite"), None);
    }

    #[test]
    fn a_projects_scripts_follow_settings() {
        let script = |name: &str| json!({"id":name,"name":name,"command":"make\nrun; ","icon":"build","closeOnSuccess":true});
        let own = Script::list(&json!([script("own")]));
        let scripts = Scripts::read(&json!({"defaultProjectScripts":[script("shared")],
            "projectScriptOverrides":{"b":null},
            "projectSettingsOverrides":{"c":{"defaultProjectScripts":[]}}}));
        let name = |project: &str| {
            let found = scripts.of(project, &own);
            found.first().map(|s| s.name.clone())
        };
        assert_eq!(name("a").as_deref(), Some("own"));
        assert_eq!(name("b").as_deref(), Some("shared"));
        assert_eq!(name("c"), None);
        assert_eq!(own[0].input(), " make\rrun && exit\r");
    }
}
