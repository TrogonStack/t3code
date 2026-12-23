//! The lines across the feed: where a session, a model or a machine changed, and where the
//! context was compacted.

use super::{
    COMPACT, Row, Shown, Source, line,
    turns::{Block, Step},
};
use crate::{
    catalog::{self, Handoff},
    net::{
        activity::Stage,
        transcript::{Extras, Idle},
    },
};

#[derive(Clone, PartialEq, Debug)]
pub enum Mark {
    Fresh,
    Switch(String),
    /// The environment that the thread left, when it is known.
    Moved(Option<String>),
    Compaction {
        label: String,
        active: bool,
        failed: bool,
    },
    Handoff {
        ends: Option<Handoff>,
        failed: bool,
    },
}

fn shown(id: String, mark: Mark) -> Shown {
    let text = match &mark {
        Mark::Switch(label) | Mark::Compaction { label, .. } => label.as_str(),
        _ => "",
    };
    Shown {
        entry: line(&id, text),
        row: Row::Mark(mark),
        continues: false,
    }
}

pub fn compacts(block: &Block) -> bool {
    block.user()
        && block.entry.text.trim().eq_ignore_ascii_case(COMPACT)
        && block.extras.is_none_or(|x| x.files.is_empty())
}

fn compacting(idle: Option<Idle>, say: &dyn Fn(&'static str) -> String) -> String {
    say(match idle {
        None => "Compacting context",
        Some(Idle::BeforeCacheExpires) => "Compacting before the cache expires…",
        Some(Idle::OnReturn) => "Compacting…",
    })
}

/// The lines above a message of the user, and the one that takes the message's place.
pub fn around(source: &Source, block: &Block, active: bool, rows: &mut Vec<Shown>) -> bool {
    let Some(extras) = block.extras else {
        return false;
    };
    if extras.fresh {
        rows.push(shown(format!("fresh:{}", block.id), Mark::Fresh));
    }
    let compacts = compacts(block);
    if !compacts
        && let Some(label) = extras
            .switch
            .as_deref()
            .and_then(|(from, to)| catalog::switched(source.providers, from, to))
    {
        rows.push(shown(format!("switch:{}", block.id), Mark::Switch(label)));
    }
    if let Some(from) = &extras.moved {
        rows.push(shown(block.id.to_owned(), Mark::Moved(from.clone())));
        return true;
    }
    if compacts {
        let label = if active {
            compacting(extras.idle, source.say)
        } else {
            (source.say)("Context compaction")
        };
        rows.push(shown(
            block.id.to_owned(),
            Mark::Compaction {
                label,
                active,
                failed: false,
            },
        ));
    }
    compacts
}

pub fn compaction(source: &Source, step: &Step, current: bool, idle: Option<Idle>) -> Shown {
    let activity = step.activity;
    let active = current && activity.running();
    let failed = activity.stage == Stage::Failed;
    let label = match activity.stage {
        Stage::Failed if !activity.body.text.trim().is_empty() => {
            format!("{} · {}", activity.label, activity.body.text.trim())
        }
        Stage::Done if let Some(idle) = idle => {
            let title = (source.say)(match idle {
                Idle::BeforeCacheExpires => "Auto-compacted before cache expiry",
                Idle::OnReturn => "Context compacted before sending",
            });
            match activity.label.strip_prefix("Context compacted") {
                Some(tokens) => title + tokens,
                None => title,
            }
        }
        _ if active => compacting(idle, source.say),
        _ => activity.label.clone(),
    };
    shown(
        step.id.to_owned(),
        Mark::Compaction {
            label,
            active,
            failed,
        },
    )
}

pub fn handoff(source: &Source, step: &Step, extras: Option<&Extras>) -> Shown {
    let run = extras
        .and_then(|x| x.run.as_ref())
        .and_then(|run| source.runs.get(run));
    shown(
        step.id.to_owned(),
        Mark::Handoff {
            ends: extras
                .and_then(|x| x.handoff.as_deref())
                .map(|ends| ends.resolve(run, source.runs.values())),
            failed: step.activity.stage == Stage::Failed,
        },
    )
}
