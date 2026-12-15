//! Terminal metadata shared by the sidebar's running-terminal indicators.
//!
//! `subscribeTerminalMetadata` is environment-scoped, so callers key these snapshots by the
//! environment that produced them. Rows only need the thread and whether its terminal currently
//! has a running subprocess.

use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub thread_id: String,
    pub terminal_id: String,
    #[serde(default)]
    pub has_running_subprocess: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Snapshot {
        terminals: Vec<Summary>,
    },
    Upsert {
        terminal: Summary,
    },
    Remove {
        #[serde(rename = "threadId")]
        thread_id: String,
        #[serde(rename = "terminalId")]
        terminal_id: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    terminals: BTreeMap<(String, String), Summary>,
}

impl State {
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::Snapshot { terminals } => {
                self.terminals = terminals
                    .into_iter()
                    .map(|terminal| {
                        (
                            (terminal.thread_id.clone(), terminal.terminal_id.clone()),
                            terminal,
                        )
                    })
                    .collect();
            }
            Event::Upsert { terminal } => {
                self.terminals.insert(
                    (terminal.thread_id.clone(), terminal.terminal_id.clone()),
                    terminal,
                );
            }
            Event::Remove {
                thread_id,
                terminal_id,
            } => {
                self.terminals.remove(&(thread_id, terminal_id));
            }
        }
    }

    pub fn running_by_thread(&self) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for terminal in self.terminals.values() {
            if terminal.has_running_subprocess {
                *counts.entry(terminal.thread_id.clone()).or_insert(0) += 1;
            }
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_upsert_and_remove_update_thread_counts() {
        let mut state = State::default();
        state.apply(
            serde_json::from_value(serde_json::json!({
                "type": "snapshot",
                "terminals": [
                    {"threadId": "thread", "terminalId": "one", "hasRunningSubprocess": true},
                    {"threadId": "thread", "terminalId": "idle", "hasRunningSubprocess": false}
                ]
            }))
            .expect("terminal metadata snapshot"),
        );
        assert_eq!(state.running_by_thread().get("thread"), Some(&1));
        state.apply(Event::Upsert {
            terminal: Summary {
                thread_id: "thread".into(),
                terminal_id: "two".into(),
                has_running_subprocess: true,
            },
        });
        assert_eq!(state.running_by_thread().get("thread"), Some(&2));
        state.apply(
            serde_json::from_value(serde_json::json!({
                "type": "remove", "threadId": "thread", "terminalId": "one"
            }))
            .expect("terminal metadata removal"),
        );
        assert_eq!(state.running_by_thread().get("thread"), Some(&1));
    }
}
