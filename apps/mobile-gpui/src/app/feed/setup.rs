//! How a thread's worktree is being prepared and where the conversation shows it, with the rules
//! of `packages/client-runtime/src/worktreeSetup.ts`.

use super::{Row, Shown, latest, line};
use crate::{
    net::transcript::{Extras, Run},
    shell_model::timestamp_ms,
    thread::{Entry, Kind},
};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

pub const ROW: &str = "worktree-setup";
const STAGES: [&str; 4] = ["fetch", "checkout", "submodules", "setup-script"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Pending,
    Running,
    Done,
    Skipped,
    Warning,
    Failed,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Stage {
    pub id: String,
    pub status: Status,
    pub started: Option<i64>,
    pub ended: Option<i64>,
    pub percent: Option<i64>,
    pub detail: Option<String>,
    pub tail: Vec<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Snapshot {
    pub phase: Phase,
    pub started: Option<i64>,
    pub ended: Option<i64>,
    pub script: Option<String>,
    pub stages: Vec<Stage>,
    pub error: Option<String>,
    sequence: i64,
    attempt: Option<String>,
}

impl Stage {
    fn read(stage: &Value) -> Option<Self> {
        let time = |key: &str| stage[key].as_str().and_then(timestamp_ms);
        Some(Self {
            id: stage["id"].as_str()?.into(),
            status: match stage["status"].as_str()? {
                "pending" => Status::Pending,
                "running" => Status::Running,
                "done" => Status::Done,
                "skipped" => Status::Skipped,
                "warning" => Status::Warning,
                "failed" => Status::Failed,
                _ => return None,
            },
            started: time("startedAt"),
            ended: time("endedAt"),
            percent: stage["percent"].as_i64(),
            detail: stage["detail"].as_str().map(str::to_owned),
            tail: stage["tail"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        })
    }
}

impl Snapshot {
    pub fn read(value: &Value, thread: &str) -> Option<Self> {
        if value["threadId"] != thread {
            return None;
        }
        let time = |key: &str| value[key].as_str().and_then(timestamp_ms);
        let text = |value: &Value| value.as_str().map(str::to_owned);
        Some(Self {
            phase: match value["phase"].as_str()? {
                "running" => Phase::Running,
                "done" => Phase::Done,
                "failed" => Phase::Failed,
                "cancelled" => Phase::Cancelled,
                _ => return None,
            },
            started: time("startedAt"),
            ended: time("endedAt"),
            script: text(&value["setupScript"]["name"]),
            stages: value["stages"]
                .as_array()?
                .iter()
                .filter_map(Stage::read)
                .collect(),
            error: text(&value["error"]).filter(|error| !error.is_empty()),
            sequence: value["sequence"].as_i64().unwrap_or_default(),
            attempt: text(&value["attemptId"]),
        })
    }

    pub fn running(&self) -> bool {
        self.phase == Phase::Running
    }

    /// The stages that prepare the worktree. The last one only starts the agent.
    pub fn steps(&self) -> impl Iterator<Item = &Stage> {
        self.stages.iter().filter(|stage| stage.id != "agent")
    }

    pub fn stage_failed(&self) -> bool {
        self.stages
            .iter()
            .any(|stage| stage.status == Status::Failed)
    }

    fn agent_started(&self) -> bool {
        self.stages
            .iter()
            .any(|stage| stage.id == "agent" && stage.status == Status::Done)
    }

    fn went_wrong(&self) -> bool {
        match self.phase {
            Phase::Failed | Phase::Cancelled => true,
            Phase::Done => self
                .stages
                .iter()
                .any(|stage| stage.id == "setup-script" && stage.status == Status::Failed),
            Phase::Running => false,
        }
    }
}

/// What to show until the server says how far the setup is.
pub fn preparing() -> Vec<Stage> {
    STAGES
        .map(|id| Stage {
            id: id.into(),
            status: Status::Pending,
            started: None,
            ended: None,
            percent: None,
            detail: None,
            tail: vec![],
        })
        .into()
}

/// The newest state of the setup, kept after the server stops telling about it.
#[derive(Clone, Default, Debug)]
pub struct Held {
    pub snapshot: Option<Arc<Snapshot>>,
    released: bool,
}

impl Held {
    pub fn receive(&mut self, latest: Option<Snapshot>) {
        let Some(latest) = latest else {
            self.released = true;
            self.snapshot.take_if(|held| held.running());
            return;
        };
        let stale = !self.released
            && self.snapshot.as_ref().is_some_and(|held| {
                held.attempt == latest.attempt && held.sequence > latest.sequence
            });
        if !stale {
            *self = Self {
                snapshot: Some(Arc::new(latest)),
                released: false,
            };
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Look {
    /// The server has not told about the setup yet.
    Preparing,
    Card(Arc<Snapshot>),
    Summary(Arc<Snapshot>),
}

pub struct Setup<'a> {
    pub held: Option<&'a Arc<Snapshot>>,
    pub entries: &'a [Entry],
    pub runs: &'a HashMap<String, Run>,
    pub extras: &'a HashMap<String, Extras>,
}

impl Setup<'_> {
    fn turn_started(&self) -> bool {
        latest(self.runs).is_some_and(|run| run.started)
    }

    /// When the messages of the user were sent, with the ones that no turn has shown yet.
    fn sent(&self) -> Vec<Option<i64>> {
        let shown: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| entry.kind == Kind::User)
            .filter_map(|entry| self.extras.get(&entry.id))
            .collect();
        let queued = self.runs.values().filter(|run| {
            let known = |x: &&Extras| x.message.as_deref() == Some(&run.message);
            run.status == "queued" && !shown.iter().any(known)
        });
        let queued = queued.map(|run| run.requested_ms);
        shown.iter().map(|x| x.created_ms).chain(queued).collect()
    }

    /// The setup, unless the conversation has moved on from it.
    pub fn visible(&self) -> Option<&Arc<Snapshot>> {
        let held = self.held?;
        if held.running() {
            return Some(held);
        }
        let sent = self.sent();
        let last = sent.iter().copied().flatten().max();
        if sent.len() > 1
            && held
                .ended
                .is_none_or(|ended| last.is_some_and(|at| ended <= at))
        {
            return None;
        }
        let settled = held.phase == Phase::Done
            && self.runs.values().any(|run| run.started)
            && !held.stage_failed();
        (!settled).then_some(held)
    }

    /// Whether the agent still waits for its workspace.
    pub fn holds_turn(&self) -> bool {
        match self.visible() {
            Some(setup) => setup.running() && !setup.agent_started(),
            None => self.preparing(),
        }
    }

    fn preparing(&self) -> bool {
        self.runs.values().any(|run| run.status == "preparing")
    }

    /// Adds the setup below the message it was started for. Returns the row of the turn that
    /// tells about it instead while the agent already works.
    pub fn place(&self, rows: &mut Vec<Shown>) -> Option<String> {
        let snapshot = self.visible();
        if snapshot.is_none() && !self.preparing() {
            return None;
        }
        let handed_off =
            snapshot.filter(|snapshot| self.turn_started() && snapshot.agent_started());
        let anchor = self.anchor(handed_off, rows);
        let chip = handed_off
            .filter(|snapshot| snapshot.running())
            .and_then(|_| {
                let after = anchor.map_or(0, |at| at + 1);
                rows.iter()
                    .skip(after)
                    .find(|shown| matches!(shown.row, Row::Fold { since: Some(_), .. }))
            })
            .map(|shown| shown.entry.id.clone());
        let look = match (snapshot, handed_off) {
            (None, _) => Some(Look::Preparing),
            (Some(snapshot), None) => Some(Look::Card(snapshot.clone())),
            (_, Some(snapshot)) if snapshot.running() => {
                chip.is_none().then(|| Look::Card(snapshot.clone()))
            }
            (_, Some(snapshot)) => snapshot
                .went_wrong()
                .then(|| Look::Summary(snapshot.clone())),
        };
        if let Some(look) = look {
            let at = anchor.map_or(0, |at| at + 1);
            rows.insert(
                at.min(rows.len()),
                Shown {
                    entry: line(ROW, ""),
                    row: Row::Setup(look),
                    continues: false,
                },
            );
        }
        chip
    }

    /// The row that the setup goes below, or None for the top of the conversation.
    fn anchor(&self, handed_off: Option<&Arc<Snapshot>>, rows: &[Shown]) -> Option<usize> {
        let users: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, shown)| matches!(shown.row, Row::User { .. }))
            .map(|(at, shown)| {
                let sent = self.extras.get(&shown.entry.id).and_then(|x| x.created_ms);
                (at, sent)
            })
            .collect();
        let late = handed_off
            .and_then(|snapshot| snapshot.ended)
            .and_then(|ended| {
                let late = |(_, sent): &(usize, Option<i64>)| sent.is_some_and(|at| ended > at);
                users.iter().rposition(late)
            })
            .filter(|late| *late > 0);
        match late {
            Some(late) => users
                .get(late + 1)
                .map_or(rows.len(), |(at, _)| *at)
                .checked_sub(1),
            None => users.first().map(|(at, _)| *at),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const START: i64 = 1_773_500_000_000;

    fn at(second: i64) -> String {
        format!("2026-03-14T15:00:{second:02}Z")
    }

    fn snapshot(phase: &str, agent: &str, script: &str, ended: Option<i64>) -> Value {
        json!({"threadId":"t","phase":phase,"startedAt":at(1),"endedAt":ended.map(at),"sequence":4,
            "attemptId":"a","setupScript":{"name":"Install"},"stages":[
            {"id":"checkout","status":"done","startedAt":at(1),"endedAt":at(2),"tail":[]},
            {"id":"setup-script","status":script,"startedAt":at(2),"tail":["ok"]},
            {"id":"agent","status":agent,"tail":[]}]})
    }

    struct Case {
        held: Held,
        runs: HashMap<String, Run>,
        extras: HashMap<String, Extras>,
    }

    impl Case {
        /// One turn per message, where the last one may not have started.
        fn new(value: Value, messages: &[i64], started: bool) -> Self {
            let mut held = Held::default();
            held.receive(Snapshot::read(&value, "t"));
            let runs = messages.iter().enumerate().map(|(index, _)| {
                let run = Run {
                    id: format!("r{index}"),
                    ordinal: index as i64,
                    status: if started { "running" } else { "preparing" }.into(),
                    started,
                    ..Default::default()
                };
                (run.id.clone(), run)
            });
            let extras = messages.iter().enumerate().map(|(index, second)| {
                let extras = Extras {
                    created_ms: timestamp_ms(&at(*second)),
                    ..Default::default()
                };
                (format!("u{index}"), extras)
            });
            Self {
                held,
                runs: runs.collect(),
                extras: extras.collect(),
            }
        }

        fn rows(&self) -> (Vec<String>, Option<String>) {
            let mut rows = Vec::new();
            for index in 0..self.extras.len() {
                let row = |id: &str, row| Shown {
                    entry: line(id, ""),
                    row,
                    continues: false,
                };
                rows.push(row(&format!("u{index}"), Row::User { joined: false }));
                rows.push(row(
                    &format!("f{index}"),
                    Row::Fold {
                        key: String::new(),
                        label: String::new(),
                        since: Some(START),
                        open: true,
                    },
                ));
            }
            let entries: Vec<_> = rows
                .iter()
                .filter(|shown| matches!(shown.row, Row::User { .. }))
                .map(|shown| Entry {
                    kind: Kind::User,
                    ..shown.entry.clone()
                })
                .collect();
            let setup = Setup {
                held: self.held.snapshot.as_ref(),
                entries: &entries,
                runs: &self.runs,
                extras: &self.extras,
            };
            let chip = setup.place(&mut rows);
            let rows = rows.into_iter().map(|shown| match shown.row {
                Row::Setup(Look::Preparing) => "preparing".into(),
                Row::Setup(Look::Card(_)) => "card".into(),
                Row::Setup(Look::Summary(_)) => "summary".into(),
                _ => shown.entry.id,
            });
            (rows.collect(), chip)
        }
    }

    #[test]
    fn the_setup_moves_from_a_card_to_the_turn_and_only_stays_for_a_failure() {
        let shown = |value, messages: &[i64], started| Case::new(value, messages, started).rows();
        let rows = |names: &[&str]| {
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>()
        };

        let waiting = snapshot("running", "pending", "running", None);
        assert_eq!(
            shown(waiting, &[0], false),
            (rows(&["u0", "card", "f0"]), None)
        );
        let working = snapshot("running", "done", "running", None);
        assert_eq!(
            shown(working, &[0], true),
            (rows(&["u0", "f0"]), Some("f0".into()))
        );
        let fine = snapshot("done", "done", "done", Some(9));
        assert_eq!(shown(fine, &[0], true), (rows(&["u0", "f0"]), None));
        let broken = || snapshot("done", "done", "failed", Some(9));
        assert_eq!(
            shown(broken(), &[0], true),
            (rows(&["u0", "summary", "f0"]), None)
        );
        assert_eq!(
            shown(broken(), &[0, 5], true),
            (rows(&["u0", "f0", "u1", "f1", "summary"]), None)
        );
        assert_eq!(
            shown(broken(), &[0, 20], true),
            (rows(&["u0", "f0", "u1", "f1"]), None)
        );
        assert_eq!(
            shown(Value::Null, &[0], false),
            (rows(&["u0", "preparing", "f0"]), None)
        );
    }

    #[test]
    fn an_older_state_never_replaces_a_newer_one_of_the_same_attempt() {
        let read = |sequence: i64, attempt: &str, phase: &str| {
            let mut value = snapshot(phase, "pending", "running", None);
            value["sequence"] = sequence.into();
            value["attemptId"] = attempt.into();
            Snapshot::read(&value, "t")
        };
        let mut held = Held::default();
        let sequence = |held: &Held| held.snapshot.as_ref().map(|x| x.sequence);
        held.receive(read(4, "a", "running"));
        held.receive(read(3, "a", "running"));
        assert_eq!(sequence(&held), Some(4));
        held.receive(read(1, "b", "failed"));
        assert_eq!(sequence(&held), Some(1));
        held.receive(None);
        assert_eq!(sequence(&held), Some(1));
        held.receive(read(0, "b", "running"));
        assert_eq!(sequence(&held), Some(0));
        held.receive(None);
        assert_eq!(sequence(&held), None);
    }
}
