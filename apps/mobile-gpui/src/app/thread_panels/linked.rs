//! A thread on a machine this app is not connected to, read through the environment that is
//! linked to it.
use super::sheet::Content;
use super::*;
use crate::app::{conversation::user_bubble, draft, servers, transcript};
use crate::net::{
    Update,
    activity::Activity,
    transcript::{Extras, Media, apply},
};
use crate::thread::{Kind, ThreadState};
use gpui::{ListAlignment, ListOffset, ListState};
use std::time::Duration;

const RETRY: Duration = Duration::from_secs(15);
const RECONNECT: Duration = Duration::from_secs(3);
const NAMES: &str = "link-names";
const HISTORY: &str = "linked-history";
const CONNECT: &str = "linked-connect";
const EDGE: f32 = 17.5;
/// Marks a row whose links to files are about another machine than the open thread's.
const ROW: &str = "linked-";

pub(in crate::app) fn is_linked_row(row: &str) -> bool {
    row.starts_with(ROW)
}

/// Where a thread on another machine can be seen from here.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Far {
    Own(Owner),
    Linked(String),
}

/// An own connection reads and writes, so it wins over a link. One that is down only does when
/// nothing else can show the thread.
fn far(own: Option<(Owner, bool)>, linked: Option<String>) -> Option<Far> {
    match (own, linked) {
        (Some((owner, true)), _) | (Some((owner, false)), None) => Some(Far::Own(owner)),
        (_, Some(label)) => Some(Far::Linked(label)),
        (None, None) => None,
    }
}

#[derive(Clone)]
struct Target {
    via: Owner,
    environment: String,
    thread: String,
    label: String,
    title: String,
}

#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Reading,
    Earlier { loading: bool, missed: bool },
    Empty,
    Message { entry: Entry, user: bool },
    Work { id: String, activity: Arc<Activity> },
    Failure(Failure),
    End,
}

impl Piece {
    fn key(&self) -> &str {
        match self {
            Self::Reading => "reading",
            Self::Earlier { .. } => "earlier",
            Self::Empty => "empty",
            Self::Message { entry, .. } => &entry.id,
            Self::Work { id, .. } => id,
            Self::Failure(_) => "failure",
            Self::End => "end",
        }
    }

    fn is_work(&self) -> bool {
        matches!(self, Self::Work { .. })
    }
}

fn piece(entry: &Entry, extras: Option<&Extras>) -> Option<Piece> {
    if let Some(activity) = extras.and_then(|extras| extras.activity.clone()) {
        return Some(Piece::Work {
            id: entry.id.clone(),
            activity,
        });
    }
    let user = match entry.kind {
        Kind::User if extras.is_some_and(|extras| extras.only_files) => return None,
        Kind::User => true,
        Kind::Assistant => false,
        _ => return None,
    };
    (!entry.text.trim().is_empty()).then(|| Piece::Message {
        entry: entry.clone(),
        user,
    })
}

/// The rows of `old` to replace, and how many of `new` replace them.
fn changed(old: &[Piece], new: &[Piece]) -> (std::ops::Range<usize>, usize) {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (rest, fresh) = (&old[head..], &new[head..]);
    let tail = rest
        .iter()
        .rev()
        .zip(fresh.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    // The space above a row depends on the row before it.
    let tail = if tail == rest.len().min(fresh.len()) && rest.len() == fresh.len() {
        tail
    } else {
        tail.saturating_sub(1)
    };
    (head..old.len() - tail, new.len() - head - tail)
}

enum Detail {
    Reading,
    /// Unset when the machine no longer has the item.
    Read(Option<Box<Activity>>),
    Failed(String),
}

#[derive(Default, PartialEq)]
enum Connect {
    #[default]
    Idle,
    /// Set to the connection once the machine was reached.
    Busy(Option<(Owner, String)>),
    Unreachable(String),
}

/// The part of the thread before what the stream sends, which only grows by asking for it.
#[derive(Default)]
struct History {
    /// Where the stream itself begins. Another beginning makes what was loaded before it useless.
    start: Option<String>,
    cursor: Option<String>,
    items: Vec<Value>,
    entries: Vec<Entry>,
    extras: HashMap<String, Extras>,
    loading: bool,
    missed: bool,
}

pub(super) struct Reading {
    target: Target,
    _watch: Option<gpui::Task<()>>,
    thread: ThreadState,
    title: Option<String>,
    runs: HashMap<String, String>,
    extras: HashMap<String, Extras>,
    /// The thread and item a row was copied from, which is where its details are.
    sources: HashMap<String, (String, String)>,
    history: History,
    error: Option<Failure>,
    open: HashSet<String>,
    details: HashMap<String, Detail>,
    markdown: transcript::Cache,
    pieces: Vec<Piece>,
    working: bool,
    list: ListState,
    connect: Connect,
}

fn sources(rows: &[Value]) -> impl Iterator<Item = (String, (String, String))> + '_ {
    rows.iter().filter_map(|row| {
        let source = |key: &str| row[key].as_str().map(str::to_owned);
        Some((
            row["item"]["id"].as_str()?.to_owned(),
            (source("sourceThreadId")?, source("sourceItemId")?),
        ))
    })
}

