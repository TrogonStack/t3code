//! Which threads weigh down a machine that is out of memory or processor time.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strain {
    Memory,
    Processor,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Usage {
    Bytes(u64),
    Cores(f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Culprit {
    pub thread: String,
    pub strain: Strain,
    pub usage: Usage,
}

/// Empty unless the machine is severely short of memory or processor time.
fn culprits(pressure: &Value) -> Vec<Culprit> {
    let level = |key: &str| match pressure[key].as_str() {
        Some("severe") => 2,
        Some("elevated") => 1,
        _ => 0,
    };
    let (memory, cpu) = (level("memory"), level("cpu"));
    if memory.max(cpu) < 2 {
        return Vec::new();
    }
    let strain = if cpu > memory {
        Strain::Processor
    } else {
        Strain::Memory
    };
    pressure["heaviestAgents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|agent| {
            let bytes = Usage::Bytes(agent["memoryBytes"].as_f64()?.max(0.) as u64);
            Some(Culprit {
                thread: agent["threadId"].as_str()?.into(),
                strain,
                usage: match agent["cpuCores"].as_f64() {
                    Some(cores) if strain == Strain::Processor => Usage::Cores(cores),
                    _ => bytes,
                },
            })
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Watch {
    request: Option<String>,
    last: Vec<Culprit>,
}

impl Watch {
    /// The stream carries nothing else this client reads, so it opens only
    /// where the server measures pressure.
    pub(super) fn start(&mut self, rpc: &mut Session, config: &Value) -> Option<String> {
        if self.request.is_some() || config["environment"]["capabilities"]["hostPressure"] != true {
            return None;
        }
        let (id, frame) = rpc
            .request::<rpc::SubscribeServerConfig>(&json!({"hostPressure": true,
                "omitKeybindings": true, "workspaceSnapshotsOnDemand": true,
                "providerCatalogsOnDemand": true, "discoveryDeltas": true}))
            .ok()?;
        self.request = Some(id);
        Some(frame)
    }

    /// `Some(None)` for this stream's other news.
    pub(super) fn receive(&mut self, event: &Event) -> Option<Option<Vec<Culprit>>> {
        match event {
            Event::Item { request_id, value } if self.request.as_ref() == Some(request_id) => {
                let pressure = match value["type"].as_str() {
                    Some("hostPressureUpdated") => &value["payload"],
                    Some("snapshot" | "compactSnapshot") => &value["config"]["hostPressure"],
                    _ => return Some(None),
                };
                let next = culprits(pressure);
                Some((next != self.last).then(|| {
                    self.last.clone_from(&next);
                    next
                }))
            }
            Event::Failed { request_id, .. } | Event::Done { request_id, .. }
                if self.request.as_ref() == Some(request_id) =>
            {
                self.request = None;
                let had = !std::mem::take(&mut self.last).is_empty();
                Some(had.then(Vec::new))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_severe_strain_names_threads_and_memory_wins_a_tie() {
        let read = |memory: &str, cpu: &str| {
            culprits(&json!({"memory":memory,"cpu":cpu,"heaviestAgents":[
                {"threadId":"a","memoryBytes":2048,"cpuCores":3.5},
                {"threadId":"b","memoryBytes":1024,"cpuCores":null}]}))
        };
        assert!(read("elevated", "elevated").is_empty());
        let tie = read("severe", "severe");
        assert_eq!(tie[0].strain, Strain::Memory);
        assert_eq!(tie[0].usage, Usage::Bytes(2048));
        let cpu = read("elevated", "severe");
        assert_eq!(cpu[0].usage, Usage::Cores(3.5));
        assert_eq!(cpu[1].usage, Usage::Bytes(1024));
    }
}
