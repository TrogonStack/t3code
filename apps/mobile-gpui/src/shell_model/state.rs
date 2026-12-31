//! Derive row status from the activity run and unread state, as in threadStatus.ts.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Ask {
    Input,
    Approval,
}

pub(super) fn tasks(thread: &Value) -> impl Iterator<Item = &Value> {
    thread["pendingBackgroundTasks"]
        .as_array()
        .into_iter()
        .flatten()
}

pub(super) fn pending(thread: &Value) -> Option<Ask> {
    match text(&thread["pendingRuntimeRequest"], "kind") {
        Some("user_input") => Some(Ask::Input),
        None | Some("auth_refresh") => None,
        _ => Some(Ask::Approval),
    }
}

pub(super) fn child(thread: &Value) -> bool {
    let lineage = &thread["lineage"];
    lineage["relationshipToParent"] == "subagent" || lineage["sideChat"] == true
}

pub(super) fn visible(thread: &Value, shell: &Shell) -> bool {
    if !listed(thread)
        || child(thread)
        || thread["lineage"]["workflowStep"] == true
        || shell.hidden(thread)
    {
        return false;
    }
    if let Some(id) = text(thread, "projectCoordinatorThreadId")
        && let Some(parent) = shell.threads.get(id)
        && listed(parent)
        && !shell.hidden(parent)
        && parent["handoff"]["state"] != "departed"
        && (parent["projectId"] == thread["projectId"] || id.starts_with("coordination-project."))
    {
        return false;
    }
    true
}

fn live(thread: &Value) -> bool {
    thread.get("activityRunStatus").map_or_else(
        || {
            matches!(
                text(thread, "status"),
                Some("preparing" | "starting" | "running" | "waiting")
            )
        },
        |v| !v.is_null(),
    )
}

/// What a child waits for in the thread above it. Unlike `parent_request`, this keeps the
/// questions a coordinator could also answer.
pub(super) fn child_ask(thread: &Value) -> Option<Ask> {
    let side = thread["lineage"]["sideChat"] == true;
    if !side && thread["creationSource"] == "provider" {
        return None;
    }
    let waiting = tasks(thread).any(|t| t["needsUserAction"] == true);
    pending(thread)
        .filter(|_| side || live(thread))
        .or(waiting.then_some(Ask::Input))
}

pub(super) fn awaits_approval(thread: &Value) -> bool {
    pending(thread) == Some(Ask::Approval)
}

pub(super) fn own_ask(thread: &Value) -> Option<Ask> {
    let waiting = tasks(thread).any(|t| t["needsUserAction"] == true);
    pending(thread).max(waiting.then_some(Ask::Input))
}

fn parent_request(thread: &Value, side: bool) -> Option<Ask> {
    if !side && thread["creationSource"] == "provider" {
        return None;
    }
    let live = live(thread);
    let waiting = tasks(thread).any(|t| t["needsUserAction"] == true);
    let ask = match pending(thread) {
        Some(ask) if side || live => ask,
        _ if waiting => Ask::Input,
        _ => return None,
    };
    if !side && ask == Ask::Input && !waiting && thread["pendingRuntimeRequest"]["userOnly"] != true
    {
        return None;
    }
    Some(ask)
}

// Ordinary subagent questions belong to the coordinator. Approvals and
// user-only questions must reach a visible ancestor, even in a nested chain.
pub(super) fn child_requests(threads: &HashMap<String, Value>) -> HashMap<&str, Ask> {
    let mut requests = HashMap::new();
    for thread in threads.values().filter(|t| child(t) && listed(t)) {
        let side = thread["lineage"]["sideChat"] == true;
        let Some(ask) = parent_request(thread, side) else {
            continue;
        };
        let mut seen = HashSet::new();
        let mut node = thread;
        while let Some(id) = text(&node["lineage"], "parentThreadId")
            && seen.insert(id)
            && let Some(parent) = threads.get(id)
        {
            requests
                .entry(id)
                .and_modify(|a: &mut Ask| *a = (*a).max(ask))
                .or_insert(ask);
            if side || !child(parent) {
                break;
            }
            node = parent;
        }
    }
    requests
}

