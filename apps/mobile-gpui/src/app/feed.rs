//! Turns a thread's items into the rows of the feed, with the rules of
//! `packages/client-runtime/src/work-log/threadFeed.ts`.

mod marks;
mod replies;
pub mod setup;
mod summary;
mod turns;

use super::appearance::Tools;
use crate::{
    environment_settings::Provider,
    net::{
        activity::{Activity, Kind as Act, Logo, Stage, thought},
        mcp_app::Reference,
        subagents::Subagent,
        transcript::{Extras, Run},
    },
    thread::{Entry, Kind},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use turns::{Block, Body, Feed, Step, blocks, retained, turns};

pub use marks::Mark;
pub(super) use summary::join as join_names;
pub use turns::duration;

pub const LIVE: &str = "live-activity-row";
const COMPACT: &str = "/compact";

pub struct Source<'a> {
    pub entries: &'a [Entry],
    pub extras: &'a HashMap<String, Extras>,
    pub runs: &'a HashMap<String, Run>,
    pub agents: &'a HashMap<String, Subagent>,
    pub providers: &'a [Provider],
    pub tools: Tools,
    pub open: &'a HashSet<String>,
    /// When the work under way started, or None when nothing runs.
    pub since: Option<i64>,
    pub say: &'a dyn Fn(&'static str) -> String,
    pub count: &'a dyn Fn(&'static str, i64) -> String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub id: String,
    pub activity: Arc<Activity>,
    pub running: bool,
    pub created: Option<i64>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Row {
    /// `joined` when another message of the user follows right below.
    User {
        joined: bool,
    },
    Reply {
        footer: bool,
    },
    Sent,
    Render,
    App(std::sync::Arc<Reference>),
    Fold {
        key: String,
        label: String,
        since: Option<i64>,
        open: bool,
    },
    Group {
        key: String,
        symbol: &'static str,
        logo: Option<Logo>,
        label: String,
        shimmer: bool,
        failed: bool,
        open: bool,
        thought: String,
    },
    Details(Vec<Item>),
    Step {
        item: Item,
        label: String,
        shimmer: bool,
    },
    /// The pictures that the work above looked at, and whether each is still being read.
    Images(Vec<(String, bool)>),
    Mark(Mark),
    Setup(setup::Look),
    Agents(Vec<Item>),
    Question(Item),
    Notice(Item),
    Plan(Item),
    Thinking(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Shown {
    pub entry: Entry,
    pub row: Row,
    /// The next row belongs to the same work log, so no space goes between them.
    pub continues: bool,
}

fn line(id: &str, text: &str) -> Entry {
    Entry {
        id: id.to_owned(),
        kind: Kind::Work,
        text: text.into(),
    }
}

/// The turn under way or the last one that ran, by its place in the thread.
pub fn latest(runs: &HashMap<String, Run>) -> Option<&Run> {
    runs.values()
        .filter(|run| !run.waiting)
        .max_by_key(|run| run.ordinal)
}

pub fn present(source: &Source) -> Vec<Shown> {
    let zen = source.tools == Tools::Zen;
    let all = blocks(source);
    let working = source.since.is_some();
    let latest = latest(source.runs).cloned().or_else(|| {
        let run = all.last().and_then(|block| block.run).filter(|_| working)?;
        Some(Run {
            id: run.to_owned(),
            status: "running".into(),
            ..Default::default()
        })
    });
    let active = latest
        .as_ref()
        .filter(|run| run.unsettled())
        .map(|run| run.id.clone());
    let failed = all
        .iter()
        .filter(|block| {
            block.steps().iter().any(|step| {
                step.activity.kind == Act::Error && step.activity.stage == Stage::Failed
            })
        })
        .filter_map(|block| block.run)
        .chain(
            source
                .runs
                .iter()
                .filter(|(id, run)| {
                    run.status == "failed" && latest.as_ref().is_some_and(|last| last.id == **id)
                })
                .map(|(id, _)| id.as_str()),
        )
        .collect();
    let feed = Feed {
        source,
        working: working && latest.as_ref().is_none_or(|run| run.status != "preparing"),
        latest,
        active,
        failed,
    };
    let (groups, _) = turns(&all);
    let mut kept = retained(&all, &groups);
    let answers = zen.then(|| feed.answers(&all, &kept));
    let trailing = feed.trailing(&all);
    let compacting: HashSet<&str> = all
        .iter()
        .filter(|block| block.is(Act::Compaction))
        .filter_map(|block| block.run)
        .collect();
    let commanded: HashSet<&str> = all
        .iter()
        .filter(|block| marks::compacts(block))
        .filter_map(|block| block.run)
        .collect();
    let idle: HashMap<&str, _> = all
        .iter()
        .filter(|block| marks::compacts(block))
        .filter_map(|block| Some((block.run?, block.extras?.idle?)))
        .collect();

    let waiting = feed.waiting(&all);
    let preview = if zen {
        Feed::preview(&all)
    } else {
        String::new()
    };
    let mut shown: Vec<Block> = Vec::with_capacity(all.len());
    for block in all {
        match block.body {
            Body::Work(mut steps) => {
                // Compacting on request interrupts the turn that it runs in.
                let compacted = block
                    .run
                    .is_some_and(|run| commanded.contains(run) && compacting.contains(run));
                steps.retain(|step| {
                    visible(step.activity, source.tools)
                        && !(compacted && step.activity.kind == Act::Interrupt)
                });
                if steps.is_empty() {
                    continue;
                }
                shown.push(Block {
                    body: Body::Work(steps),
                    ..block
                });
            }
            Body::Reply
                if answers
                    .as_ref()
                    .is_some_and(|kept| !kept.contains(block.id)) => {}
            _ => shown.push(block),
        }
    }
    let last = shown.len().saturating_sub(1);
    let mut blocks: Vec<Block> = Vec::with_capacity(shown.len());
    for (index, block) in shown.into_iter().enumerate() {
        let Body::Work(mut steps) = block.body else {
            blocks.push(block);
            continue;
        };
        let end = steps.len();
        for (at, step) in steps.iter_mut().enumerate() {
            if step.activity.kind == Act::Reasoning && (index < last || at + 1 < end) {
                step.running = false;
            }
        }
        if !trailing.contains(block.id) {
            blocks.push(Block {
                body: Body::Work(steps),
                ..block
            });
            continue;
        }
        let mut parts: Vec<Vec<Step>> = Vec::new();
        for step in steps {
            match parts.last_mut() {
                Some(part) if step.settled() && part.first().is_some_and(Step::settled) => {
                    part.push(step);
                }
                _ => parts.push(vec![step]),
            }
        }
        for steps in parts {
            let Some(first) = steps.first() else { continue };
            blocks.push(Block {
                id: first.id,
                created: first.created,
                ended: first.created,
                body: Body::Work(steps),
                ..block
            });
        }
    }

    kept.extend(
        blocks
            .iter()
            .filter(|block| block.reply() && block.extras.is_some_and(|x| x.final_answer))
            .map(|block| block.id),
    );
    let folds = if zen {
        HashMap::new()
    } else {
        feed.folds(&blocks, &kept)
    };
    let hidden: HashSet<&str> = folds
        .values()
        .filter(|fold| !source.open.contains(&fold.key))
        .flat_map(|fold| fold.hidden.iter().copied())
        .collect();

    let prompt = blocks
        .iter()
        .rposition(|block| block.user() && block.run.is_none())
        .filter(|_| feed.active.is_none());
    let live = match (&feed.active, prompt.and_then(|at| blocks.get(at))) {
        (Some(run), _) => Some(run.clone()),
        (None, Some(prompt)) => Some(format!("runless:{}", prompt.id)),
        _ => None,
    }
    .filter(|run| !zen && feed.working && !commanded.contains(run.as_str()));
    let mut live = live.map(|key| Shown {
        entry: line(&format!("run-fold:{key}"), ""),
        row: Row::Fold {
            key,
            label: String::new(),
            since: source.since,
            open: true,
        },
        continues: false,
    });
    let mut ready = feed.active.is_some()
        && !blocks
            .iter()
            .any(|block| block.user() && block.run == feed.active.as_deref());
    let mut rows = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if live.is_some() && block.run == feed.active.as_deref() {
            if block.user() {
                ready = feed.active.is_some() || prompt == Some(index);
            } else if ready && !block.stays_out() && !block.is(Act::Compaction) {
                rows.extend(live.take());
            }
        }
        if let Some(fold) = folds.get(block.id) {
            rows.push(Shown {
                entry: line(&format!("run-fold:{}", fold.key), &fold.label),
                row: Row::Fold {
                    key: fold.key.clone(),
                    label: fold.label.clone(),
                    since: None,
                    open: source.open.contains(&fold.key),
                },
                continues: false,
            });
        }
        if hidden.contains(block.id)
            || (marks::compacts(block) && block.run.is_some_and(|run| compacting.contains(run)))
        {
            continue;
        }
        let row = match block.body {
            Body::User => {
                let active = feed.active.is_some() && block.run == feed.active.as_deref();
                if marks::around(source, block, active, &mut rows) {
                    continue;
                }
                Row::User {
                    joined: blocks.get(index + 1).is_some_and(Block::user),
                }
            }
            Body::Reply => Row::Reply { footer: false },
            Body::Sent => Row::Sent,
            Body::Render => Row::Render,
            Body::App(app) => {
                rows.push(Shown {
                    entry: line(&app.id, ""),
                    row: Row::App(app.clone()),
                    continues: false,
                });
                continue;
            }
            Body::Work(ref steps) => {
                if let Some(step) = steps.first() {
                    let mark = match step.activity.kind {
                        Act::Compaction => {
                            let active =
                                feed.active.is_some() && block.run == feed.active.as_deref();
                            let idle = block.run.and_then(|run| idle.get(run)).copied();
                            Some(marks::compaction(source, step, active, idle))
                        }
                        Act::Handoff => Some(marks::handoff(source, step, block.extras)),
                        _ => None,
                    };
                    if let Some(mark) = mark {
                        rows.push(mark);
                        continue;
                    }
                }
                let tail = feed.current(block.run) && index + 1 == blocks.len();
                feed.work(block, tail, &mut rows);
                continue;
            }
        };
        rows.push(Shown {
            entry: block.entry.clone(),
            row,
            continues: false,
        });
    }
    rows.extend(live);

    let streaming = |row: &Shown| {
        matches!(row.row, Row::Reply { .. })
            && source
                .extras
                .get(&row.entry.id)
                .is_some_and(|x| x.streaming)
    };
    if feed.working
        && !rows.last().is_some_and(streaming)
        && !feed
            .active
            .as_deref()
            .is_some_and(|run| commanded.contains(run))
        && !rows.iter().any(|row| {
            row.entry.id == LIVE
                || matches!(row.row, Row::Mark(Mark::Compaction { active: true, .. }))
        })
    {
        let label = match waiting {
            0 if !preview.is_empty() => preview,
            0 => (source.say)("Thinking"),
            1 => (source.say)("Waiting on a subagent"),
            n => (source.count)("Waiting on {count} subagents", n as i64),
        };
        rows.push(Shown {
            entry: line(LIVE, &label),
            row: Row::Thinking(label),
            continues: false,
        });
    }

    let mut answered = HashSet::new();
    let mut next = false;
    for shown in rows.iter_mut().rev() {
        let work = matches!(
            shown.row,
            Row::Group { .. }
                | Row::Details(_)
                | Row::Step { .. }
                | Row::Question(_)
                | Row::Thinking(_)
        );
        shown.continues |= work && next;
        next = work;
        if let Row::Reply { footer } = &mut shown.row
            && let Some(extras) = source.extras.get(&shown.entry.id)
            && let Some(run) = extras.run.as_deref()
            && answered.insert(run)
        {
            *footer = !extras.streaming && feed.active.as_deref() != Some(run);
        }
    }
    rows
}

fn visible(activity: &Activity, tools: Tools) -> bool {
    let tool = matches!(
        activity.kind,
        Act::Command | Act::FileChange | Act::FileSearch | Act::WebSearch | Act::Tool
    );
    match tools {
        Tools::All => true,
        Tools::Hidden => !tool,
        Tools::Failed => !tool || activity.failed || activity.stage != Stage::Done,
        Tools::Zen => {
            activity.alone() || (activity.kind == Act::Error && activity.stage != Stage::Done)
        }
    }
}

impl<'a> Feed<'a, '_> {
    /// Work after the answer of a finished turn, which folds step by step.
    fn trailing(&self, blocks: &[Block<'a>]) -> HashSet<&'a str> {
        let (turns, runless) = turns(blocks);
        let mut ids = HashSet::new();
        for turn in &turns {
            if self.owns(turn.key, runless) || turn.streaming(blocks) {
                continue;
            }
            let Some((end, _)) = turn.of(blocks).rfind(|(_, block)| block.terminal()) else {
                continue;
            };
            ids.extend(
                turn.of(blocks)
                    .filter(|(at, block)| {
                        *at > end
                            && block
                                .steps()
                                .first()
                                .is_some_and(|step| step.activity.kind != Act::Subagent)
                    })
                    .map(|(_, block)| block.id),
            );
        }
        ids
    }

    /// The row stays as it was when the agent started, so its state comes from the agent itself.
    fn agent(&self, step: &Step) -> Item {
        let mut item = step.item();
        let live = item
            .activity
            .agent
            .as_ref()
            .and_then(|id| self.source.agents.get(id));
        if let Some(live) = live {
            let (activity, created) = live.follow(&item.activity, item.created);
            item.activity = Arc::new(activity);
            item.created = created;
        }
        item
    }

    fn work(&self, block: &Block<'a>, tail: bool, rows: &mut Vec<Shown>) {
        let steps = block.steps();
        let Some(first) = steps.first() else { return };
        let alone = match first.activity.kind {
            Act::Subagent => Some(Row::Agents(
                steps.iter().map(|step| self.agent(step)).collect(),
            )),
            _ if !first.activity.answers.is_empty() => Some(Row::Question(first.item())),
            _ => None,
        };
        if let Some(row) = alone {
            rows.push(Shown {
                entry: line(first.id, &first.activity.label),
                row,
                continues: false,
            });
            return;
        }
        let left = block
            .run
            .is_some_and(|run| Some(run) != self.active.as_deref() && self.failed.contains(run));
        let mut group: Vec<Step<'a>> = Vec::new();
        let mut key = "";
        let mut anchor = None;
        for step in steps {
            let activity = step.activity;
            let id = *anchor.get_or_insert(step.id);
            if activity.prominent {
                anchor = None;
            }
            // Work that never finished is not shown once its turn is over.
            let lost = step.running && activity.tool_like() && !activity.failed;
            if !activity.prominent && lost && !left && !self.current(block.run) {
                continue;
            }
            if activity.prominent || activity.kind == Act::Notification {
                self.flush(block, &std::mem::take(&mut group), key, false, rows);
                rows.push(Shown {
                    entry: line(step.id, &activity.label),
                    row: if activity.plan.is_some() {
                        Row::Plan(step.item())
                    } else {
                        Row::Notice(step.item())
                    },
                    continues: false,
                });
                continue;
            }
            if group.is_empty() {
                key = id;
            }
            group.push(*step);
        }
        self.flush(block, &group, key, tail, rows);
    }

    fn flush(
        &self,
        block: &Block<'a>,
        steps: &[Step<'a>],
        anchor: &str,
        tail: bool,
        rows: &mut Vec<Shown>,
    ) {
        self.group(block, steps, anchor, tail, rows);
        let mut images: Vec<(String, bool)> = Vec::new();
        for step in steps.iter().filter(|step| !step.activity.failed) {
            let Some(path) = &step.activity.image else {
                continue;
            };
            match images.iter_mut().find(|(known, _)| known == path) {
                Some((_, pending)) => *pending &= step.running,
                None => images.push((path.clone(), step.running)),
            }
        }
        if !images.is_empty() {
            rows.push(Shown {
                entry: line(&format!("viewed-images:{anchor}"), ""),
                row: Row::Images(images),
                continues: false,
            });
        }
    }

    fn group(
        &self,
        block: &Block<'a>,
        steps: &[Step<'a>],
        anchor: &str,
        tail: bool,
        rows: &mut Vec<Shown>,
    ) {
        let say = self.source.say;
        let key = format!("work-group:{anchor}");
        let open = self.source.open.contains(&key);
        let running = steps
            .iter()
            .rfind(|step| step.running && self.current(block.run));
        let Some(latest) = running.or(steps.last()) else {
            return;
        };
        let live = tail || running.is_some();
        let shimmer = tail
            && (running.is_some()
                || (latest.activity.stage == Stage::Done && !latest.activity.failed)
                || (latest.activity.kind == Act::Reasoning && !latest.running));
        let thinks = |step: &Step| step.activity.kind == Act::Reasoning;
        let thought = if live && !open {
            steps
                .iter()
                .rfind(|step| thinks(step) && !step.activity.body.text.is_empty())
                .map(|step| thought(&step.activity.body.text))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let label = match steps {
            _ if live => {
                if (open || !thought.is_empty()) && thinks(latest) {
                    say(if latest.running {
                        "Thinking"
                    } else {
                        "Thought"
                    })
                } else {
                    latest.activity.live.clone()
                }
            }
            [only] if thinks(only) && open => say("Thought"),
            [only] if only.activity.tool_like() && only.activity.action != "edit" => {
                only.activity.solo.clone()
            }
            [only] if !only.activity.tool_like() => only.activity.label.clone(),
            _ => summary::label(steps, say, self.source.count),
        };
        let id = match (shimmer, live) {
            (true, _) => LIVE.to_owned(),
            (_, true) => format!("work-live:{key}"),
            _ => format!("work-toggle:{key}"),
        };
        if let [only] = steps
            && !thinks(only)
        {
            rows.push(Shown {
                entry: line(&id, &label),
                row: Row::Step {
                    item: only.item(),
                    label,
                    shimmer,
                },
                // Thinking or a growing group takes this row's place without a jump.
                continues: true,
            });
            return;
        }
        rows.push(Shown {
            entry: line(&id, &label),
            row: Row::Group {
                key: key.clone(),
                logo: summary::logo(steps, latest),
                symbol: if live && latest.activity.call.is_some() {
                    latest.activity.symbol
                } else if live {
                    summary::symbol(std::slice::from_ref(latest))
                } else {
                    summary::symbol(steps)
                },
                label,
                shimmer,
                failed: steps
                    .iter()
                    .rfind(|step| step.activity.tool_like())
                    .is_some_and(|step| step.activity.failed),
                open,
                thought,
            },
            continues: false,
        });
        if open {
            rows.push(Shown {
                entry: line(&format!("work-details:{key}"), ""),
                row: Row::Details(steps.iter().map(Step::item).collect()),
                continues: false,
            });
        }
    }
}

#[cfg(test)]
mod tests;
