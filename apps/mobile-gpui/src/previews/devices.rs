//! The simulators and emulators that a server shows in one thread.
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub host: String,
    pub id: String,
    pub ios: bool,
    /// The device's own name, if the server knows it.
    pub name: Option<String>,
    pub note: String,
    /// Its host can only stream it in one way.
    pub simlock: bool,
}

impl Device {
    pub fn is(&self, other: &Self) -> bool {
        self.host == other.host && self.id == other.id
    }
}

fn list<'a>(state: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    state[key].as_array().into_iter().flatten()
}

pub fn hosts(state: &Value) -> impl Iterator<Item = &Value> {
    ["hosts", "easHosts", "simlockHosts"]
        .into_iter()
        .flat_map(|key| list(state, key))
}

pub fn of_thread(state: &Value, thread: &str) -> Vec<Device> {
    list(state, "sessions")
        .filter(|session| session["threadId"] == thread)
        .filter_map(|session| {
            let host = session["hostId"].as_str()?;
            let id = session["deviceId"].as_str()?;
            let device = list(state, "devices")
                .find(|device| device["hostId"] == host && device["id"] == id);
            let machine = hosts(state).find(|machine| machine["id"] == host);
            let part = |value: Option<&Value>, key: &str| {
                value
                    .and_then(|value| value[key].as_str())
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned)
            };
            let note = [part(device, "version"), part(machine, "label")];
            Some(Device {
                host: host.to_owned(),
                id: id.to_owned(),
                ios: session["platform"] == "ios",
                name: part(device, "name"),
                note: note.into_iter().flatten().collect::<Vec<_>>().join(" · "),
                simlock: machine.is_some_and(|machine| machine["kind"] == "simlock"),
            })
        })
        .collect()
}

/// The hosts that failed to start and can be asked to try again, with their labels.
pub fn failed_hosts(state: &Value) -> Vec<(&str, &str)> {
    if state["supportsHostRetry"] != true {
        return vec![];
    }
    hosts(state)
        .filter_map(|host| Some((host["id"].as_str()?, host["label"].as_str()?)))
        .filter(|(id, _)| state["hostStatuses"][*id]["status"] == "failed")
        .collect()
}

#[derive(Debug, PartialEq)]
pub struct Tool {
    pub installed: Vec<String>,
    pub required: String,
    pub running: Option<String>,
}

impl Tool {
    pub fn outdated(&self) -> bool {
        !self.installed.is_empty() && !self.installed.contains(&self.required)
    }
}

/// The versions of the device hub and of the agent's tools. None until the host was checked.
pub fn tools(host: &Value) -> Option<[Tool; 2]> {
    let tools = host["tools"].as_object()?;
    let read = |key: &str| {
        let tool = tools.get(key)?;
        Some(Tool {
            installed: list(tool, "installedVersions")
                .filter_map(|version| version.as_str().map(str::to_owned))
                .collect(),
            required: tool["requiredVersion"].as_str()?.to_owned(),
            running: tool["runningVersion"].as_str().map(str::to_owned),
        })
    };
    Some([read("hub")?, read("agent")?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_thread_shows_only_its_own_devices_and_tells_equal_serials_apart() {
        let state = json!({
            "sessions": [
                {"threadId":"a","hostId":"mac","deviceId":"emulator-5554","platform":"android"},
                {"threadId":"a","hostId":"linux","deviceId":"emulator-5554","platform":"android"},
                {"threadId":"b","hostId":"mac","deviceId":"x","platform":"ios"},
            ],
            "devices": [
                {"hostId":"linux","id":"emulator-5554","name":"Pixel 9","version":"16"},
            ],
            "hosts": [{"id":"mac","label":"Studio","kind":"local"}],
            "simlockHosts": [{"id":"linux","label":"Farm","kind":"simlock"}],
            "supportsHostRetry": true,
            "hostStatuses": {"linux":{"status":"failed"},"mac":{"status":"ready"}},
        });
        let shown = of_thread(&state, "a");
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].name, None);
        assert_eq!(shown[0].note, "Studio");
        assert_eq!(shown[1].name.as_deref(), Some("Pixel 9"));
        assert_eq!(shown[1].note, "16 · Farm");
        assert!(shown[1].simlock && !shown[0].is(&shown[1]));
        assert_eq!(failed_hosts(&state), [("linux", "Farm")]);
    }
}
