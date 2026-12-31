//! The one line that stands for a group of steps, and its symbol.

use super::turns::Step;
use crate::net::activity::{Kind, Logo};
use std::collections::HashSet;

struct Part<'a, 'b> {
    name: &'static str,
    steps: Vec<&'b Step<'a>>,
}

/// The steps a summary talks about: thoughts and permission prompts only count alone.
fn told<'a, 'b>(steps: &'b [Step<'a>]) -> Vec<&'b Step<'a>> {
    let acts: Vec<_> = steps
        .iter()
        .filter(|step| step.activity.kind != Kind::Reasoning)
        .collect();
    let asked: Vec<_> = acts
        .iter()
        .copied()
        .filter(|step| step.activity.kind != Kind::Approval)
        .collect();
    if asked.is_empty() { acts } else { asked }
}

/// The logo of the integration that a group used, or else of its latest call that has one.
pub fn logo(steps: &[Step], latest: &Step) -> Option<Logo> {
    let own = steps.iter().find_map(|step| step.activity.origin.as_ref());
    own.and_then(|own| {
        let same = steps.iter().find_map(|step| {
            step.activity
                .origin
                .as_ref()
                .filter(|origin| origin.key == own.key)
                .and(step.activity.logo.as_ref())
        });
        same.or(own.logo.as_ref())
    })
    .or(latest.activity.logo.as_ref())
    .or_else(|| {
        steps
            .iter()
            .rev()
            .find_map(|step| step.activity.logo.as_ref())
    })
    .cloned()
}

fn rank(name: &str) -> u8 {
    match name {
        "command" | "edit" | "delegate" | "task-cancel" | "thread-create" | "thread-send"
        | "thread-interrupt" | "workflow-stop" | "background-wait" | "schedule-create"
        | "schedule-update" | "schedule-delete" | "schedule-run" | "thread-configure"
        | "thread-fork" | "thread-merge" | "thread-organize" | "thread-update" | "queue-edit"
        | "queue-cancel" | "queue-reorder" | "queue-steer" | "question-respond"
        | "worktree-handoff" | "project-create" | "project-update" | "project-delete"
        | "project-clone" | "environment-update" | "theme-set" | "mcp-server-update"
        | "mcp-server-remove" | "attachment-prepare" | "attachment-discard" | "attachment-send" => {
            0
        }
        "other" | "update" => 2,
        _ => 1,
    }
}

pub fn label(
    steps: &[Step],
    say: &dyn Fn(&'static str) -> String,
    count: &dyn Fn(&'static str, i64) -> String,
) -> String {
    let told = told(steps);
    if told.is_empty() {
        return match steps.len() {
            0 | 1 => say("Thought"),
            n => say("Thought (×{count})").replace("{count}", &n.to_string()),
        };
    }
    let mut sources: Vec<(&str, bool)> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut left = told.len();
    for step in told {
        let activity = step.activity;
        if let Some((name, integration)) = &activity.source {
            left -= 1;
            if !sources.iter().any(|(known, _)| known == name) {
                sources.push((name, *integration));
            }
            continue;
        }
        let name = match &activity.call {
            Some(call) if call.summary(1, true).is_some() => call.tool.summary,
            _ => activity.action,
        };
        match parts.iter_mut().find(|part| part.name == name) {
            Some(part) => part.steps.push(step),
            None => parts.push(Part {
                name,
                steps: vec![step],
            }),
        }
    }
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by_key(|at| (parts.get(*at).map(|part| rank(part.name)), *at));
    order.truncate(2);
    order.sort_unstable();
    let mut labels = Vec::new();
    if !sources.is_empty() {
        let names = join(
            sources.iter().map(|(name, _)| (*name).to_owned()).collect(),
            say,
        );
        labels.push(if sources.iter().all(|(_, integration)| *integration) {
            count("Used {names} integrations", sources.len() as i64).replace("{names}", &names)
        } else {
            say("Used {names}").replace("{names}", &names)
        });
    }
    for part in order.into_iter().filter_map(|at| parts.get(at)) {
        left -= part.steps.len();
        labels.push(part.label(say, count));
    }
    if left > 0 {
        labels.push(count("Performed {count} other actions", left as i64));
    }
    for label in labels.iter_mut().skip(1) {
        *label = lower(label);
    }
    join(labels, say)
}

fn lower(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub(in crate::app) fn join(mut names: Vec<String>, say: &dyn Fn(&'static str) -> String) -> String {
    let Some(last) = names.pop() else {
        return String::new();
    };
    match names.as_slice() {
        [] => last,
        [first] => say("{first} and {second}")
            .replace("{first}", first)
            .replace("{second}", &last),
        _ => say("{items}, and {last}")
            .replace("{items}", &names.join(", "))
            .replace("{last}", &last),
    }
}

impl Part<'_, '_> {
    fn label(
        &self,
        say: &dyn Fn(&'static str) -> String,
        count: &dyn Fn(&'static str, i64) -> String,
    ) -> String {
        let n = self.steps.len() as i64;
        let files = || {
            let named: HashSet<_> = self.steps.iter().flat_map(|s| &s.activity.files).collect();
            let bare = self
                .steps
                .iter()
                .filter(|step| step.activity.files.is_empty())
                .count();
            (named.len() + bare) as i64
        };
        if let Some(call) = self
            .steps
            .first()
            .and_then(|step| step.activity.call.as_ref())
        {
            let calls = |done: bool| {
                let mut pulls = HashSet::new();
                self.steps
                    .iter()
                    .filter(|step| !done || !step.running && !step.activity.failed)
                    .filter(|step| {
                        let pull = step.activity.call.as_ref().and_then(|call| call.pull);
                        pull.is_none_or(|pull| pulls.insert(pull))
                    })
                    .count()
            };
            let text = match calls(true) {
                0 => call.summary(calls(false), false),
                done => call.summary(done, true),
            };
            if let Some(text) = text {
                return text;
            }
        }
        match self.name {
            "command" => count("Ran {count} commands", n),
            "edit" => count("Changed {count} files", files()),
            "read" => count("Read {count} files", files()),
            "search" => count("Searched the web {count} times", n),
            "code-search" => count("Searched code {count} times", n),
            "file-search" => say("Searched files"),
            "update" => count("Received {count} updates", n),
            "thread-create" => count("Created {count} threads", n),
            "device" => count("Used device controls {count} times", n),
            "browser" => count("Used browser {count} times", n),
            _ => count("Used {count} tools", n),
        }
    }
}

pub fn symbol(steps: &[Step]) -> &'static str {
    let told = told(steps);
    let Some(first) = told.first() else {
        return "brain";
    };
    let action = first.activity.action;
    if told.iter().any(|step| step.activity.action != action) {
        let pull = "arrow.triangle.pull";
        return if told.iter().all(|step| step.activity.symbol == pull) {
            pull
        } else {
            "hammer"
        };
    }
    match action {
        "read" => "eye",
        "edit" => "square.and.pencil",
        "command" => "terminal",
        "search" | "browser" => "globe",
        "file-search" | "code-search" => "magnifyingglass",
        "thread-create" => "bubble.left",
        "device" => "iphone",
        "link-pr" | "unlink-pr" | "list-prs" | "watch-pr" | "unwatch-pr" => "arrow.triangle.pull",
        "other" => {
            let kind = first.activity.kind;
            match kind {
                _ if told.iter().any(|step| step.activity.kind != kind) => "hammer",
                Kind::Tool => "hammer",
                Kind::Question => "bolt",
                _ => "wrench",
            }
        }
        _ => "hammer",
    }
}
