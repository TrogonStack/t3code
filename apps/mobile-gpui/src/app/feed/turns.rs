//! Which turn each part of the feed belongs to, and what a finished turn folds away.

use super::{
    Item, Source,
    replies::{self, Phase, Reply, Step as Said},
};
use crate::{
    net::{
        activity::{Activity, Kind as Act},
        mcp_app::Reference,
        transcript::{Extras, Run},
    },
    thread::{Entry, Kind},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Copy)]
pub struct Step<'a> {
    pub id: &'a str,
    pub activity: &'a Arc<Activity>,
    pub running: bool,
    pub created: Option<i64>,
}

impl Step<'_> {
    pub fn item(&self) -> Item {
        Item {
            id: self.id.to_owned(),
            activity: self.activity.clone(),
            running: self.running,
            created: self.created,
        }
    }

    pub fn settled(&self) -> bool {
        !self.running && !self.activity.failed
    }
}

pub enum Body<'a> {
    User,
    Reply,
    Sent,
    Render,
    App(&'a std::sync::Arc<Reference>),
    Work(Vec<Step<'a>>),
}

pub struct Block<'a> {
    pub id: &'a str,
    pub entry: &'a Entry,
    pub extras: Option<&'a Extras>,
    pub run: Option<&'a str>,
    pub created: Option<i64>,
    pub ended: Option<i64>,
    pub body: Body<'a>,
}

impl<'a> Block<'a> {
    pub fn steps(&self) -> &[Step<'a>] {
        match &self.body {
            Body::Work(steps) => steps,
            _ => &[],
        }
    }

    pub fn is(&self, kind: Act) -> bool {
        self.steps().iter().any(|step| step.activity.kind == kind)
    }

    pub fn user(&self) -> bool {
        matches!(self.body, Body::User)
    }

    pub fn reply(&self) -> bool {
        matches!(self.body, Body::Reply)
    }

    pub fn has(&self, flag: fn(&Extras) -> bool) -> bool {
        self.extras.is_some_and(flag)
    }

    pub fn steer(&self) -> bool {
        self.user() && self.has(|extras| extras.steer)
    }

    /// A new response starts after this block.
    pub fn asks(&self) -> bool {
        (self.user() && !self.steer()) || self.is(Act::Notification)
    }

    pub fn streaming(&self) -> bool {
        self.reply() && self.has(|extras| extras.streaming)
    }

    pub fn terminal(&self) -> bool {
        self.reply() && !self.has(|extras| extras.asynchronous)
    }

    pub fn stays_out(&self) -> bool {
        match &self.body {
            Body::Sent | Body::Render | Body::App(_) => true,
            Body::Work(steps) => steps.iter().any(|step| {
                let activity = step.activity;
                activity.prominent
                    || !activity.answers.is_empty()
                    || matches!(activity.kind, Act::Notification | Act::Handoff)
                    || (activity.kind == Act::Subagent && step.running)
            }),
            _ => false,
        }
    }

    pub fn said(&self) -> Vec<Said<'a>> {
        match &self.body {
            Body::Reply => vec![Said::Reply(Reply {
                id: self.id,
                text: &self.entry.text,
                phase: match self.extras {
                    Some(extras) if extras.final_answer => Phase::Final,
                    Some(extras) if extras.commentary => Phase::Commentary,
                    _ => Phase::Unknown,
                },
                later: !self.terminal(),
            })],
            Body::Work(steps) => steps
                .iter()
                .map(|step| match step.activity.kind {
                    _ if !step.activity.answers.is_empty() => Said::Answer,
                    Act::Reasoning => Said::Thought,
                    Act::Question | Act::Approval => Said::Pause,
                    _ if step.activity.pauses => Said::Pause,
                    _ => Said::Tool(&step.activity.tool),
                })
                .collect(),
            Body::User => vec![],
            Body::Sent | Body::Render | Body::App(_) => vec![Said::Tool("")],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key<'a> {
    Run(&'a str),
    /// Work without a run folds under the message that asked for it.
    Prompt(&'a str),
}

impl Key<'_> {
    pub fn text(self) -> String {
        match self {
            Self::Run(id) => id.to_owned(),
            Self::Prompt(id) => format!("runless:{id}"),
        }
    }
}

/// The app that a tool answered with follows its call as a block of its own.
fn shown_app<'a>(
    entry: &'a Entry,
    extras: Option<&'a Extras>,
    run: Option<&'a str>,
    created: Option<i64>,
) -> Option<Block<'a>> {
    let app = extras?.activity.as_ref()?.app.as_ref()?;
    Some(Block {
        id: &app.id,
        entry,
        extras,
        run,
        created,
        ended: created,
        body: Body::App(app),
    })
}