/// Where each thread's subagents work when that is not where the thread itself works.
pub(super) fn elsewhere(shell: &Shell) -> HashMap<&str, Vec<Elsewhere>> {
    let mut found: HashMap<&str, Vec<Elsewhere>> = HashMap::new();
    let agents = shell
        .threads
        .values()
        .filter(|thread| thread["lineage"]["relationshipToParent"] == "subagent");
    for thread in agents {
        let Some((parent, agent)) = text(&thread["lineage"], "parentThreadId")
            .and_then(|id| shell.threads.get(id))
            .zip(text(thread, "id"))
        else {
            continue;
        };
        let project = |thread: &Value| shell.projects.get(text(thread, "projectId")?);
        let root = |thread: &Value| {
            text(thread, "worktreePath")
                .map(str::to_owned)
                .or_else(|| Some(project(thread)?.root.clone()))
                .filter(|root| !root.is_empty())
        };
        let mut places = Vec::new();
        if thread["projectId"] != parent["projectId"]
            && let Some(project) = project(thread)
        {
            places.push(Place::Project(project.title.clone()));
        }
        if let (Some(from), Some(to)) = (root(parent), root(thread))
            && from != to
        {
            let folder = || to.rsplit(['/', '\\']).find(|name| !name.is_empty());
            let folder = || folder().unwrap_or(&to).to_owned();
            places.push(match text(thread, "branch") {
                Some(branch) => Place::Branch(branch.into()),
                None if present(thread, "worktreePath") => Place::Worktree(folder()),
                None => Place::Workspace(folder()),
            });
        }
        if let Some(parent) = text(parent, "id").filter(|_| !places.is_empty()) {
            found.entry(parent).or_default().push(Elsewhere {
                agent: agent.into(),
                places,
            });
        }
    }
    found
}

pub(crate) fn at(row: &Value, key: &str) -> Option<i64> {
    text(row, key).and_then(timestamp_ms)
}

fn target(value: &Value) -> Option<(String, String)> {
    Some((
        text(value, "environmentId")?.into(),
        text(value, "threadId")?.into(),
    ))
}

