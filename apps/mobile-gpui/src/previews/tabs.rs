//! The browser tabs the server keeps for one thread.
use serde_json::Value;
use std::collections::HashMap;

const ZOOM: [f64; 17] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0,
];

/// The sizes a tab can take: the menu label, the preset, its name, width and height.
pub const DEVICES: [(&str, &str, &str, u32, u32); 2] = [
    ("Phone ({device})", "iphone-se", "iPhone SE", 375, 667),
    ("Tablet ({device})", "ipad-mini", "iPad Mini", 768, 1024),
];

/// The next zoom step from here. A zoom that is not a step counts as the usual size.
pub fn zoom(current: f64, step: isize) -> f64 {
    let at = ZOOM
        .iter()
        .position(|level| (level - current).abs() < 0.001)
        .unwrap_or(7);
    let next = at.saturating_add_signed(step).min(ZOOM.len() - 1);
    ZOOM.get(next).copied().unwrap_or(1.)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tab {
    pub id: String,
    /// Empty while the tab has opened nothing yet.
    pub url: String,
    pub title: String,
    /// The page loaded, so what it shows is what the address names.
    pub loaded: bool,
    pub can_go_back: bool,
    pub viewport: String,
    pub scheme: String,
    pub zoom: f64,
    /// Someone asked for this tab to be shown, and which time that was.
    pub reveal: Option<Option<String>>,
    updated: String,
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

impl Tab {
    /// Only tabs the server itself runs can be streamed here.
    fn read(value: &Value, thread: &str) -> Option<Self> {
        if value["threadId"] != thread || value["runtime"] != "server" {
            return None;
        }
        let status = &value["navStatus"];
        let viewport = &value["viewport"];
        Some(Self {
            id: value["tabId"].as_str()?.to_owned(),
            url: text(&status["url"]),
            title: text(&status["title"]).trim().to_owned(),
            loaded: status["_tag"] == "Success",
            can_go_back: value["canGoBack"] == true,
            viewport: match viewport["_tag"].as_str() {
                Some("preset") => text(&viewport["presetId"]),
                Some("freeform") => "freeform".into(),
                _ => "fill".into(),
            },
            scheme: value["colorScheme"].as_str().unwrap_or("system").to_owned(),
            zoom: value["zoomFactor"].as_f64().unwrap_or(1.),
            reveal: (value["reveal"] == true)
                .then(|| value["revealRequest"]["id"].as_str().map(str::to_owned)),
            updated: text(&value["updatedAt"]),
        })
    }

    /// Its title, else its host. Empty for a tab that has opened nothing.
    pub fn name(&self) -> String {
        if self.title.is_empty() && !self.url.is_empty() {
            super::address::host(&self.url)
        } else {
            self.title.clone()
        }
    }
}

#[derive(Default)]
pub struct Tabs {
    thread: String,
    server: String,
    revision: u64,
    pub list: Vec<Tab>,
    pub loaded: bool,
    /// Changes that arrived before the first list.
    early: Vec<Value>,
}

/// What a change means for whoever watches the tabs.
#[derive(Debug, PartialEq)]
pub enum Change {
    None,
    Tabs,
    /// The server started over, so the list has to be read again.
    Restarted,
}

impl Tabs {
    pub fn new(thread: &str) -> Self {
        Self {
            thread: thread.to_owned(),
            ..Self::default()
        }
    }

    pub fn latest(&self) -> Option<&Tab> {
        self.list.iter().max_by(|a, b| a.updated.cmp(&b.updated))
    }

    pub fn find(&self, id: &str) -> Option<&Tab> {
        self.list.iter().find(|tab| tab.id == id)
    }

    pub fn listed(&mut self, answer: &Value) {
        self.server = text(&answer["serverEpoch"]);
        self.revision = answer["revision"].as_u64().unwrap_or(0);
        self.list = answer["sessions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|session| Tab::read(session, &self.thread))
            .collect();
        self.loaded = true;
        for event in std::mem::take(&mut self.early) {
            if event["serverEpoch"] == self.server.as_str() {
                self.receive(event);
            }
        }
    }

    pub fn receive(&mut self, event: Value) -> Change {
        if !self.loaded {
            self.early.push(event);
            return Change::None;
        }
        if event["serverEpoch"]
            .as_str()
            .is_some_and(|server| server != self.server)
        {
            self.loaded = false;
            self.early.push(event);
            return Change::Restarted;
        }
        let revision = event["revision"].as_u64().unwrap_or(0);
        if revision <= self.revision {
            return Change::None;
        }
        self.revision = revision;
        if event["threadId"] != self.thread.as_str() {
            return Change::None;
        }
        let Some(id) = event["tabId"].as_str() else {
            return Change::None;
        };
        let at = self.list.iter().position(|tab| tab.id == id);
        match event["type"].as_str() {
            Some("closed") => {
                if let Some(at) = at {
                    self.list.remove(at);
                }
            }
            Some("failed") => {
                let Some(tab) = at.and_then(|at| self.list.get_mut(at)) else {
                    return Change::None;
                };
                tab.url = text(&event["url"]);
                tab.title = text(&event["title"]).trim().to_owned();
                tab.loaded = false;
                if let Some(back) = event["canGoBack"].as_bool() {
                    tab.can_go_back = back;
                }
            }
            _ => match (Tab::read(&event["snapshot"], &self.thread), at) {
                (Some(tab), Some(at)) => {
                    if let Some(old) = self.list.get_mut(at) {
                        *old = tab;
                    }
                }
                (Some(tab), None) => self.list.push(tab),
                (None, _) => return Change::None,
            },
        }
        Change::Tabs
    }
}

/// Tells a tab that was just revealed from those that were there before.
#[derive(Default)]
pub struct Reveals {
    known: Option<HashMap<String, Option<String>>>,
}

impl Reveals {
    /// The tab to show for this list, if it reveals one the lists before did not.
    pub fn next(&mut self, list: &[Tab]) -> Option<String> {
        let now = list
            .iter()
            .map(|tab| (tab.id.clone(), tab.reveal.clone().flatten()))
            .collect();
        let before = self.known.replace(now)?;
        list.iter()
            .rev()
            .find(|tab| match &tab.reveal {
                Some(Some(request)) => before
                    .get(&tab.id)
                    .is_none_or(|seen| seen.as_ref() != Some(request)),
                Some(None) => !before.contains_key(&tab.id),
                None => false,
            })
            .map(|tab| tab.id.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session(tab: &str, updated: &str) -> Value {
        json!({"threadId":"a","tabId":tab,"runtime":"server","updatedAt":updated,
            "navStatus":{"_tag":"Success","url":"http://localhost:3000/","title":" "}})
    }

    #[test]
    fn tabs_follow_the_server_and_ignore_what_is_older_than_the_list() {
        let mut tabs = Tabs::new("a");
        let opened = |tab: &str, revision: u64, server: &str| {
            json!({"type":"opened","threadId":"a","tabId":tab,
            "serverEpoch":server,"revision":revision,"snapshot":session(tab, "2")})
        };
        assert_eq!(tabs.receive(opened("old", 3, "s")), Change::None);
        assert_eq!(tabs.receive(opened("new", 5, "s")), Change::None);
        let mut other = session("window", "9");
        other["runtime"] = json!("desktop");
        tabs.listed(
            &json!({"serverEpoch":"s","revision":4,"sessions":[session("one","1"), other]}),
        );
        let ids = |tabs: &Tabs| tabs.list.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&tabs), ["one", "new"]);
        assert_eq!(tabs.latest().map(|tab| tab.id.as_str()), Some("new"));
        assert_eq!(tabs.list[0].name(), "localhost:3000");

        let mut closed =
            json!({"type":"closed","threadId":"b","tabId":"one","serverEpoch":"s","revision":6});
        assert_eq!(tabs.receive(closed.clone()), Change::None);
        closed["threadId"] = json!("a");
        closed["revision"] = json!(7);
        assert_eq!(tabs.receive(closed), Change::Tabs);
        assert_eq!(ids(&tabs), ["new"]);
        assert_eq!(tabs.receive(opened("x", 1, "t")), Change::Restarted);
        assert!(!tabs.loaded);
    }

    #[test]
    fn only_a_tab_revealed_after_the_first_list_pops_up() {
        let tab = |id: &str, reveal| Tab {
            id: id.into(),
            reveal,
            ..Tab::default()
        };
        let asked = |request: &str| Some(Some(request.to_owned()));
        let mut reveals = Reveals::default();
        assert_eq!(reveals.next(&[tab("a", asked("1"))]), None);
        assert_eq!(reveals.next(&[tab("a", asked("1"))]), None);
        assert_eq!(reveals.next(&[tab("a", asked("2"))]), Some("a".into()));
        let list = [tab("a", asked("2")), tab("b", Some(None))];
        assert_eq!(reveals.next(&list), Some("b".into()));
        assert_eq!(reveals.next(&list), None);
    }

    #[test]
    fn zoom_steps_stop_at_both_ends() {
        assert_eq!(zoom(1., 1), 1.1);
        assert_eq!(zoom(0.25, -1), 0.25);
        assert_eq!(zoom(5., 1), 5.);
        assert_eq!(zoom(0.42, -1), 0.9);
    }
}