/// The feed as blocks: one per message, and one per run of neighbouring work.
pub fn blocks<'a>(source: &Source<'a>) -> Vec<Block<'a>> {
    let answered: HashSet<String> = source
        .extras
        .values()
        .filter_map(|extras| extras.activity.as_ref())
        .filter(|activity| !activity.answers.is_empty())
        .filter_map(|activity| Some(format!("async-answer:{}", activity.request.as_ref()?)))
        .collect();
    let mut blocks: Vec<Block<'a>> = Vec::new();
    for entry in source.entries {
        let extras = source.extras.get(&entry.id);
        let run = extras.and_then(|extras| extras.run.as_deref());
        let status = run
            .and_then(|run| source.runs.get(run))
            .map(|run| run.status.as_str());
        if status == Some("rolled_back") {
            continue;
        }
        let created = extras.and_then(|extras| extras.created_ms);
        let ended = extras.and_then(|extras| extras.updated_ms).or(created);
        let body = match entry.kind {
            Kind::User => {
                let dropped = extras.is_some_and(|extras| {
                    (extras.queued
                        && (extras.pending || matches!(status, Some("queued" | "cancelled"))))
                        || extras
                            .message
                            .as_ref()
                            .is_some_and(|id| answered.contains(id))
                });
                if dropped {
                    continue;
                }
                Body::User
            }
            Kind::Assistant if extras.is_some_and(|extras| extras.sent) => Body::Sent,
            Kind::Assistant => Body::Reply,
            Kind::HtmlRender(_) => Body::Render,
            Kind::Work => {
                let Some(activity) = extras.and_then(|extras| extras.activity.as_ref()) else {
                    continue;
                };
                let step = Step {
                    id: &entry.id,
                    activity,
                    running: activity.running(),
                    created,
                };
                if let Some(Block {
                    run: last,
                    body: Body::Work(steps),
                    ..
                }) = blocks.last_mut()
                    && *last == run
                    && let Some(first) = steps.first()
                    && !activity.alone()
                    && !first.activity.alone()
                    && (first.activity.kind == Act::Subagent) == (activity.kind == Act::Subagent)
                    && (activity.kind != Act::Subagent
                        || first.activity.provider_turn == activity.provider_turn)
                {
                    steps.push(step);
                    blocks.extend(shown_app(entry, extras, run, created));
                    continue;
                }
                Body::Work(vec![step])
            }
        };
        let work = matches!(body, Body::Work(_));
        blocks.push(Block {
            id: &entry.id,
            entry,
            extras,
            run,
            created,
            ended: if work { created } else { ended },
            body,
        });
        blocks.extend(shown_app(entry, extras, run, created));
    }
    blocks
}

pub struct Turn<'a> {
    pub key: Key<'a>,
    pub start: Option<i64>,
    pub blocks: Vec<usize>,
    /// Where in `blocks` the work after a steer begins, and the steer's own block.
    pub steers: Vec<(usize, usize)>,
}