fn cursor(page: &Value, key: &str) -> Option<String> {
    (page["hasMoreHistory"] == true)
        .then(|| page[key].as_str().map(str::to_owned))
        .flatten()
}

impl Reading {
    fn new(target: Target) -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(300.));
        list.set_follow_mode(gpui::FollowMode::Tail);
        let mut reading = Self {
            target,
            _watch: None,
            thread: Default::default(),
            title: None,
            runs: HashMap::new(),
            extras: HashMap::new(),
            sources: HashMap::new(),
            history: Default::default(),
            error: None,
            open: HashSet::new(),
            details: HashMap::new(),
            markdown: Default::default(),
            pieces: vec![],
            working: false,
            list,
            connect: Default::default(),
        };
        reading.refresh();
        reading
    }

    /// Takes in one frame of the stream. Tells the row whose details are out of date.
    fn read(&mut self, frame: Value) -> Option<String> {
        self.error = None;
        let media = Media::read(&frame);
        let mut stale = None;
        if frame["kind"] == "snapshot" {
            let projection = &frame["projection"];
            self.title = projection["thread"]["title"].as_str().map(str::to_owned);
            let rows = projection["visibleTurnItems"].as_array();
            self.sources = sources(rows.map_or(&[], Vec::as_slice)).collect();
            let start = cursor(&frame, "historyCursor");
            if start != self.history.start || start.is_none() {
                self.history = History {
                    cursor: start.clone(),
                    start,
                    ..Default::default()
                };
            } else {
                self.sources.extend(sources(&self.history.items));
            }
        } else {
            let event = &frame["event"];
            let kind = event["type"].as_str().unwrap_or_default();
            if let Some(title) = event["payload"]["title"].as_str()
                && kind.starts_with("thread.")
            {
                self.title = Some(title.to_owned());
            }
            if kind == "turn-item.updated" {
                stale = event["payload"]["id"].as_str().map(str::to_owned);
            }
        }
        if let Some(media) = media {
            if media.reset {
                self.runs.clear();
                self.extras.clear();
            }
            self.runs
                .extend(media.runs.into_iter().map(|run| (run.id, run.status)));
            self.extras.extend(media.changes);
        }
        apply(&mut self.thread, frame);
        self.refresh();
        stale
    }

    fn read_history(&mut self, page: &mut Value) {
        self.history.loading = false;
        self.history.cursor = cursor(page, "nextCursor");
        if let Value::Array(mut items) = page["items"].take() {
            self.sources.extend(sources(&items));
            items.append(&mut self.history.items);
            let frame = json!({
                "kind": "snapshot",
                "snapshotSequence": 0,
                "projection": { "visibleTurnItems": items },
            });
            if let Some(media) = Media::read(&frame) {
                self.history.extras = media.changes.into_iter().collect();
            }
            let mut before = ThreadState::default();
            apply(&mut before, frame);
            self.history.entries = before.entries();
            self.history.items = items;
        }
        self.refresh();
    }

    fn all(&self) -> Vec<Piece> {
        if !self.thread.is_seeded() {
            let first = self.error.clone().map_or(Piece::Reading, Piece::Failure);
            return vec![first, Piece::End];
        }
        let live = self.thread.entries();
        let known: HashSet<&str> = live.iter().map(|entry| entry.id.as_str()).collect();
        let before = self
            .history
            .entries
            .iter()
            .filter(|entry| !known.contains(entry.id.as_str()))
            .filter_map(|entry| piece(entry, self.history.extras.get(&entry.id)));
        let mut rows: Vec<_> = before
            .chain(
                live.iter()
                    .filter_map(|entry| piece(entry, self.extras.get(&entry.id))),
            )
            .collect();
        if rows.is_empty() {
            rows.push(Piece::Empty);
        }
        let earlier = self.history.cursor.is_some().then_some(Piece::Earlier {
            loading: self.history.loading,
            missed: self.history.missed,
        });
        earlier
            .into_iter()
            .chain(rows)
            .chain(self.error.clone().map(Piece::Failure))
            .chain([Piece::End])
            .collect()
    }

    /// Brings the list up to date. An earlier page lands above what is being read without moving it.
    fn refresh(&mut self) {
        self.working = self.runs.values().any(|status| {
            matches!(
                status.as_str(),
                "preparing" | "queued" | "starting" | "running" | "waiting"
            )
        }) || self.extras.values().any(|extras| {
            extras.run.is_none() && extras.activity.as_ref().is_some_and(|a| a.running())
        });
        let new = self.all();
        let old = std::mem::take(&mut self.pieces);
        let (range, count) = changed(&old, &new);
        let same = range.len() == count
            && old
                .iter()
                .zip(&new)
                .all(|(before, now)| before.key() == now.key());
        if same {
            if count > 0 {
                self.list.remeasure_items(range);
            }
        } else {
            let top = self.list.logical_scroll_top();
            let read = old
                .get(1)
                .filter(|_| matches!(old.first(), Some(Piece::Earlier { .. })))
                .filter(|_| top.item_ix == 0 && !self.list.is_following_tail());
            let kept = read.and_then(|read| new.iter().position(|now| now.key() == read.key()));
            self.list.splice(range, count);
            if let Some(item_ix) = kept.filter(|&index| index > 1) {
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(0.),
                });
            }
        }
        self.pieces = new;
    }

    fn remeasure(&self, id: &str) {
        if let Some(index) = self.pieces.iter().position(|piece| piece.key() == id) {
            self.list.remeasure_items(index..index + 1);
        }
    }

    fn activity(&self, id: &str) -> Option<&Arc<Activity>> {
        self.pieces.iter().find_map(|piece| match piece {
            Piece::Work { id: own, activity } if own == id => Some(activity),
            _ => None,
        })
    }
}

