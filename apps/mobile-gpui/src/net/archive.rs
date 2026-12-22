use super::*;
use crate::shell_model::timestamp_ms;
use std::collections::HashSet;

pub struct Item {
    pub id: String,
    pub title: String,
    pub branch: String,
    pub time: i64,
    pub pull_requests: Vec<crate::search::PullRequest>,
}

pub struct Group {
    pub id: String,
    pub title: String,
    pub root: String,
    pub items: Vec<Item>,
}

fn decode(snapshot: &Value, shell: &Shell) -> Option<Vec<Group>> {
    let mut by_project: HashMap<&str, Vec<Item>> = HashMap::new();
    let threads = snapshot["threads"].as_array()?;
    let hidden: HashSet<_> = threads
        .iter()
        .filter(|t| !shell.archive_visible(t))
        .filter_map(|t| t["id"].as_str())
        .collect();
    for t in threads {
        let Some(at) = t["archivedAt"].as_str() else {
            continue;
        };
        let id = t["id"].as_str()?;
        let lineage = &t["lineage"];
        if hidden.contains(id)
            || lineage["parentThreadId"]
                .as_str()
                .is_some_and(|p| hidden.contains(p))
        {
            continue;
        }
        by_project
            .entry(t["projectId"].as_str()?)
            .or_default()
            .push(Item {
                id: id.into(),
                title: t["title"].as_str()?.into(),
                branch: t["branch"].as_str().unwrap_or_default().into(),
                time: timestamp_ms(at).unwrap_or_default(),
                pull_requests: crate::shell_model::search_pull_requests(t),
            });
    }
    let mut groups = vec![];
    for p in snapshot["projects"].as_array()? {
        let id = p["id"].as_str()?;
        if let Some(items) = by_project.remove(id) {
            groups.push(Group {
                id: id.into(),
                title: p["title"].as_str()?.into(),
                root: p["workspaceRoot"].as_str().unwrap_or_default().into(),
                items,
            });
        }
    }
    Some(groups)
}

pub enum Action {
    Load,
    Unarchive(String),
    Delete(String),
}
pub struct Request {
    pub epoch: u64,
    pub action: Action,
}
pub struct Reply {
    pub epoch: u64,
    pub result: Result<Option<Vec<Group>>, ()>,
}
impl Request {
    pub(super) fn failed(&self) -> Reply {
        Reply {
            epoch: self.epoch,
            result: Err(()),
        }
    }
}

#[derive(Default)]
pub(super) struct Calls {
    pending: Option<(String, Instant, Request)>,
    archived: HashSet<String>,
}

impl Calls {
    pub(super) fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        request: Request,
    ) -> Result<String, Reply> {
        if self.pending.is_some() || access.epoch != request.epoch || !access.read {
            return Err(request.failed());
        }
        let (id, frame) = match &request.action {
            Action::Load => {
                rpc.request::<rpc::OrchestrationGetArchivedShellSnapshot>(&Default::default())
            }
            Action::Unarchive(thread) | Action::Delete(thread) => {
                if !access.operate
                    || !self.archived.contains(thread)
                    || shell.has_live_thread(thread)
                {
                    return Err(request.failed());
                }
                let kind = if matches!(request.action, Action::Delete(_)) {
                    "thread.delete"
                } else {
                    "thread.unarchive"
                };
                let command = compose::new_id().map_err(|_| request.failed())?;
                rpc.request::<rpc::OrchestrationDispatchCommand>(
                    &json!({"type":kind,"commandId":command,"threadId":thread}),
                )
            }
        }
        .map_err(|_| request.failed())?;
        self.pending = Some((id, Instant::now() + Duration::from_secs(30), request));
        Ok(frame)
    }

    pub(super) fn expire(&mut self, now: Instant) -> Option<(String, Reply)> {
        let (id, _, request) = self.pending.take_if(|(_, deadline, _)| now >= *deadline)?;
        self.archived.clear();
        Some((id, request.failed()))
    }

    pub(super) fn receive(&mut self, event: &Event, shell: &Shell) -> Option<Reply> {
        let (id, value) = match event {
            Event::Done { request_id, value } => (request_id, Some(value)),
            Event::Failed { request_id, .. } => (request_id, None),
            _ => return None,
        };
        let (_, _, request) = self.pending.take_if(|(pending, _, _)| pending == id)?;
        self.archived.clear();
        let result = match request.action {
            Action::Load => value.and_then(|v| decode(v, shell)).map(|groups| {
                self.archived.extend(
                    groups
                        .iter()
                        .flat_map(|g| g.items.iter().map(|item| item.id.clone())),
                );
                Some(groups)
            }),
            _ => value.filter(|v| v["sequence"].is_u64()).map(|_| None),
        };
        Some(Reply {
            epoch: request.epoch,
            result: result.ok_or(()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_commands_require_current_visible_archived_threads_and_operate() {
        let mut rpc = Session::new();
        let mut shell = Shell::default();
        shell.set_inbox_settings(&json!({"hideTaggedThreads":true,"hiddenThreadTags":["hidden"]}));
        let mut calls = Calls::default();
        let mut access = Access {
            read: true,
            epoch: 5,
            ..Default::default()
        };
        let req = |action| Request { epoch: 5, action };
        let frame = calls
            .start(&mut rpc, access, &shell, req(Action::Load))
            .ok()
            .unwrap();
        let frame: Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(frame["tag"], "orchestration.getArchivedShellSnapshot");
        let snapshot = json!({"projects":[{"id":"p","title":"Project"}],"threads":[
            {"id":"a","projectId":"p","title":"A","archivedAt":"2026-01-01T00:00:00Z"},
            {"id":"b","projectId":"p","title":"B","archivedAt":"2026-01-01T00:00:00Z","tags":["hidden"]},
            {"id":"c","projectId":"p","title":"C","archivedAt":null}
        ]});
        let reply = calls
            .receive(
                &Event::Done {
                    request_id: frame["id"].as_str().unwrap().into(),
                    value: snapshot,
                },
                &shell,
            )
            .unwrap();
        assert_eq!(reply.result.unwrap().unwrap()[0].items.len(), 1);
        assert!(
            calls
                .start(&mut rpc, access, &shell, req(Action::Delete("a".into())))
                .is_err()
        );
        access.operate = true;
        assert!(
            calls
                .start(&mut rpc, access, &shell, req(Action::Delete("b".into())))
                .is_err()
        );
        let frame = calls
            .start(&mut rpc, access, &shell, req(Action::Unarchive("a".into())))
            .ok()
            .unwrap();
        let frame: Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(frame["payload"]["type"], "thread.unarchive");
        assert_eq!(frame["payload"]["threadId"], "a");
    }
}