pub fn turns<'a>(blocks: &[Block<'a>]) -> (Vec<Turn<'a>>, Option<Key<'a>>) {
    let mut prompts: HashMap<&str, usize> = HashMap::new();
    for (index, block) in blocks.iter().enumerate() {
        if let Some(run) = block.run.filter(|_| block.user() && !block.steer()) {
            prompts.entry(run).or_insert(index);
        }
    }
    let mut turns: Vec<Turn<'a>> = Vec::new();
    let mut at: HashMap<Key<'a>, usize> = HashMap::new();
    let mut runless = None;
    let mut response = None;
    let mut boundary = None;
    for (index, block) in blocks.iter().enumerate() {
        if block.user() {
            if block.steer()
                && let Some(turn) = block
                    .run
                    .and_then(|run| at.get(&Key::Run(run)))
                    .and_then(|at| turns.get_mut(*at))
                && !turn.blocks.is_empty()
            {
                let start = turn.blocks.len();
                turn.steers.retain(|(at, _)| *at != start);
                turn.steers.push((start, index));
            }
            boundary = block.created;
            runless = block.run.is_none().then_some(Key::Prompt(block.id));
            response = block.run.map(Key::Run).or(runless);
            continue;
        }
        let Some(own) = block.run.map(Key::Run).or(runless) else {
            continue;
        };
        let later = matches!(own, Key::Run(run) if prompts.get(run).is_some_and(|at| *at > index));
        let key = response.filter(|_| later).unwrap_or(own);
        let slot = *at.entry(key).or_insert_with(|| {
            turns.push(Turn {
                key,
                start: boundary.take().filter(|_| response == Some(key)),
                blocks: Vec::new(),
                steers: Vec::new(),
            });
            turns.len() - 1
        });
        if let Some(turn) = turns.get_mut(slot) {
            turn.blocks.push(index);
        }
    }
    (turns, runless)
}

impl Turn<'_> {
    pub fn streaming(&self, blocks: &[Block]) -> bool {
        self.of(blocks).any(|(_, block)| block.streaming())
    }

    pub fn of<'b, 'a>(
        &self,
        blocks: &'b [Block<'a>],
    ) -> impl DoubleEndedIterator<Item = (usize, &'b Block<'a>)> {
        self.blocks
            .iter()
            .enumerate()
            .filter_map(|(at, index)| Some((at, blocks.get(*index)?)))
    }
}

pub fn retained<'a>(blocks: &[Block<'a>], turns: &[Turn]) -> HashSet<&'a str> {
    let mut kept = HashSet::new();
    for turn in turns.iter().filter(|turn| !turn.streaming(blocks)) {
        let steers: HashSet<usize> = turn.steers.iter().map(|(at, _)| *at).collect();
        let mut said = Vec::new();
        for (at, block) in turn.of(blocks) {
            if steers.contains(&at) {
                said.push(Said::Steer);
            }
            said.extend(block.said());
        }
        if steers.contains(&turn.blocks.len()) {
            said.push(Said::Steer);
        }
        kept.extend(replies::retained(&said));
    }
    kept
}

pub struct Fold<'a> {
    pub key: String,
    pub label: String,
    pub hidden: Vec<&'a str>,
}

/// "4.7s", "12s", "2m 5s" or "1h 2m 5s".
pub fn duration(ms: i64) -> String {
    if ms < 1_000 {
        return format!("{}ms", ms.max(1));
    }
    if ms < 10_000 {
        let tenths = (ms + 50) / 100;
        return match tenths % 10 {
            0 => format!("{}s", tenths / 10),
            tenth => format!("{}.{tenth}s", tenths / 10),
        };
    }
    let seconds = (ms + 500) / 1_000;
    let (hours, minutes, seconds) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    let mut parts = Vec::new();
    if hours > 0 {
        parts.push(format!("{hours}h"));
    }
    if minutes > 0 {
        parts.push(format!("{minutes}m"));
    }
    if seconds > 0 || hours == 0 {
        parts.push(format!("{seconds}s"));
    }
    parts.join(" ")
}

pub struct Feed<'a, 'b> {
    pub source: &'b Source<'a>,
    pub latest: Option<Run>,
    pub active: Option<String>,
    pub failed: HashSet<&'a str>,
    pub working: bool,
}