struct Told {
    title: String,
    detail: String,
    retryable: bool,
}

const READ_ERROR: &str = "PeerLinkThreadReadError";

/// Only a machine that did not answer can answer later with nothing changed.
fn answers_later(failure: &Failure) -> bool {
    failure.tag.as_deref() == Some(READ_ERROR) && failure.reason.as_deref() == Some("unreachable")
}

/// What the row stands for: the call itself, or what the agent wrote.
fn row_text(activity: &Activity) -> Option<String> {
    let body = &activity.body;
    let args = || {
        body.args
            .iter()
            .map(|arg| format!("{}: {}", arg.key, arg.text))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let text = if !body.command.is_empty() {
        body.command.clone()
    } else if !body.args.is_empty() {
        args()
    } else {
        body.text.clone()
    };
    (!text.trim().is_empty()).then_some(text)
}

impl App {
    fn machine(&self, environment: &str) -> Option<&Environment> {
        self.environments.iter().find(|env| {
            let info = env.info.as_ref();
            info.is_some_and(|info| info.environment_id.as_deref() == Some(environment))
        })
    }

    /// Where the thread on `environment` that the open thread points at can be seen.
    pub(in crate::app) fn far_thread(&self, environment: &str) -> Option<Far> {
        let own = self
            .machine(environment)
            .map(|env| (env.id, env.status == Status::Connected));
        let linked = self.panels.links.as_ref();
        far(
            own,
            linked.and_then(|links| links.get(environment)).cloned(),
        )
    }

    /// Only the link can show threads of this machine.
    pub(in crate::app) fn reads_far(&self, machine: &str) -> bool {
        matches!(self.far_thread(machine), Some(Far::Linked(_)))
    }

    /// Opens a thread by its machine's id and its own id there.
    pub(in crate::app) fn open_far(
        &mut self,
        (environment, thread): (String, String),
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.far_thread(&environment) {
            Some(Far::Own(owner)) => self.open(owner, thread, title, cx),
            Some(Far::Linked(label)) => {
                let Some((via, _)) = self.panel_target() else {
                    return;
                };
                self.read_linked(
                    Target {
                        via,
                        environment,
                        thread,
                        label,
                        title,
                    },
                    window,
                    cx,
                );
            }
            None => {}
        }
    }

    /// Asks once for the names of the linked machines, and only when an agent works on a machine
    /// that this app has no connection to.
    pub(in crate::app) fn know_links(&mut self, cx: &mut Context<Self>) {
        if self.panels.links.is_some() || !matches!(self.screen, Screen::Thread { .. }) {
            return;
        }
        let tasks = self.panels.notices.tasks.iter();
        let tasks = tasks.filter_map(|task| task.child.as_ref()?.environment.as_ref());
        let agents = self.media.agents.values();
        let agents = agents.filter_map(|agent| Some(&agent.remote.as_ref()?.0));
        let away = |id: &String| {
            let own = self.machine(id);
            own.is_none_or(|env| env.status != Status::Connected)
        };
        if !tasks.chain(agents).any(away)
            || !self.panel_allows(|_| true)
            || !self.features().is_some_and(|features| features.links)
        {
            return;
        }
        let Some((owner, _)) = self.panel_target() else {
            return;
        };
        self.run(
            NAMES,
            (owner, Method::LinkNames, json!({})),
            cx,
            |app, answer, _, _| {
                let answer = answer.unwrap_or_default();
                let links = answer["links"].as_array().into_iter().flatten();
                let links = links.filter_map(|link| {
                    let field = |key: &str| link[key].as_str().map(str::to_owned);
                    Some((field("environmentId")?, field("label")?))
                });
                app.panels.links = Some(links.collect());
            },
        );
    }

    fn read_linked(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let reading = Reading::new(target);
        let app = cx.weak_entity();
        // The list is borrowed while it tells of a scroll, so the page is asked for afterwards.
        reading.list.set_scroll_handler(move |event, _, cx| {
            if event.visible_range.start == 0 && event.is_scrolled && !event.is_following_tail {
                let app = app.clone();
                cx.defer(move |cx| {
                    let _ = app.update(cx, |app, cx| app.read_earlier(false, cx));
                });
            }
        });
        self.panels.reading = Some(reading);
        self.watch_linked(cx);
        self.open_sheet(Content::Linked, window, cx);
    }

    fn watch_linked(&mut self, cx: &mut Context<Self>) {
        let watch = cx.spawn(async move |this, cx| {
            loop {
                let asked = this.update(cx, |app, _| {
                    let target = &app.panels.reading.as_ref()?.target;
                    let call = json!({
                        "environmentId": target.environment,
                        "threadId": target.thread,
                    });
                    Some(app.call_on(target.via, Method::LinkedThread, call))
                });
                let Ok(Some(rx)) = asked else {
                    return;
                };
                let failure = loop {
                    let answer = match &rx {
                        Some(rx) => rx.recv().await.ok(),
                        None => None,
                    };
                    match answer {
                        Some(Ok(frame)) => {
                            if this
                                .update(cx, |app, cx| app.linked_frame(frame, cx))
                                .is_err()
                            {
                                return;
                            }
                        }
                        Some(Err(failure)) => break Some(failure),
                        None => break None,
                    }
                };
                // A stream that ends without a word lost its connection, which comes back by itself.
                let wait = match &failure {
                    None => RECONNECT,
                    Some(failure) if answers_later(failure) => RETRY,
                    Some(_) => Duration::ZERO,
                };
                if let Some(failure) = failure {
                    let _ = this.update(cx, |app, cx| {
                        if let Some(reading) = &mut app.panels.reading {
                            reading.error = Some(failure);
                            reading.refresh();
                            cx.notify();
                        }
                    });
                }
                if wait.is_zero() {
                    return;
                }
                cx.background_executor().timer(wait).await;
            }
        });
        if let Some(reading) = &mut self.panels.reading {
            reading._watch = Some(watch);
        }
        cx.notify();
    }

    fn linked_frame(&mut self, frame: Value, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.panels.reading else {
            return;
        };
        if let Some(id) = reading.read(frame)
            && reading.details.remove(&id).is_some()
        {
            self.read_linked_item(&id, cx);
        }
        cx.notify();
    }

    /// `asked` when the reader tapped for it, which also asks again after a failure.
    fn read_earlier(&mut self, asked: bool, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.panels.reading else {
            return;
        };
        let history = &mut reading.history;
        let Some(cursor) = history.cursor.clone() else {
            return;
        };
        if history.loading || (history.missed && !asked) {
            return;
        }
        history.loading = true;
        history.missed = false;
        reading.list.pause_following_tail();
        reading.refresh();
        let target = reading.target.clone();
        let call = json!({
            "environmentId": target.environment,
            "threadId": target.thread,
            "cursor": cursor,
        });
        let (key, call) = (
            format!("{HISTORY}-{}-{cursor}", target.thread),
            (target.via, Method::LinkedHistory, call),
        );
        self.run(&key, call, cx, move |app, answer, _, _| {
            let Some(reading) = &mut app.panels.reading else {
                return;
            };
            if reading.target.thread != target.thread
                || reading.history.cursor.as_ref() != Some(&cursor)
            {
                return;
            }
            match answer {
                Ok(mut page) => reading.read_history(&mut page),
                Err(_) => {
                    reading.history.loading = false;
                    reading.history.missed = true;
                    reading.refresh();
                }
            }
        });
    }

    fn toggle_linked_row(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.panels.reading else {
            return;
        };
        if !reading.open.remove(id) {
            reading.open.insert(id.to_owned());
        }
        reading.remeasure(id);
        self.read_linked_item(id, cx);
        cx.notify();
    }

    /// The stream leaves long output out. An open row reads its item in full through the link.
    fn read_linked_item(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.panels.reading else {
            return;
        };
        let known = matches!(
            reading.details.get(id),
            Some(Detail::Reading | Detail::Read(_))
        );
        let omitted = reading.activity(id).is_some_and(|a| a.body.omitted);
        if known || !omitted || !reading.open.contains(id) {
            return;
        }
        let target = reading.target.clone();
        let own = || (target.thread.clone(), id.to_owned());
        let (thread, item) = reading.sources.get(id).cloned().unwrap_or_else(own);
        let call = json!({
            "environmentId": target.environment,
            "threadId": thread,
            "itemId": item,
        });
        let rx = self.call_on(target.via, Method::LinkedItem, call);
        let id = id.to_owned();
        reading_detail(self, &id, Detail::Reading);
        cx.spawn(async move |this, cx| {
            let answer = match rx {
                Some(rx) => rx.recv().await.ok(),
                None => None,
            };
            let _ = this.update(cx, |app, cx| {
                let detail = match answer {
                    Some(Ok(answer)) => Detail::Read(Activity::read(&answer["item"]).map(Box::new)),
                    Some(Err(failure)) => {
                        Detail::Failed(failure.text().unwrap_or_default().to_owned())
                    }
                    None => Detail::Failed(String::new()),
                };
                let waits = app.panels.reading.as_ref().is_some_and(|reading| {
                    reading.target.thread == target.thread
                        && matches!(reading.details.get(&id), Some(Detail::Reading))
                });
                if waits {
                    reading_detail(app, &id, detail);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn linked_at_top(&self) -> Option<bool> {
        let top = self.panels.reading.as_ref()?.list.logical_scroll_top();
        Some(top.item_ix == 0 && top.offset_in_item <= px(0.))
    }

    fn via_name(&self, via: Owner) -> String {
        let env = self.environments.iter().find(|env| env.id == via);
        env.map_or_else(|| self.local("this environment"), draft::machine_name)
    }

    fn linked_failure(&self, failure: &Failure, target: &Target) -> Told {
        let via = self.via_name(target.via);
        let label = failure.label.as_deref().unwrap_or(&target.label);
        let say = |text: &str| {
            self.local(text)
                .replace("{via}", &via)
                .replace("{label}", label)
        };
        let said = failure.text().unwrap_or_default().to_owned();
        if failure.tag.as_deref() != Some(READ_ERROR) {
            return Told {
                title: say("Could not read this thread through {via}"),
                detail: if said.is_empty() {
                    say("{via} may need an update before it can read linked threads.")
                } else {
                    said
                },
                retryable: true,
            };
        }
        let (title, detail) = match failure.reason.as_deref().unwrap_or_default() {
            "disabled" => (
                "Linked environments is off on {via}",
                say(
                    "Turn it on in {via}'s Settings → Labs to read threads on the machines it links to.",
                ),
            ),
            "unknown_link" => (
                "{via} is no longer linked to {label}",
                say(
                    "Link it again in {via}'s Settings → Connections to read its threads from here.",
                ),
            ),
            "expired" => (
                "The link from {via} to {label} expired",
                say("Link it again in {via}'s Settings → Connections with a new pairing code."),
            ),
            "rejected" => ("{label} refused the read", said),
            "thread_not_found" => (
                "This thread is no longer on {label}",
                say("It may have been deleted there."),
            ),
            "incompatible" => ("{label} needs an update", said),
            _ => ("{label} is not answering {via}", said),
        };
        Told {
            title: say(title),
            detail,
            retryable: answers_later(failure),
        }
    }

    fn danger_card(&self, title: String, detail: String) -> Div {
        let p = self.settings.prefs.appearance.palette();
        column(3.5)
            .rounded(px(18.))
            .border_1()
            .border_color(rgb(p.danger_border))
            .bg(rgb(p.danger_bg))
            .px(px(12.25))
            .py(px(10.5))
            .child(note_text(title, p.danger).font_weight(crate::MEDIUM))
            .when(!detail.is_empty(), |card| {
                card.child(note_text(detail, p.danger))
            })
    }

    fn linked_row(&mut self, index: usize, width: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let Some(reading) = &self.panels.reading else {
            return div().into_any_element();
        };
        let Some(piece) = reading.pieces.get(index).cloned() else {
            return div().into_any_element();
        };
        let before = index.checked_sub(1).and_then(|at| reading.pieces.get(at));
        let gap = match before {
            Some(before) if before.is_work() && piece.is_work() => 5.25,
            _ => 10.5,
        };
        let row = div().w_full().px(px(EDGE)).pt(px(gap));
        let width = width - 2. * EDGE;
        match piece {
            Piece::End => div().h(px(10.5)).into_any_element(),
            Piece::Reading => row
                .flex()
                .items_center()
                .gap(px(7.))
                .pt(px(31.5))
                .debug_selector(|| "linked-reading".into())
                .child(self.spinner(20., p.muted, cx))
                .child(note_text(
                    self.local("Reading from {label}…")
                        .replace("{label}", &reading.target.label),
                    p.muted,
                ))
                .into_any_element(),
            Piece::Empty => row
                .child(note_text(
                    self.local("Nothing in this thread yet."),
                    p.muted,
                ))
                .into_any_element(),
            Piece::Earlier { loading, missed } => {
                let label = self.local("Load earlier");
                let button = compact("linked-earlier", label, Tone::Text, !loading, p)
                    .self_center()
                    .when(!loading, |button| {
                        button.on_click(cx.listener(|app, _, _, cx| app.read_earlier(true, cx)))
                    });
                row.flex()
                    .flex_col()
                    .child(self.loading(button, loading, cx))
                    .when(missed, |row| {
                        let text = self.local("Could not load earlier turns. Try again.");
                        row.child(small(text, p.danger).w_full().text_center())
                    })
                    .into_any_element()
            }
            Piece::Failure(failure) => {
                let told = self.linked_failure(&failure, &reading.target);
                let stale = reading.thread.is_seeded();
                let detail = if stale {
                    let kept = self.local("Showing what was read before.");
                    format!("{} {kept}", told.detail).trim().to_owned()
                } else {
                    told.detail
                };
                let again = told.retryable.then(|| {
                    let label = self.local("Try again");
                    compact("linked-retry", label, Tone::Secondary, true, p)
                        .mt(px(7.))
                        .on_click(cx.listener(|app, _, _, cx| {
                            if let Some(reading) = &mut app.panels.reading {
                                reading.error = None;
                                reading.refresh();
                            }
                            app.watch_linked(cx);
                        }))
                });
                row.child(self.danger_card(told.title, detail).children(again))
                    .debug_selector(|| "linked-failure".into())
                    .into_any_element()
            }
            Piece::Message { entry, user } => {
                let measure = if user { width * 0.88 - 24.5 } else { width };
                let math = self.settings.prefs.appearance.math && !user;
                let Some(reading) = &mut self.panels.reading else {
                    return div().into_any_element();
                };
                let blocks = reading.markdown.blocks(&entry, math);
                let id = SharedString::from(format!("{ROW}{}", entry.id));
                let body = transcript::message(&blocks, self, &id, user, measure, cx)
                    .debug_selector(move || id.to_string());
                if user {
                    row.flex().justify_end().child(user_bubble(body, p))
                } else {
                    row.child(body)
                }
                .into_any_element()
            }
            Piece::Work { id, activity } => row
                .child(self.linked_work(&id, &activity, cx))
                .into_any_element(),
        }
    }

    fn linked_work(&self, id: &str, activity: &Activity, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let reading = self.panels.reading.as_ref();
        let open = reading.is_some_and(|reading| reading.open.contains(id));
        let mono = |text: String, color: u32| {
            div()
                .font_family(self.settings.prefs.appearance.mono())
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(rgb(color))
                .child(text)
        };
        let row = format!("linked-work-{id}");
        let color = if activity.failed { p.danger } else { p.muted };
        let line = mono(activity.row.clone(), color)
            .id(SharedString::from(row.clone()))
            .debug_selector(|| row)
            .when(!open, |line| line.truncate())
            .when(open, |line| {
                line.min_h(px(44.)).flex().flex_col().justify_center()
            })
            .when(activity.expands || activity.body.omitted, |line| {
                let id = id.to_owned();
                line.role(gpui::Role::Button)
                    .aria_expanded(open)
                    .active(|line| line.opacity(0.7))
                    .on_click(cx.listener(move |app, _, _, cx| app.toggle_linked_row(&id, cx)))
            });
        if !open {
            return column(0.).child(line);
        }
        let detail = reading.and_then(|reading| reading.details.get(id));
        let read = match detail {
            Some(Detail::Read(Some(read))) => Some(read.as_ref()),
            _ => None,
        };
        let body = row_text(read.unwrap_or(activity));
        let written = |activity: &Activity| {
            let output = &activity.body.output;
            (!output.trim().is_empty()).then(|| output.clone())
        };
        let output = if !activity.body.omitted {
            written(activity)
        } else {
            match detail {
                Some(Detail::Read(Some(read))) => written(read).or_else(|| {
                    let called = !read.body.command.is_empty() || !read.body.args.is_empty();
                    (called || body.is_none()).then(|| self.local("No output."))
                }),
                Some(Detail::Read(None)) => Some(self.local("Output is no longer available.")),
                Some(Detail::Failed(error)) => {
                    let text = self.local("Couldn't load output: {error}");
                    Some(text.replace("{error}", error))
                }
                _ => Some(self.local("Loading output…")),
            }
        };
        let framed = |text: String| {
            mono(text, p.muted)
                .mt(px(3.5))
                .p(px(7.))
                .rounded(px(9.))
                .bg(rgb(p.subtle))
        };
        let again = matches!(detail, Some(Detail::Failed(_))).then(|| {
            let id = id.to_owned();
            let label = self.local("Try again");
            compact("linked-output-retry", label, Tone::Secondary, true, p)
                .mt(px(5.25))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.read_linked_item(&id, cx);
                    cx.notify();
                }))
        });
        column(0.)
            .child(line)
            .children(body.map(framed))
            .children(output.map(framed))
            .children(again)
    }

    pub(super) fn linked_sheet(
        &mut self,
        width: f32,
        foot: f32,
        cx: &mut Context<Self>,
    ) -> (String, Div) {
        let p = self.settings.prefs.appearance.palette();
        let Some(reading) = &self.panels.reading else {
            return (String::new(), div());
        };
        let label = reading.target.label.clone();
        let filled = |title: &&String| !title.trim().is_empty();
        let title = reading
            .title
            .as_ref()
            .filter(filled)
            .or(Some(&reading.target.title).filter(filled))
            .cloned()
            .unwrap_or_else(|| self.local("Thread on {label}").replace("{label}", &label));
        let place = self
            .local(if reading.working {
                "On {label} via {via} · Working"
            } else {
                "On {label} via {via}"
            })
            .replace("{label}", &label)
            .replace("{via}", &self.via_name(reading.target.via));
        let connecting = matches!(reading.connect, Connect::Busy(_));
        let notice = match &reading.connect {
            Connect::Idle => None,
            Connect::Busy(_) => {
                let text = self.local("Connecting to {environment}...");
                Some(small(text.replace("{environment}", &label), p.muted).px(px(7.)))
            }
            Connect::Unreachable(label) => Some(self.danger_card(
                self.local("{label} is not reachable from this device")
                    .replace("{label}", label),
                self.local("Join a network it is on, such as its Tailscale network, and try again. You can keep reading here."),
            )),
        };
        let button = action(
            "linked-connect".into(),
            self.local("Connect to interact"),
            Tone::Secondary,
            !connecting,
            p,
        )
        .w_auto()
        .px(px(14.))
        .when(!connecting, |button| {
            button.on_click(cx.listener(|app, _, _, cx| app.connect_linked(cx)))
        });
        let bar = div()
            .debug_selector(|| "linked-bar".into())
            .flex()
            .items_center()
            .gap(px(10.5))
            .min_h(px(56.))
            .rounded(px(28.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .pl(px(17.5))
            .pr(px(6.))
            .child(
                column(1.75)
                    .flex_1()
                    .child(
                        note_text(self.local("Read-only"), p.text)
                            .font_weight(gpui::FontWeight::BOLD)
                            .truncate(),
                    )
                    .child(small(place, p.secondary_label()).truncate()),
            )
            .child(self.loading(button, connecting, cx));
        let list = reading.list.clone();
        let row =
            cx.processor(move |app: &mut Self, index, _, cx| app.linked_row(index, width, cx));
        let body = column(0.)
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .debug_selector(|| "linked-feed".into())
                    .flex_1()
                    .min_h_0()
                    .child(gpui::list(list, row).size_full()),
            )
            .child(
                column(7.)
                    .flex_none()
                    .px(px(10.5))
                    .pt(px(5.25))
                    .pb(px(foot))
                    .children(notice)
                    .child(bar),
            );
        (title, body)
    }

    fn connect_linked(&mut self, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.panels.reading else {
            return;
        };
        reading.connect = Connect::Busy(None);
        let target = reading.target.clone();
        if !self.panel_allows(|access| access.access_write) {
            return self.connect_by_hand(None, cx);
        }
        let call = json!({ "environmentId": target.environment });
        self.run(
            CONNECT,
            (target.via, Method::PairClient, call),
            cx,
            move |app, answer, _, cx| match answer {
                Ok(mut pairing) => {
                    let label = pairing["label"]
                        .as_str()
                        .unwrap_or(&target.label)
                        .to_owned();
                    let urls = pairing["urls"].take();
                    let first = urls[0].as_str().map(str::to_owned);
                    let code = pairing["credential"].as_str().map(str::to_owned);
                    let call = json!({ "urls": urls, "environmentId": target.environment });
                    app.run(
                        CONNECT,
                        (target.via, Method::Reach, call),
                        cx,
                        move |app, answer, _, cx| {
                            let host = answer.ok().and_then(|url| Some(url.as_str()?.to_owned()));
                            match (host, code) {
                                (host, None) => app.connect_by_hand(host.or(first), cx),
                                (Some(host), Some(code)) => app.pair_linked(host, code, cx),
                                (None, Some(_)) => {
                                    if let Some(reading) = &mut app.panels.reading {
                                        reading.connect = Connect::Unreachable(label);
                                    }
                                }
                            }
                        },
                    );
                }
                Err(_) => app.connect_by_hand(None, cx),
            },
        );
    }

    fn pair_linked(&mut self, host: String, code: String, cx: &mut Context<Self>) {
        if self.panels.reading.is_none() {
            return;
        }
        let Ok(base) = servers::address(&host) else {
            return self.connect_by_hand(Some(host), cx);
        };
        let known = self.environments.iter().find(|env| env.base == base);
        if let Some(known) = known.map(|env| env.id) {
            self.remove_environment(known, cx);
        }
        let owner = self.start_connection(base, Some(code));
        if let Some(reading) = &mut self.panels.reading {
            reading.connect = Connect::Busy(Some((owner, host)));
        }
    }

    /// Follows the connection the sheet is making. Says whether that is all there is to do.
    pub(in crate::app) fn settles_linked(
        &mut self,
        owner: Owner,
        update: &Update,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(reading) = &mut self.panels.reading else {
            return false;
        };
        let host = match &reading.connect {
            Connect::Busy(Some((joining, host))) if *joining == owner => host.clone(),
            _ => return false,
        };
        match update {
            Update::Connected(_) => {
                reading.connect = Connect::Idle;
                let (target, title) = (reading.target.clone(), reading.title.clone());
                Self::in_window(cx, move |app, window, cx| {
                    app.close_sheet(window, cx);
                    app.open(owner, target.thread, title.unwrap_or(target.title), cx);
                });
                false
            }
            Update::PairingRequired(_) | Update::Failed(_) => {
                self.remove_environment(owner, cx);
                self.connect_by_hand(Some(host), cx);
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// The machine cannot be paired in one step, so the page for it opens with what is known.
    fn connect_by_hand(&mut self, host: Option<String>, cx: &mut Context<Self>) {
        if self.panels.reading.is_none() {
            return;
        }
        Self::in_window(cx, move |app, window, cx| {
            app.sheet_closed();
            app.add_environment(window, cx);
            if let Some(host) = host {
                app.url
                    .update(cx, |field, cx| field.set_text(&host, window, cx));
            }
        });
    }
}

fn reading_detail(app: &mut App, id: &str, detail: Detail) {
    if let Some(reading) = &mut app.panels.reading {
        reading.details.insert(id.to_owned(), detail);
        reading.remeasure(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, text: &str) -> Value {
        json!({
            "sourceThreadId": "origin",
            "sourceItemId": format!("{id}-there"),
            "visibility": "local",
            "item": {
                "id": id, "type": "assistant_message", "ordinal": 1, "text": text,
                "status": "completed",
            },
        })
    }

    fn snapshot(cursor: Option<&str>, items: Vec<Value>) -> Value {
        json!({
            "kind": "snapshot",
            "snapshotSequence": 4,
            "historyCursor": cursor,
            "hasMoreHistory": cursor.is_some(),
            "projection": { "thread": { "title": "Far" }, "visibleTurnItems": items },
        })
    }

    fn keys(reading: &Reading) -> Vec<&str> {
        reading.pieces.iter().map(Piece::key).collect()
    }

    fn reading() -> Reading {
        Reading::new(Target {
            via: 1,
            environment: "far".into(),
            thread: "thread".into(),
            label: "Far".into(),
            title: String::new(),
        })
    }

    #[test]
    fn an_earlier_page_stays_through_a_reconnect_and_goes_with_another_window() {
        let mut reading = reading();
        assert_eq!(keys(&reading), ["reading", "end"]);
        reading.read(snapshot(Some("a"), vec![message("two", "b")]));
        assert_eq!(keys(&reading), ["earlier", "two", "end"]);
        let mut page = json!({
            "items": [message("one", "a"), message("two", "b")],
            "nextCursor": null,
            "hasMoreHistory": false,
        });
        reading.read_history(&mut page);
        assert_eq!(keys(&reading), ["one", "two", "end"]);
        assert_eq!(
            reading.sources["one"],
            ("origin".to_owned(), "one-there".to_owned())
        );
        reading.read(snapshot(Some("a"), vec![message("two", "c")]));
        assert_eq!(keys(&reading), ["one", "two", "end"]);
        assert_eq!(reading.list.item_count(), 3);
        reading.read(snapshot(Some("b"), vec![message("three", "d")]));
        assert_eq!(keys(&reading), ["earlier", "three", "end"]);
        assert_eq!(reading.list.item_count(), 3);
    }

    #[test]
    fn a_link_shows_a_thread_only_without_a_working_connection() {
        let linked = || Some("Far".to_owned());
        assert_eq!(far(Some((1, true)), linked()), Some(Far::Own(1)));
        assert_eq!(
            far(Some((1, false)), linked()),
            Some(Far::Linked("Far".into()))
        );
        assert_eq!(far(Some((1, false)), None), Some(Far::Own(1)));
        assert_eq!(far(None, None), None);
    }
}
