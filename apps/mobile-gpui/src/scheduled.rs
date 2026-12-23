use crate::net::Access;
use crate::rpc::{self, Event, Session};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    pub prompt: String,
    pub project_id: String,
    pub model_selection: Value,
    pub workspace_strategy: Value,
    pub schedule: Value,
    pub thread_id: Option<String>,
    pub thread_mode: Option<String>,
    pub enabled: bool,
    pub runtime_mode: String,
    pub interaction_mode: String,
    pub creation_source: String,
    pub updated_at: String,
    pub next_run_at: Option<String>,
    pub last_run_status: String,
    pub last_run_error: Option<String>,
    pub blocked_by_policy: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub tasks: Vec<Task>,
    pub time_zone: Option<String>,
}

pub enum Request {
    Watch {
        epoch: u64,
        generation: u64,
    },
    Close,
    Save {
        epoch: u64,
        generation: u64,
        payload: Value,
    },
}

pub enum Reply {
    Report(u64, Result<Report, &'static str>),
    Saved(u64, Result<(), &'static str>),
}

#[derive(Default)]
pub struct Calls {
    watch: Option<(String, u64)>,
    save: Option<(String, u64, Option<String>)>,
}

impl Calls {
    pub fn send(
        &mut self,
        rpc: &mut Session,
        access: Access,
        request: Request,
    ) -> (Vec<String>, Option<Reply>) {
        let mut frames = Vec::new();
        if !matches!(request, Request::Save { .. })
            && let Some((id, _)) = self.watch.take()
        {
            frames.push(rpc.interrupt(&id));
        }
        let error = match request {
            Request::Close => None,
            Request::Watch { epoch, generation } => {
                if access.read
                    && access.epoch == epoch
                    && let Ok((id, frame)) = rpc.request::<rpc::SubscribeScheduledTasks>(&json!({}))
                {
                    self.watch = Some((id, generation));
                    frames.push(frame);
                    None
                } else {
                    Some(Reply::Report(
                        generation,
                        Err("Unable to read scheduled tasks."),
                    ))
                }
            }
            Request::Save {
                epoch,
                generation,
                payload,
            } => {
                if access.read
                    && access.operate
                    && access.epoch == epoch
                    && self
                        .watch
                        .as_ref()
                        .is_some_and(|(_, current)| *current == generation)
                    && self.save.is_none()
                    && let Ok((id, frame)) = rpc.request::<rpc::ScheduledTasksUpsert>(&payload)
                {
                    self.save = Some((id, generation, payload["id"].as_str().map(String::from)));
                    frames.push(frame);
                    None
                } else {
                    Some(Reply::Saved(
                        generation,
                        Err("Cannot save this task on this connection."),
                    ))
                }
            }
        };
        (frames, error)
    }

    pub fn receive(&mut self, event: &Event) -> Option<Reply> {
        let (id, result) = match event {
            Event::Item { request_id, value } => {
                let (watch, generation) = self.watch.as_ref()?;
                if watch != request_id {
                    return None;
                }
                let report =
                    serde_json::from_value(value.clone()).map_err(|_| "Unsupported task data.");
                return Some(Reply::Report(*generation, report));
            }
            Event::Done { request_id, value } => (request_id, Some(value)),
            Event::Failed { request_id, .. } => (request_id, None),
            _ => return None,
        };
        if let Some((_, generation)) = self.watch.take_if(|(watch, _)| watch == id) {
            return Some(Reply::Report(
                generation,
                Err("Scheduled tasks are unavailable."),
            ));
        }
        let (_, generation, expected) = self.save.take_if(|(save, _, _)| save == id)?;
        let saved = result
            .and_then(|value| value["task"]["id"].as_str())
            .filter(|id| !id.is_empty() && expected.as_deref().is_none_or(|old| old == *id))
            .map(|_| ())
            .ok_or("Could not save this task. Check permissions and schedule.");
        Some(Reply::Saved(generation, saved))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_subscription_can_save_on_a_writable_connection() {
        let mut rpc = Session::new();
        let mut calls = Calls::default();
        let access = Access {
            read: true,
            operate: true,
            epoch: 4,
            ..Default::default()
        };
        let (frames, _) = calls.send(
            &mut rpc,
            access,
            Request::Watch {
                epoch: 4,
                generation: 8,
            },
        );
        assert_eq!(frames.len(), 1);
        let save = |epoch, generation| Request::Save {
            epoch,
            generation,
            payload: json!({"id":"a"}),
        };
        assert!(
            calls
                .send(
                    &mut rpc,
                    Access {
                        operate: false,
                        ..access
                    },
                    save(4, 8)
                )
                .0
                .is_empty()
        );
        assert!(calls.send(&mut rpc, access, save(3, 8)).0.is_empty());
        assert!(calls.send(&mut rpc, access, save(4, 7)).0.is_empty());
        let (frames, _) = calls.send(&mut rpc, access, save(4, 8));
        let frame: Value = serde_json::from_str(&frames[0]).unwrap();
        assert_eq!(frame["tag"], "scheduledTasks.upsert");
        assert!(calls.send(&mut rpc, access, save(4, 8)).0.is_empty());
        let unexpected = Event::Done {
            request_id: frame["id"].as_str().unwrap().into(),
            value: json!({"task":{"id":"b"}}),
        };
        assert!(matches!(
            calls.receive(&unexpected),
            Some(Reply::Saved(8, Err(_)))
        ));
        assert!(calls.send(&mut rpc, access, Request::Close).0[0].contains("Interrupt"));
        assert!(calls.send(&mut rpc, access, save(4, 8)).0.is_empty());
    }
}
