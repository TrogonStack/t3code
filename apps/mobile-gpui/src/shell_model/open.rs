//! What an open thread's screen reads from the thread list, beyond its own row.
use super::state::{Ask, child, pending, tasks};
use super::*;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Subagent(String),
    Link(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalState {
    Active,
    Paused,
    Blocked,
    UsageLimited,
    BudgetLimited,
    Complete,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Goal {
    pub objective: String,
    pub state: GoalState,
    pub tokens: u64,
    pub budget: Option<u64>,
    pub seconds: u64,
    pub checks: u64,
}

impl Goal {
    fn read(goal: &Value) -> Option<Self> {
        let count = |key: &str| goal[key].as_f64().map(|n| n.max(0.) as u64);
        Some(Self {
            objective: text(goal, "objective")?.into(),
            state: match text(goal, "status")? {
                "active" => GoalState::Active,
                "paused" => GoalState::Paused,
                "blocked" => GoalState::Blocked,
                "usage_limited" => GoalState::UsageLimited,
                "budget_limited" => GoalState::BudgetLimited,
                "complete" => GoalState::Complete,
                _ => return None,
            },
            tokens: count("tokensUsed").unwrap_or(0),
            budget: count("tokenBudget"),
            seconds: count("timeUsedSeconds").unwrap_or(0),
            checks: count("checks").unwrap_or(0),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checks {
    Passing,
    Failing,
    Pending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Review {
    Approved,
    ChangesRequested,
    Required,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Author {
    pub login: String,
    pub avatar: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub host: String,
    pub repository: String,
    pub number: u64,
    pub url: String,
    pub title: String,
    /// `Unknown` until the host has answered.
    pub state: PullRequestState,
    /// Layers below this one in its chain.
    pub depth: usize,
    /// How many layers the chain has, on its lowest layer only.
    pub stack: Option<usize>,
    /// Listed because its stack is linked.
    pub stacked: bool,
    pub watched: bool,
    pub author: Option<Author>,
    pub base: Option<String>,
    pub conflict: bool,
    pub checks: Option<Checks>,
    pub review: Option<Review>,
    pub additions: u64,
    pub deletions: u64,
    pub updated_ms: Option<i64>,
}

impl Link {
    pub fn open(&self) -> bool {
        !matches!(
            self.state,
            PullRequestState::Merged | PullRequestState::Closed
        )
    }

    fn read(link: &Value, depth: usize, stack: Option<usize>) -> Option<Self> {
        let snapshot = &link["snapshot"];
        let state = match text(snapshot, "state") {
            None => PullRequestState::Unknown,
            Some("merged") => PullRequestState::Merged,
            Some("closed") => PullRequestState::Closed,
            Some(_) if snapshot["isDraft"] == true => PullRequestState::Draft,
            Some(_) => PullRequestState::Open,
        };
        Some(Self {
            host: text(link, "host")?.into(),
            repository: text(link, "repository")?.into(),
            number: link["number"].as_u64()?,
            url: text(link, "url")?.into(),
            title: text(snapshot, "title").unwrap_or_default().into(),
            state,
            depth,
            stack,
            stacked: link["source"] == "stack",
            watched: present(link, "watch"),
            author: text(&snapshot["author"], "login").map(|login| Author {
                login: login.into(),
                avatar: text(&snapshot["author"], "avatarUrl").map(str::to_owned),
            }),
            base: path(snapshot, "baseBranch"),
            conflict: state == PullRequestState::Open && snapshot["mergeability"] == "conflicting",
            checks: match text(snapshot, "checksState") {
                Some("passing") => Some(Checks::Passing),
                Some("failing") => Some(Checks::Failing),
                Some("pending") => Some(Checks::Pending),
                _ => None,
            },
            review: match text(snapshot, "reviewDecision") {
                Some("approved") => Some(Review::Approved),
                Some("changes-requested") => Some(Review::ChangesRequested),
                Some("review-required") => Some(Review::Required),
                _ => None,
            },
            additions: snapshot["additions"].as_u64().unwrap_or(0),
            deletions: snapshot["deletions"].as_u64().unwrap_or(0),
            updated_ms: text(snapshot, "updatedAt").and_then(timestamp_ms),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildKind {
    SideChat,
    Subagent,
    Delegated,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildInput {
    pub thread: String,
    pub title: String,
    pub kind: ChildKind,
    pub approval: bool,
}

/// A subagent thread below the open one, as the thread list describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChildShell {
    pub id: String,
    pub parent: String,
    pub title: String,
    pub instance: String,
    pub model: String,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub project: String,
    pub project_title: String,
    pub status: String,
    pub activity: Option<String>,
    pub active_run: Option<String>,
    pub activity_started_ms: Option<i64>,
    pub requested_ms: Option<i64>,
    pub started_ms: Option<i64>,
    pub completed_ms: Option<i64>,
    pub updated_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub title: String,
    pub project: String,
    pub project_title: String,
    pub root: Option<String>,
    pub worktree: Option<String>,
    pub branch: Option<String>,
    pub tracked_folders: usize,
    pub home: Option<crate::pull_request_link::Home>,
    pub watches: bool,
    pub origin: Option<Origin>,
    pub goal: Option<Goal>,
    pub links: Vec<Link>,
    pub merge_target: Option<String>,
    pub inputs: Vec<ChildInput>,
    pub children: Vec<ChildShell>,
    pub background_tasks: bool,
    pub running_subagents: bool,
}

impl Facts {
    /// The folder the thread works in.
    pub fn workspace(&self) -> Option<&str> {
        self.worktree.as_deref().or(self.root.as_deref())
    }
}

fn path(value: &Value, key: &str) -> Option<String> {
    text(value, key)
        .filter(|path| !path.trim().is_empty())
        .map(str::to_owned)
}

fn live(thread: &Value) -> bool {
    thread.get("activityRunStatus").map_or_else(
        || {
            matches!(
                text(thread, "status"),
                Some("preparing" | "starting" | "running" | "waiting")
            )
        },
        |status| !status.is_null(),
    )
}

fn input(thread: &Value) -> Option<ChildInput> {
    let side = thread["lineage"]["sideChat"] == true;
    let subagent = thread["lineage"]["relationshipToParent"] == "subagent" && !side;
    if !side && (thread["creationSource"] == "provider" || !(subagent || delegated(thread))) {
        return None;
    }
    let waiting = tasks(thread).any(|task| task["needsUserAction"] == true);
    let ask = pending(thread)
        .filter(|_| live(thread))
        .or(waiting.then_some(Ask::Input))?;
    Some(ChildInput {
        thread: text(thread, "id")?.into(),
        title: text(thread, "title").unwrap_or_default().into(),
        kind: if side {
            ChildKind::SideChat
        } else if subagent {
            ChildKind::Subagent
        } else {
            ChildKind::Delegated
        },
        approval: ask == Ask::Approval,
    })
}

fn delegated(thread: &Value) -> bool {
    present(thread, "delegatedFrom")
}

fn created<'a>(a: &'a Value, b: &'a Value) -> std::cmp::Ordering {
    (text(a, "createdAt"), text(a, "id")).cmp(&(text(b, "createdAt"), text(b, "id")))
}

pub fn shorten_middle(label: &str, max: usize) -> String {
    let glyphs: Vec<&str> = label.graphemes(true).collect();
    if glyphs.len() <= max || max < 2 {
        return label.into();
    }
    let head = (max - 1).div_ceil(2);
    let tail = max - 1 - head;
    format!(
        "{}…{}",
        glyphs[..head].concat(),
        glyphs[glyphs.len() - tail..].concat()
    )
}

pub fn shorten_end(label: &str, max: usize) -> String {
    let glyphs: Vec<&str> = label.graphemes(true).collect();
    if glyphs.len() <= max || max == 0 {
        return label.into();
    }
    format!("{}…", glyphs[..max - 1].concat().trim_end())
}

/// The first links the source control menu names: open chains first, a stack
/// or a branch built on another linked branch in order, then the rest.
fn links(thread: &Value) -> Vec<Link> {
    let links: Vec<&Value> = thread["pullRequests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|link| link["source"] != "stack-dismissed" && link["number"].is_u64())
        .collect();
    let place = |link: &Value| {
        format!(
            "{}/{}",
            text(link, "host").unwrap_or_default().to_lowercase(),
            text(link, "repository").unwrap_or_default().to_lowercase()
        )
    };
    let mut chains: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut used = HashSet::new();
    let mut stacks: Vec<(String, Vec<usize>)> = Vec::new();
    for (index, link) in links.iter().enumerate() {
        if link["stack"].is_object() {
            let key = format!("{}#stack:{}", place(link), link["stack"]["id"]);
            used.insert(index);
            match stacks.iter_mut().find(|(known, _)| *known == key) {
                Some((_, members)) => members.push(index),
                None => stacks.push((key, vec![index])),
            }
        }
    }
    for (_, mut members) in stacks {
        let numbers: HashSet<u64> = members
            .iter()
            .filter_map(|&i| links[i]["number"].as_u64())
            .collect();
        let layers = members
            .iter()
            .map(|&i| -> Vec<u64> {
                links[i]["stack"]["layers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|layer| layer["number"].as_u64())
                    .collect()
            })
            .max_by_key(|layers| {
                (
                    layers.iter().filter(|n| numbers.contains(n)).count(),
                    layers.len(),
                )
            })
            .unwrap_or_default();
        members.sort_by_key(|&i| {
            layers
                .iter()
                .position(|n| links[i]["number"].as_u64() == Some(*n))
                .unwrap_or(usize::MAX)
        });
        chains.push(
            members
                .into_iter()
                .enumerate()
                .map(|(depth, i)| (i, depth))
                .collect(),
        );
    }
    let rest: Vec<usize> = (0..links.len()).filter(|i| !used.contains(i)).collect();
    let mut heads: HashMap<String, Option<usize>> = HashMap::new();
    for &index in &rest {
        if let Some(head) = text(&links[index]["snapshot"], "headBranch") {
            heads
                .entry(format!("{}:{head}", place(links[index])))
                .and_modify(|known| *known = None)
                .or_insert(Some(index));
        }
    }
    let parent = |index: usize| {
        let snapshot = &links[index]["snapshot"];
        let base = text(snapshot, "baseBranch")?;
        let parent = (*heads.get(&format!("{}:{base}", place(links[index])))?)?;
        let landed = text(snapshot, "mergedAt")
            .or_else(|| text(snapshot, "closedAt"))
            .and_then(timestamp_ms);
        let linked = text(links[parent], "linkedAt").and_then(timestamp_ms);
        let before = snapshot["state"] != "open"
            && landed.zip(linked).is_some_and(|(landed, at)| landed < at);
        (parent != index && !before).then_some(parent)
    };
    let mut below: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut roots = Vec::new();
    for &index in &rest {
        match parent(index) {
            Some(parent) => below.entry(parent).or_default().push(index),
            None => roots.push(index),
        }
    }
    let mut seen = HashSet::new();
    for start in roots.into_iter().chain(rest) {
        let mut chain = Vec::new();
        let mut pending = vec![(start, 0)];
        while let Some((index, depth)) = pending.pop() {
            if seen.insert(index) {
                chain.push((index, depth));
                let above = below.get(&index).into_iter().flatten().rev();
                pending.extend(above.map(|&index| (index, depth + 1)));
            }
        }
        if !chain.is_empty() {
            chains.push(chain);
        }
    }
    let open = |(index, _): &(usize, usize)| {
        let state = text(&links[*index]["snapshot"], "state");
        state.is_none_or(|state| state == "open")
    };
    let updated = |index: usize| {
        text(&links[index]["snapshot"], "updatedAt")
            .or_else(|| text(links[index], "linkedAt"))
            .and_then(timestamp_ms)
    };
    chains.sort_by_key(|chain| {
        let newest = chain.iter().filter_map(|&(index, _)| updated(index)).max();
        (!chain.iter().any(open), std::cmp::Reverse(newest))
    });
    chains
        .into_iter()
        .flat_map(|chain| {
            let layers = chain.len();
            chain
                .into_iter()
                .enumerate()
                .map(move |(at, (index, depth))| {
                    (index, depth, (at == 0 && layers > 1).then_some(layers))
                })
        })
        .filter_map(|(index, depth, stack)| Link::read(links[index], depth, stack))
        .collect()
}

impl Shell {
    pub fn facts(&self, id: &str) -> Option<Facts> {
        let thread = self.threads.get(id)?;
        let project_id = text(thread, "projectId").unwrap_or_default();
        let project = self.projects.get(project_id);
        let lineage = &thread["lineage"];
        let forked = &thread["forkedFrom"];
        let origin = if delegated(thread) {
            let from = &thread["delegatedFrom"];
            let local = text(from, "environmentId") == self.environment_id();
            let title = text(from, "threadId")
                .filter(|_| local)
                .and_then(|parent| self.threads.get(parent))
                .and_then(|parent| text(parent, "title"))
                .or_else(|| text(from, "title"));
            title.map(|title| Origin::Subagent(title.into()))
        } else {
            text(&thread["linkOrigin"], "label").map(|label| Origin::Link(label.into()))
        };
        let (inputs, children) = self.below(id);
        Some(Facts {
            title: text(thread, "title").unwrap_or_default().into(),
            project: project_id.into(),
            project_title: project.map(|p| p.title.clone()).unwrap_or_default(),
            root: project
                .map(|p| p.root.clone())
                .filter(|root| !root.trim().is_empty()),
            worktree: path(thread, "worktreePath"),
            branch: path(thread, "branch"),
            tracked_folders: project.map_or(0, |p| p.tracked_folders),
            home: project.and_then(|p| p.repository.as_ref()?.home.clone()),
            watches: !present(thread, "archivedAt")
                && !present(thread, "settledAt")
                && thread["settledOverride"] != "settled"
                && lineage["relationshipToParent"] != "subagent",
            origin,
            goal: Goal::read(&thread["goal"]),
            links: links(thread),
            merge_target: (lineage["relationshipToParent"] == "fork")
                .then(|| {
                    if forked["type"] == "run" {
                        text(forked, "threadId")
                    } else {
                        text(lineage, "parentThreadId")
                    }
                })
                .flatten()
                .map(str::to_owned),
            inputs,
            children,
            background_tasks: tasks(thread).next().is_some(),
            running_subagents: thread["runningSubagentCount"]
                .as_u64()
                .is_some_and(|count| count > 0),
        })
    }

    pub fn worktree(&self, id: &str) -> Option<&str> {
        text(self.threads.get(id)?, "worktreePath").filter(|path| !path.trim().is_empty())
    }

    pub fn branch(&self, id: &str) -> Option<&str> {
        text(self.threads.get(id)?, "branch").filter(|name| !name.trim().is_empty())
    }

    /// The run to interrupt when a thread is stopped from outside.
    pub fn active_run(&self, id: &str) -> Option<&str> {
        text(self.threads.get(id)?, "activeRunId")
    }

    /// Whether a thread of the project works in this folder.
    pub fn thread_in(&self, project: &str, root: &str, worktree: Option<&str>) -> bool {
        self.projects
            .get(project)
            .is_some_and(|known| known.root == root && !root.trim().is_empty())
            && self.threads.values().any(|thread| {
                text(thread, "projectId") == Some(project)
                    && text(thread, "worktreePath").filter(|path| !path.trim().is_empty())
                        == worktree
            })
    }

    fn below(&self, id: &str) -> (Vec<ChildInput>, Vec<ChildShell>) {
        let mut by_parent: HashMap<&str, Vec<&Value>> = HashMap::new();
        for thread in self.threads.values().filter(|thread| listed(thread)) {
            let parent = if child(thread) {
                text(&thread["lineage"], "parentThreadId")
            } else {
                let from = &thread["delegatedFrom"];
                text(from, "threadId")
                    .filter(|_| text(from, "environmentId") == self.environment_id())
            };
            if let Some(parent) = parent {
                by_parent.entry(parent).or_default().push(thread);
            }
        }
        let mut seen = HashSet::from([id]);
        let mut pending = std::collections::VecDeque::from([id]);
        let (mut inputs, mut children) = (Vec::new(), Vec::new());
        while let Some(parent) = pending.pop_front() {
            let mut below = by_parent.remove(parent).unwrap_or_default();
            below.sort_by(|a, b| created(a, b));
            for thread in below {
                let Some(id) = text(thread, "id").filter(|id| seen.insert(id)) else {
                    continue;
                };
                pending.push_back(id);
                inputs.extend(input(thread));
                if thread["lineage"]["relationshipToParent"] == "subagent"
                    && thread["lineage"]["sideChat"] != true
                {
                    children.push(self.child_shell(thread, id, parent));
                }
            }
        }
        (inputs, children)
    }

    fn child_shell(&self, thread: &Value, id: &str, parent: &str) -> ChildShell {
        let at = |key: &str| text(thread, key).and_then(timestamp_ms);
        let owned = |value: Option<&str>| value.unwrap_or_default().to_owned();
        let project = text(thread, "projectId").unwrap_or_default();
        ChildShell {
            id: id.into(),
            parent: parent.into(),
            title: owned(text(thread, "title")),
            instance: owned(
                text(thread, "providerInstanceId")
                    .or_else(|| text(&thread["modelSelection"], "instanceId")),
            ),
            model: owned(text(&thread["modelSelection"], "model")),
            branch: path(thread, "branch"),
            worktree: path(thread, "worktreePath"),
            project: project.into(),
            project_title: self
                .projects
                .get(project)
                .map(|p| p.title.clone())
                .unwrap_or_default(),
            status: owned(text(thread, "status")),
            activity: text(thread, "activityRunStatus").map(str::to_owned),
            active_run: text(thread, "activeRunId").map(str::to_owned),
            activity_started_ms: at("activityRunStartedAt"),
            requested_ms: at("latestRunRequestedAt"),
            started_ms: at("latestRunStartedAt"),
            completed_ms: at("latestRunCompletedAt"),
            updated_ms: at("updatedAt"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shell(threads: Value) -> Shell {
        let mut shell = Shell::default();
        shell.set_environment_id("env".into());
        shell.apply(&json!({"kind":"snapshot","snapshot":{
            "projects":[{"id":"p","title":"Project","workspaceRoot":"/repo"}],
            "threads":threads}}));
        shell
    }

    #[test]
    fn linked_pull_requests_list_open_chains_from_the_bottom_of_the_stack_up() {
        let link = |number: u64, state: &str, head: &str, base: &str| {
            json!({"host":"github.com","repository":"o/r","number":number,"source":"manual",
                "url":format!("https://github.com/o/r/pull/{number}"),
                "linkedAt":"2026-01-01T00:00:00Z",
                "snapshot":{"state":state,"title":"T","headBranch":head,"baseBranch":base}})
        };
        let mut dismissed = link(9, "open", "z", "main");
        dismissed["source"] = json!("stack-dismissed");
        let mut recent = link(7, "open", "y", "main");
        recent["snapshot"]["updatedAt"] = json!("2026-02-01T00:00:00Z");
        let shell = shell(
            json!([{"id":"t","projectId":"p","title":"T","pullRequests":[
                link(1, "merged", "old", "main"),
                link(3, "open", "c", "b"),
                link(2, "open", "b", "main"),
                recent,
                dismissed,
            ]}]),
        );
        let lines: Vec<_> = shell
            .facts("t")
            .unwrap()
            .links
            .iter()
            .map(|link| (link.number, link.depth, link.stack))
            .collect();
        assert_eq!(
            lines,
            [(7, 0, None), (2, 0, Some(2)), (3, 1, None), (1, 0, None)]
        );
    }

    #[test]
    fn requests_from_nested_children_reach_the_open_thread() {
        let child = |id: &str, parent: &str, request: Value| {
            json!({"id":id,"projectId":"p","title":id,"activityRunStatus":"waiting",
                "pendingRuntimeRequest":request,
                "lineage":{"parentThreadId":parent,"relationshipToParent":"subagent"}})
        };
        let shell = shell(json!([
            {"id":"t","projectId":"p","title":"T"},
            child("a", "t", Value::Null),
            child("b", "a", json!({"kind":"command"})),
            {"id":"far","projectId":"p","title":"Far","activityRunStatus":"waiting",
                "pendingRuntimeRequest":{"kind":"user_input"},
                "delegatedFrom":{"environmentId":"env","threadId":"t","title":"T"}},
            {"id":"fork","projectId":"p","title":"Fork","activityRunStatus":"waiting",
                "pendingRuntimeRequest":{"kind":"user_input"},
                "lineage":{"parentThreadId":"t","relationshipToParent":"fork"}},
        ]));
        let facts = shell.facts("t").unwrap();
        let inputs: Vec<_> = facts
            .inputs
            .iter()
            .map(|i| (i.thread.as_str(), i.kind, i.approval))
            .collect();
        assert_eq!(
            inputs,
            [
                ("far", ChildKind::Delegated, false),
                ("b", ChildKind::Subagent, true)
            ]
        );
        assert_eq!(facts.children.len(), 2);
        assert_eq!(
            shell.facts("far").unwrap().origin,
            Some(Origin::Subagent("T".into()))
        );
        assert_eq!(shell.facts("fork").unwrap().merge_target, Some("t".into()));
    }

    #[test]
    fn long_labels_keep_both_ends_or_the_start() {
        assert_eq!(
            shorten_middle("feat/remote-command-mand-center", 24),
            "feat/remote-…mand-center"
        );
        assert_eq!(shorten_end("Open · a title", 8), "Open ·…");
    }
}
