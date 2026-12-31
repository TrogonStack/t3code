use super::{Access, Event, Session, rpc};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::Instant;

const TIMEOUT: Duration = Duration::from_secs(20);
const FAILURE: &str = "Could not save usage access";

/// The answer for one agent that asked to read its usage.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub instance: String,
    pub driver: String,
    pub allowed: bool,
}

enum Step {
    /// A save replaces the whole instance, so it starts from the settings as they are now.
    Settings(String),
    Saves(Vec<String>),
}

struct Save {
    choices: Vec<Choice>,
    step: Step,
    error: Option<String>,
    deadline: Instant,
}

#[derive(Default)]
pub(super) struct Saves(Option<Save>);

pub(super) enum Reaction {
    Send(Vec<String>),
    Finished(Result<(), String>),
    Waiting,
}

impl Saves {
    pub(super) fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        epoch: u64,
        choices: Vec<Choice>,
    ) -> Result<String, String> {
        if epoch != access.epoch || !access.read || !access.providers_manage || self.0.is_some() {
            return Err(FAILURE.into());
        }
        let (id, frame) = rpc
            .request::<rpc::ServerGetConfig>(&json!({}))
            .map_err(|_| FAILURE)?;
        self.0 = Some(Save {
            choices,
            step: Step::Settings(id),
            error: None,
            deadline: Instant::now() + TIMEOUT,
        });
        Ok(frame)
    }

    pub(super) fn receive(&mut self, event: &Event, rpc: &mut Session) -> Option<Reaction> {
        let (id, result) = match event {
            Event::Done { request_id, value } => (request_id, Ok(value)),
            Event::Failed {
                request_id,
                message,
                ..
            } => (request_id, Err(message)),
            _ => return None,
        };
        let save = self.0.as_mut()?;
        match &mut save.step {
            Step::Settings(request) if request == id => {
                let Some(instances) = result
                    .ok()
                    .map(|config| &config["settings"]["providerInstances"])
                    .filter(|instances| instances.is_object())
                else {
                    self.0 = None;
                    return Some(Reaction::Finished(Err(FAILURE.into())));
                };
                let mut requests = Vec::new();
                let mut frames = Vec::new();
                for choice in &save.choices {
                    let Ok((id, frame)) =
                        rpc.request::<rpc::ServerUpdateSettings>(&mutation(instances, choice))
                    else {
                        save.error = Some(FAILURE.into());
                        continue;
                    };
                    requests.push(id);
                    frames.push(frame);
                }
                save.step = Step::Saves(requests);
                Some(Reaction::Send(frames))
            }
            Step::Saves(requests) => {
                let index = requests.iter().position(|request| request == id)?;
                requests.swap_remove(index);
                if let Err(message) = result {
                    save.error.get_or_insert_with(|| message.clone());
                }
                if !requests.is_empty() {
                    return Some(Reaction::Waiting);
                }
                let error = self.0.take()?.error;
                Some(Reaction::Finished(error.map_or(Ok(()), Err)))
            }
            Step::Settings(_) => None,
        }
    }

    pub(super) fn expire(&mut self, now: Instant) -> Option<Vec<String>> {
        let save = self.0.take_if(|save| save.deadline <= now)?;
        Some(match save.step {
            Step::Settings(id) => vec![id],
            Step::Saves(ids) => ids,
        })
    }
}

pub(super) fn failure() -> Result<(), String> {
    Err(FAILURE.into())
}

fn mutation(instances: &Value, choice: &Choice) -> Value {
    let mut instance = instances
        .get(&choice.instance)
        .filter(|instance| instance.is_object())
        .cloned()
        .unwrap_or_else(|| json!({ "driver": choice.driver }));
    instance["usageAccess"] = json!(if choice.allowed { "allowed" } else { "denied" });
    json!({
        "patch": {},
        "providerInstanceMutation": {
            "operation": "upsert",
            "instanceId": choice.instance,
            "instance": instance,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_keeps_every_other_field_of_the_agent() {
        let instances =
            json!({"work":{"driver":"codex","displayName":"Work","config":{"home":"x"}}});
        let choice = |instance: &str, allowed| Choice {
            instance: instance.into(),
            driver: "codex".into(),
            allowed,
        };
        assert_eq!(
            mutation(&instances, &choice("work", true))["providerInstanceMutation"]["instance"],
            json!({"driver":"codex","displayName":"Work","config":{"home":"x"},"usageAccess":"allowed"})
        );
        assert_eq!(
            mutation(&instances, &choice("codex", false))["providerInstanceMutation"]["instance"],
            json!({"driver":"codex","usageAccess":"denied"})
        );
    }
}
