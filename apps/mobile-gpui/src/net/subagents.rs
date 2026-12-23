//! The agents a thread started. The server describes them apart from their rows in the feed, and
//! only here says which model they run on.

use super::activity::{Activity, Stage};
use crate::{catalog::Selection, shell_model::timestamp_ms};
use serde_json::Value;

const DETAIL: usize = 4096;

#[derive(Clone, PartialEq, Debug)]
pub struct Subagent {
    pub id: String,
    pub instance: String,
    /// The model the provider reports, which can differ from the one asked for.
    pub model: Option<String>,
    pub selection: Option<Selection>,
    pub remote: Option<(String, String)>,
    stage: Stage,
    started_ms: Option<i64>,
    ended_ms: Option<i64>,
    detail: Option<String>,
}

/// The machine and the thread there of an agent that works on another machine.
pub fn remote(child: &Value) -> Option<(String, String)> {
    let field = |key: &str| child[key].as_str().map(str::to_owned);
    Some((field("environmentId")?, field("threadId")?))
}

impl Subagent {
    pub fn read(value: &Value) -> Option<Self> {
        let stage = Stage::read(value);
        let time = |key: &str| value[key].as_str().and_then(timestamp_ms);
        let ended = matches!(stage, Stage::Done | Stage::Failed | Stage::Stopped);
        let detail = if ended {
            ["result", "progress"]
        } else {
            ["progress", "result"]
        };
        Some(Self {
            id: value["id"].as_str()?.into(),
            instance: value["providerInstanceId"].as_str()?.into(),
            model: value["model"]
                .as_str()
                .map(str::trim)
                .filter(|model| !model.is_empty())
                .map(str::to_owned),
            selection: Selection::read(&value["modelSelection"]),
            remote: remote(&value["remoteChild"]),
            stage,
            started_ms: time("startedAt"),
            ended_ms: time("completedAt"),
            detail: detail
                .iter()
                .filter_map(|key| value[*key].as_str())
                .find(|text| !text.trim().is_empty())
                .map(|text| text.chars().take(DETAIL).collect()),
        })
    }

    /// The row's activity as this agent stands now, and when it started.
    pub fn follow(&self, activity: &Activity, created: Option<i64>) -> (Activity, Option<i64>) {
        let mut activity = activity.clone();
        activity.stage = self.stage;
        activity.ended_ms = self.ended_ms.or(activity.ended_ms);
        if let Some(detail) = &self.detail {
            activity.body.output.clone_from(detail);
        }
        (activity, self.started_ms.or(created))
    }
}