impl<'a> Feed<'a, '_> {
    pub fn current(&self, run: Option<&str>) -> bool {
        self.working && run == self.active.as_deref()
    }

    /// The turn under way, which never folds.
    pub fn owns(&self, key: Key, runless: Option<Key>) -> bool {
        match key {
            Key::Run(run) => Some(run) == self.active.as_deref(),
            Key::Prompt(_) => self.current(None) && Some(key) == runless,
        }
    }

    pub fn folds(
        &self,
        blocks: &[Block<'a>],
        kept: &HashSet<&'a str>,
    ) -> HashMap<&'a str, Fold<'a>> {
        let say = self.source.say;
        let (turns, runless) = turns(blocks);
        let mut folds = HashMap::new();
        for turn in &turns {
            let latest = self
                .latest
                .as_ref()
                .filter(|run| turn.key == Key::Run(&run.id));
            let stopped = turn.of(blocks).any(|(_, block)| block.is(Act::Interrupt));
            if self.owns(turn.key, runless)
                || (stopped && (self.latest.is_none() || latest.is_some()))
                || turn.streaming(blocks)
            {
                continue;
            }
            let terminal = turn.of(blocks).rfind(|(_, block)| block.terminal());
            let end = terminal.map_or(turn.blocks.len(), |(at, _)| at);
            let compaction = turn
                .of(blocks)
                .rfind(|(_, block)| block.is(Act::Compaction))
                .map(|(at, _)| at);
            let hidden: HashSet<usize> = turn
                .of(blocks)
                .filter(|(at, block)| {
                    let trailing = !block.steps().is_empty()
                        && block
                            .steps()
                            .iter()
                            .all(|step| step.activity.kind != Act::Subagent && step.settled());
                    terminal.is_none_or(|(last, _)| last != *at)
                        && (*at <= end || trailing || block.is(Act::Compaction))
                        && !(block.reply() && kept.contains(block.id))
                        && Some(*at) != compaction
                        && !block.stays_out()
                })
                .map(|(at, _)| at)
                .collect();
            let hides = |from: usize, to: usize| {
                turn.of(blocks).any(|(at, block)| {
                    (from..to).contains(&at) && hidden.contains(&at) && !block.is(Act::Compaction)
                })
            };
            if !hides(0, turn.blocks.len()) {
                continue;
            }
            let ran = latest.and_then(|run| Some(run.completed_ms? - run.started_ms?));
            let first = turn.of(blocks).next().and_then(|(_, block)| block.created);
            let last = turn
                .of(blocks)
                .next_back()
                .and_then(|(_, block)| block.ended)
                .max(terminal.and_then(|(_, block)| block.ended));
            let elapsed = ran
                .or_else(|| Some(last? - turn.start.or(first)?))
                .filter(|ms| *ms >= 0)
                .map(duration);
            let interrupted = stopped
                || latest
                    .is_some_and(|run| matches!(run.status.as_str(), "interrupted" | "cancelled"));
            let label = match (elapsed, interrupted) {
                (Some(ran), true) => {
                    say("You stopped after {duration}").replace("{duration}", &ran)
                }
                (None, true) => say("You stopped this response"),
                (Some(ran), false) => say("Worked for {duration}").replace("{duration}", &ran),
                (None, false) => say("Worked"),
            };
            let mut segments = vec![(0, turn.key.text(), label)];
            for (at, (start, steer)) in turn.steers.iter().enumerate() {
                let Some(steer) = blocks.get(*steer) else {
                    continue;
                };
                let next = turn
                    .steers
                    .get(at + 1)
                    .map_or(usize::MAX, |(next, _)| *next);
                let ended = turn
                    .of(blocks)
                    .filter(|(at, _)| (*start..next).contains(at))
                    .filter_map(|(_, block)| block.ended)
                    .max();
                let elapsed = ended
                    .or(steer.created)
                    .and_then(|ended| Some(ended - steer.created?))
                    .filter(|ms| *ms >= 0);
                segments.push((
                    *start,
                    format!("{}:steer:{}", turn.key.text(), steer.id),
                    match elapsed {
                        Some(ms) => {
                            say("Continued for {duration}").replace("{duration}", &duration(ms))
                        }
                        None => say("Continued"),
                    },
                ));
            }
            let ends: Vec<usize> = segments
                .iter()
                .skip(1)
                .map(|(start, ..)| *start)
                .chain([turn.blocks.len()])
                .collect();
            for ((start, key, label), end) in segments.into_iter().zip(ends) {
                if !hides(start, end) {
                    continue;
                }
                let ids: Vec<&str> = turn
                    .of(blocks)
                    .filter(|(at, _)| (start..end).contains(at) && hidden.contains(at))
                    .map(|(_, block)| block.id)
                    .collect();
                if let Some(first) = ids.first() {
                    folds.insert(
                        *first,
                        Fold {
                            key,
                            label,
                            hidden: ids,
                        },
                    );
                }
            }
        }
        folds
    }

    /// The answers that stay on screen when only answers are shown.
    pub fn answers(&self, blocks: &[Block<'a>], kept: &HashSet<&'a str>) -> HashSet<&'a str> {
        let mut said = Vec::new();
        let mut last: HashMap<(Option<&str>, usize), &str> = HashMap::new();
        let mut asked = 0;
        let mut from = if self.working { 0 } else { blocks.len() };
        for (index, block) in blocks.iter().enumerate() {
            if self.working && block.asks() {
                from = index + 1;
            }
            match &block.body {
                Body::User => {
                    asked += 1;
                    said.push(if block.steer() {
                        Said::Steer
                    } else {
                        Said::Tool("")
                    });
                }
                Body::Work(steps)
                    if steps
                        .iter()
                        .all(|step| step.activity.kind == Act::Reasoning) => {}
                Body::Work(_) => said.push(Said::Tool("")),
                _ => said.extend(block.said()),
            }
            if block.terminal() {
                let turn = if block.run.is_some() { 0 } else { asked };
                last.insert((block.run, turn), block.id);
            }
        }
        let last: HashSet<&str> = last.into_values().collect();
        let steered = replies::steered(&said);
        blocks
            .iter()
            .enumerate()
            .filter(|(index, block)| {
                block.reply()
                    && (block.has(|extras| extras.final_answer)
                        || steered.contains(block.id)
                        || ((last.contains(block.id) || kept.contains(block.id))
                            && *index < from
                            && (self.active.is_none() || block.run != self.active.as_deref())))
            })
            .map(|(_, block)| block.id)
            .collect()
    }

    /// The answer being written, for when only answers are shown.
    pub fn preview(blocks: &[Block<'a>]) -> String {
        for block in blocks.iter().rev() {
            if block.asks() {
                break;
            }
            let text = match &block.body {
                Body::Reply => Some(&*block.entry.text),
                Body::Work(steps) => steps
                    .iter()
                    .rev()
                    .find(|step| {
                        step.activity.kind == Act::Reasoning && !step.activity.body.text.is_empty()
                    })
                    .map(|step| step.activity.body.text.as_str()),
                _ => None,
            };
            if let Some(text) = text
                .map(crate::net::activity::thought)
                .filter(|t| !t.is_empty())
            {
                return text;
            }
        }
        String::new()
    }

    /// The subagents still at work after the last thing the run did itself.
    pub fn waiting(&self, blocks: &[Block<'a>]) -> usize {
        let mut count = 0;
        for block in blocks.iter().rev() {
            if self.active.is_none() || block.run != self.active.as_deref() {
                break;
            }
            if block.reply() && !block.streaming() {
                continue;
            }
            let steps = block.steps();
            if steps.is_empty() || steps.iter().any(|s| s.activity.kind != Act::Subagent) {
                break;
            }
            count += steps.iter().filter(|step| step.running).count();
        }
        count
    }
}