pub(super) fn row(shell: &Shell, thread: &Value, child_request: Option<Ask>) -> ThreadRow {
    let requested_ms = at(thread, "latestRunRequestedAt");
    let started_ms = at(thread, "latestRunStartedAt");
    let created_ms = at(thread, "createdAt");
    let settled_ms = at(thread, "settledAt");
    let visit_ms = at(thread, "updatedAt").or(settled_ms).or(created_ms);
    let last_visited_ms = at(thread, "lastVisitedAt");
    let status = text(thread, "status").unwrap_or("idle");
    let has_run = present(thread, "latestRunId")
        || (thread.get("latestRunId").is_none()
            && (present(thread, "latestRunCompletedAt")
                || present(thread, "activityRunStatus")
                || status != "idle"));
    let completed_ms = if !has_run {
        None
    } else if thread.get("latestRunCompletedAt").is_some() {
        at(thread, "latestRunCompletedAt")
    } else if matches!(
        status,
        "idle" | "completed" | "cancelled" | "interrupted" | "failed" | "rolled_back"
    ) {
        visit_ms
    } else {
        None
    };
    let working_since_ms = if thread.get("activityRunStartedAt").is_some() {
        at(thread, "activityRunStartedAt")
    } else if completed_ms.is_none() && has_run && thread["latestRunId"] == thread["activeRunId"] {
        started_ms.or(requested_ms)
    } else {
        None
    };
    let updated_ms = [
        at(thread, "latestUserMessageAt"),
        requested_ms,
        started_ms,
        completed_ms,
    ]
    .into_iter()
    .flatten()
    .max()
    .or(visit_ms);
    let mut ask = pending(thread);
    let mut question_ms = (ask == Some(Ask::Input))
        .then(|| at(&thread["pendingRuntimeRequest"], "createdAt"))
        .flatten();
    let mut parked = false;
    for task in tasks(thread) {
        parked |= task["awaited"] == true
            || matches!(text(task, "kind"), Some("subagent" | "background_task"));
        if task["needsUserAction"] == true {
            ask = ask.max(Some(Ask::Input));
            question_ms = question_ms.max(at(task, "needsUserActionAt"));
        }
    }
    let ask = ask.max(child_request);
    let guest = thread["pendingGuestMessageCount"]
        .as_u64()
        .is_some_and(|n| n > 0);
    let runtime = if parked && status != "failed" {
        "idle"
    } else if has_run {
        text(thread, "activityRunStatus").unwrap_or(status)
    } else {
        ""
    };
    let failure_ms = completed_ms.or(started_ms).or(requested_ms);
    let state = match (ask, runtime) {
        (Some(Ask::Approval), _) => Some("Approval"),
        (Some(Ask::Input), _) => Some("Input"),
        _ if guest => Some("Request"),
        (_, "preparing") => Some("Setting up"),
        (_, "running") if thread["blockedOnThreadWait"] == true => Some("Waiting"),
        (_, "queued" | "starting" | "running" | "waiting") => {
            Some(if thread["goal"]["status"] == "active" {
                "Goal"
            } else {
                "Working"
            })
        }
        (_, "idle") => Some("Waiting"),
        (_, "failed") if thread["lastErrorClass"] == "usage_limit" => Some("Limited"),
        (_, "failed")
            if !failure_ms
                .zip(last_visited_ms)
                .is_some_and(|(failed, seen)| failed <= seen) =>
        {
            Some("Failed")
        }
        _ if !matches!(status, "cancelled" | "interrupted")
            && present(thread, "lastVisitedAt")
            && completed_ms > last_visited_ms =>
        {
            Some("Done")
        }
        _ => None,
    };
    let provider = text(thread, "providerInstanceId")
        .filter(|_| !runtime.is_empty())
        .or_else(|| text(&thread["modelSelection"], "instanceId"))
        .or_else(|| text(&thread["runtime"], "providerInstanceId"))
        .or_else(|| text(thread, "providerInstanceId"))
        .unwrap_or_default();
    let mut provider_history: Vec<_> = thread["providerInstanceHistory"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter_map(Value::as_str)
        .filter(|&id| id != provider)
        .take(2)
        .map(str::to_owned)
        .collect();
    provider_history.reverse();
    if !provider.is_empty() {
        provider_history.push(provider.to_owned());
    }

    let snoozed_at = at(thread, "snoozedAt");
    let fresh_question =
        ask == Some(Ask::Input) && (question_ms.is_none() || question_ms > snoozed_at);
    let fresh_failure = runtime == "failed" && (snoozed_at.is_none() || completed_ms > snoozed_at);
    let raised = fresh_failure
        || fresh_question
        || guest
        || child_request.is_some()
        || text(&thread["pendingRuntimeRequest"], "kind").is_some_and(|kind| kind != "user_input");
    let early_wake = if raised {
        completed_ms
            .filter(|_| fresh_failure)
            .max(question_ms.filter(|_| fresh_question))
            .or(visit_ms.filter(|_| !runtime.is_empty()))
            .or(snoozed_at)
            .or(Some(0))
    } else {
        None
    };
    let plan = thread["interactionMode"] == "plan" && thread["hasActionableProposedPlan"] == true;
    let active = matches!(
        runtime,
        "queued" | "preparing" | "starting" | "running" | "waiting" | "idle"
    );
    let working = ask.is_none()
        && active
        && !(plan
            && has_run
            && !matches!(
                status,
                "queued" | "preparing" | "starting" | "running" | "waiting"
            )
            && thread["activeRunId"] != thread["latestRunId"]);
    let project_id = text(thread, "projectId").unwrap_or_default();
    let snoozable = thread["hasPendingApprovals"] != true
        && text(&thread["pendingRuntimeRequest"], "kind").is_none_or(|kind| kind == "user_input")
        && child_request.is_none()
        && !guest
        && !matches!(runtime, "preparing" | "queued" | "starting");
    let queued_ms = at(thread, "latestUserMessageAt").filter(|sent| {
        runtime != "failed"
            && [requested_ms, started_ms, completed_ms]
                .into_iter()
                .flatten()
                .all(|ran| ran < *sent)
    });
    ThreadRow {
        snoozable,
        queued_ms,
        running: present(thread, "activeRunId"),
        id: text(thread, "id").unwrap_or_default().into(),
        title: text(thread, "title").unwrap_or_default().into(),
        project_id: project_id.into(),
        project: shell
            .projects
            .get(project_id)
            .map(|p| p.title.clone())
            .unwrap_or_default(),
        writable: crate::compose::accepts_messages(thread),
        status: status.into(),
        updated_ms,
        visit_ms,
        last_visited_ms,
        tracks_visits: thread.get("lastVisitedAt").is_some(),
        completed_ms,
        working_since_ms,
        working_until_ms: None,
        snoozed_until_ms: at(thread, "snoozedUntil"),
        settled_ms,
        provider: provider.into(),
        model: text(&thread["modelSelection"], "instanceId")
            .zip(text(&thread["modelSelection"], "model"))
            .map(|(instance, slug)| (instance.into(), slug.into())),
        model_options: thread["modelSelection"]["options"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
        fresh: runtime.is_empty()
            && ["latestRunId", "latestUserMessageAt"]
                .iter()
                .all(|key| thread[key].is_null()),
        worktree: text(thread, "worktreePath").map(str::to_owned),
        at_rest: match runtime {
            "queued" => thread["activeRunId"].is_null(),
            status => !matches!(status, "preparing" | "starting" | "running"),
        },
        stays: thread["handoff"].is_null() || thread["handoff"]["state"] == "failed",
        subagent: thread["lineage"]["relationshipToParent"] == "subagent",
        side_chat: thread["lineage"]["sideChat"] == true,
        runtime: text(thread, "runtimeMode").unwrap_or_default().into(),
        provider_history,
        branch: text(thread, "branch").map(str::to_owned),
        is_worktree: present(thread, "worktreePath"),
        elsewhere: Vec::new(),
        pull_request: PullRequestBadge::read(thread),
        issues: thread["issues"].as_array().map_or(0, Vec::len),
        first_issue: text(&thread["issues"][0], "displayKey").map(str::to_owned),
        error: text(thread, "lastError")
            .filter(|_| runtime == "failed" && ask.is_none() && !guest)
            .map(str::to_owned),
        pinned: present(thread, "pinnedAt"),
        state,
        placement: inbox::Placement {
            environment: shell.environment_id.clone(),
            parent_request: child_request.max(
                present(thread, "delegatedFrom")
                    .then(|| parent_request(thread, false))
                    .flatten(),
            ),
            parent_work: active && runtime != "idle" && thread["blockedOnThreadWait"] != true,
            delegated: target(&thread["delegatedFrom"]),
            departed: target(&thread["handoff"])
                .filter(|_| thread["handoff"]["state"] == "departed"),
            group: text(&thread["group"], "id")
                .filter(|_| shell.groups_enabled)
                .map(str::to_owned),
            group_origin_ms: None,
            pin_order: text(thread, "pinOrderKey").map(str::to_owned),
            active_order: text(thread, "activeOrderKey").map(str::to_owned),
            ordered_at: at(thread, "activeOrderAt"),
            created_ms,
            unsettled_ms: at(thread, "unsettledAt"),
            requested_ms,
            sent_ms: if thread.get("latestUserAuthoredMessageAt").is_none() {
                requested_ms
            } else {
                at(thread, "latestUserAuthoredMessageAt")
            },
            snoozed_at,
            early_wake,
            settled: thread["settledOverride"] == "settled",
            working,
            actionable: ask.is_some()
                || guest
                || plan
                || present(thread, "lastError")
                || status == "failed",
            failure_ms,
            returned_ms: None,
        },
        search: Arc::new(SearchData {
            scratch: shell.projects.get(project_id).is_some_and(|p| p.scratch),
            pull_requests: search_pull_requests(thread),
            ran: has_run,
            linked: crate::composer_pull_requests::PullRequest::linked(thread),
            folder: text(thread, "worktreePath").map(str::to_owned),
            // Agents also post in the user role, so newer servers say what the user wrote.
            activity_ms: if thread.get("latestUserAuthoredMessageAt").is_some() {
                at(thread, "latestUserAuthoredMessageAt").or(created_ms)
            } else {
                at(thread, "latestUserMessageAt")
                    .or_else(|| at(thread, "updatedAt"))
                    .or(created_ms)
            },
            opens: thread["opens"]["score"].as_f64().and_then(|score| {
                let opens = &thread["opens"];
                let scored_ms = at(opens, "scoredAt").or_else(|| at(opens, "openedAt"))?;
                Some(Opens { score, scored_ms })
            }),
            untouched_automated: present(thread, "latestUserMessageAt")
                && !present(thread, "latestUserAuthoredMessageAt")
                && !present(thread, "opens"),
        }),
    }
}

/// Pull requests thread search matches by number, title and reference, newest first.
pub fn search_pull_requests(thread: &Value) -> Vec<PullRequest> {
    let entry = |link: &Value, title: Option<&str>| -> Option<PullRequest> {
        let number = link["number"].as_u64()?;
        Some(PullRequest {
            number,
            title: title.map(str::to_owned),
            references: text(link, "repository")
                .map(|repository| format!("{repository}#{number}"))
                .into_iter()
                .chain(text(link, "url").map(str::to_owned))
                .collect(),
        })
    };
    let host = |link: &Value| {
        let url = url::Url::parse(text(link, "url")?).ok()?;
        Some((url.host_str()?.to_owned(), url.port()))
    };
    let branch = &thread["branchPullRequest"];
    let links = thread["pullRequests"]
        .as_array()
        .filter(|links| !links.is_empty());
    let Some(links) = links else {
        return [branch, &thread["linkedPullRequest"]]
            .into_iter()
            .filter_map(|link| entry(link, None))
            .collect();
    };
    let repository = |link: &Value| text(link, "repository").map(str::to_lowercase);
    // The synced link carries the title, so the same one from the branch would only shadow it.
    let synced = links.iter().find(|link| {
        host(branch).is_some()
            && link["number"] == branch["number"]
            && repository(link) == repository(branch)
            && host(link) == host(branch)
    });
    let mut newest: Vec<_> = links
        .iter()
        .filter(|link| link["source"] != "stack-dismissed")
        .collect();
    newest.sort_by_key(|link| {
        std::cmp::Reverse(at(&link["snapshot"], "updatedAt").or_else(|| at(link, "linkedAt")))
    });
    let mut found: Vec<_> = entry(branch, None)
        .filter(|_| synced.is_none())
        .into_iter()
        .collect();
    for (index, link) in newest.into_iter().enumerate() {
        // A triage thread linked to dozens would match almost any word by title.
        let title = text(&link["snapshot"], "title").filter(|_| index < 3);
        let Some(mut entry) = entry(link, title) else {
            continue;
        };
        if synced.is_some_and(|synced| std::ptr::eq(synced, link)) && link["url"] != branch["url"] {
            entry
                .references
                .extend(text(branch, "url").map(str::to_owned));
        }
        found.push(entry);
    }
    found
}
