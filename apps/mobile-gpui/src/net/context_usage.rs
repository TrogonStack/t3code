use super::queue::array;
use super::*;
use crate::environment_settings::Provider;
use crate::shell_model::at;
use std::collections::HashSet;

const MIN_TOKENS: u64 = 200_000;
// Claude keeps a prompt cached for an hour; this adds some slack.
const FALLBACK_TTL_MS: i64 = 70 * 60_000;

/// The size of the conversation an idle thread would resume.
#[derive(Clone, Debug, PartialEq)]
pub struct Resting {
    pub tokens: u64,
    pub updated_ms: i64,
    pub ttl_ms: i64,
    pub ran_on: Option<String>,
}

impl Resting {
    /// The tokens a send would compact first, once the provider's cache of them has expired.
    pub fn compacts(
        &self,
        instance: &str,
        providers: &[Provider],
        text: &str,
        now: i64,
    ) -> Option<u64> {
        let find = |instance: &str| providers.iter().find(|p| p.instance == instance);
        let target = find(instance)?;
        let hands_off = self
            .ran_on
            .as_deref()
            .filter(|from| *from != instance)
            .is_some_and(|from| {
                find(from).is_none_or(|source| {
                    source.continuation.is_none()
                        || source.driver != target.driver
                        || source.continuation != target.continuation
                })
            });
        let typed = text
            .get(..8)
            .is_some_and(|start| start.eq_ignore_ascii_case("/compact"))
            && text[8..].chars().next().is_none_or(char::is_whitespace);
        (target.driver == "claudeAgent"
            && target.compacts_idle
            && !hands_off
            && !typed
            && now - self.updated_ms >= self.ttl_ms)
            .then_some(self.tokens)
    }
}

#[derive(Clone)]
struct Usage {
    tokens: u64,
    updated_ms: i64,
    ttl_ms: Option<i64>,
}

impl Usage {
    fn read(v: &Value) -> Option<Self> {
        Some(Self {
            tokens: v["usedTokens"].as_u64()?,
            updated_ms: at(v, "updatedAt")?,
            ttl_ms: v["promptCacheTtlMs"].as_i64(),
        })
    }
}

struct Turn {
    id: String,
    thread: Option<String>,
    attempt: Option<String>,
    usage: Usage,
}

struct Run {
    ordinal: u64,
    started: bool,
    rolled_back: bool,
    instance: Option<String>,
}

#[derive(Default)]
pub(super) struct Ledger {
    thread: Option<String>,
    active: Option<String>,
    threads: HashMap<String, Usage>,
    turns: Vec<Turn>,
    runs: HashMap<String, Run>,
    attempts: HashMap<String, String>,
    compaction: Option<(Option<String>, Usage)>,
    forked: Option<Usage>,
    dismissed: bool,
}

fn owned(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

fn declines_for_good(request: &Value) -> bool {
    static QUESTION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^This session is (\d+h \d+m|\d+m) old and uses \d{1,3}(?:,\d{3})* tokens\. Compact it before continuing\?$").unwrap()
    });
    request["kind"] == "user_input"
        && request["status"] == "resolved"
        && request["answers"].as_object().is_some_and(|answers| {
            answers.iter().any(|(question, answer)| {
                answer == "Don't ask again" && QUESTION.is_match(question)
            })
        })
}

impl Ledger {
    pub(super) fn open(projection: &Value) -> Self {
        let thread = &projection["thread"];
        let from = &thread["forkedFrom"];
        let forked = array(projection, "contextTransfers").find(|transfer| {
            from["type"] == "run"
                && transfer["type"] == "fork"
                && transfer["targetThreadId"] == thread["id"]
                && transfer["sourceThreadId"] == from["threadId"]
                && transfer["sourcePoint"]["runId"] == from["runId"]
                && transfer["sourceProviderInstanceId"] == thread["modelSelection"]["instanceId"]
                && (transfer["status"] == "pending"
                    || transfer["resolution"]["strategy"] == "native_fork")
        });
        let mut ledger = Self {
            thread: owned(&thread["id"]),
            forked: forked.and_then(|transfer| Usage::read(&transfer["sourceTokenUsage"])),
            ..Self::default()
        };
        for attempt in array(projection, "attempts") {
            ledger.observe("run-attempt.updated", attempt);
        }
        ledger
    }

    pub(super) fn activate(&mut self, thread: &Value) {
        self.active = owned(&thread["activeProviderThreadId"]);
    }

    /// Whether the change could move the size of the conversation.
    pub(super) fn observe(&mut self, kind: &str, v: &Value) -> bool {
        let Some(id) = v["id"].as_str() else {
            return false;
        };
        match kind {
            "run.created" | "run.updated" => {
                self.runs.insert(
                    id.into(),
                    Run {
                        ordinal: v["ordinal"].as_u64().unwrap_or(0),
                        started: !v["startedAt"].is_null()
                            || (v["status"] == "starting" && !v["contextHandoffId"].is_null()),
                        rolled_back: v["status"] == "rolled_back",
                        instance: owned(&v["modelSelection"]["instanceId"]),
                    },
                );
            }
            "run-attempt.created" | "run-attempt.updated" => {
                let Some(run) = owned(&v["runId"]) else {
                    return false;
                };
                self.attempts.insert(id.into(), run);
            }
            "runtime-request.updated" => self.dismissed |= declines_for_good(v),
            "provider-thread.created" | "provider-thread.updated" => {
                let placeholder = v["status"] == "not_loaded"
                    && ["firstRunOrdinal", "nativeThreadRef", "providerSessionId"]
                        .iter()
                        .all(|key| v[key].is_null());
                let shared = v["appThreadId"]
                    .as_str()
                    .is_some_and(|app| self.thread.as_deref() != Some(app));
                if !placeholder && !shared {
                    self.active = Some(id.into());
                }
                match (v["contextUsage"]["usedTokens"].as_u64(), at(v, "updatedAt")) {
                    (Some(tokens), Some(updated_ms)) => {
                        let usage = Usage {
                            tokens,
                            updated_ms,
                            ttl_ms: None,
                        };
                        self.threads.insert(id.into(), usage);
                    }
                    _ => {
                        self.threads.remove(id);
                    }
                }
            }
            "provider-turn.updated" => {
                let Some(usage) = Usage::read(&v["tokenUsage"]) else {
                    return false;
                };
                let turn = Turn {
                    id: id.into(),
                    thread: owned(&v["providerThreadId"]),
                    attempt: owned(&v["runAttemptId"]),
                    usage,
                };
                match self.turns.iter_mut().find(|known| known.id == id) {
                    Some(known) => *known = turn,
                    None => self.turns.push(turn),
                }
            }
            "turn-item.updated" => {
                if v["type"] != "compaction" || v["status"] != "completed" {
                    return false;
                }
                let Some(updated_ms) = at(v, "completedAt").or_else(|| at(v, "updatedAt")) else {
                    return false;
                };
                if self
                    .compaction
                    .as_ref()
                    .is_some_and(|(_, known)| known.updated_ms > updated_ms)
                {
                    return false;
                }
                let usage = Usage {
                    tokens: v["afterTokenCount"].as_u64().unwrap_or(0),
                    updated_ms,
                    ttl_ms: None,
                };
                self.compaction = Some((owned(&v["providerThreadId"]), usage));
            }
            _ => return false,
        }
        true
    }

    pub(super) fn resting(&self) -> Option<Resting> {
        if self.dismissed {
            return None;
        }
        let rewound: HashSet<&str> = self
            .attempts
            .iter()
            .filter(|(_, run)| self.runs.get(*run).is_some_and(|run| run.rolled_back))
            .map(|(attempt, _)| attempt.as_str())
            .collect();
        let resumed = self.active.as_ref().and_then(|id| self.threads.get(id));
        let turn = self
            .turns
            .iter()
            .filter(|turn| {
                turn.thread == self.active
                    && turn
                        .attempt
                        .as_deref()
                        .is_none_or(|attempt| !rewound.contains(attempt))
            })
            .map(|turn| &turn.usage)
            .max_by_key(|usage| usage.updated_ms);
        let live = turn.or(self.forked.as_ref().filter(|_| resumed.is_none()));
        let mut usage = live.or(resumed).cloned();
        if let Some((thread, after)) = &self.compaction
            && (thread.is_none() || self.active.is_none() || *thread == self.active)
            && usage
                .as_ref()
                .is_none_or(|usage| after.updated_ms > usage.updated_ms)
        {
            usage = Some(after.clone());
        }
        let usage = usage.filter(|usage| usage.tokens >= MIN_TOKENS)?;
        Some(Resting {
            tokens: usage.tokens,
            updated_ms: usage.updated_ms,
            ttl_ms: live
                .and_then(|usage| usage.ttl_ms)
                .unwrap_or(FALLBACK_TTL_MS),
            ran_on: self
                .runs
                .values()
                .filter(|run| run.started && !run.rolled_back)
                .max_by_key(|run| run.ordinal)
                .and_then(|run| run.instance.clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Value {
        json!({"kind":"snapshot","snapshotSequence":1,"projection":{
            "thread":{"id":"t","activeProviderThreadId":"native"},
            "runs":[{"id":"r","ordinal":1,"status":"completed","startedAt":"2026-01-01T00:00:00Z",
                "modelSelection":{"instanceId":"claude"}}],
            "attempts":[{"id":"a","runId":"r"}],
            "providerThreads":[{"id":"native","appThreadId":"t","status":"idle","nativeThreadRef":{}}],
            "providerTurns":[{"id":"p","providerThreadId":"native","runAttemptId":"a","status":"completed",
                "tokenUsage":{"usedTokens":240_000,"updatedAt":"2026-01-01T00:00:00Z","promptCacheTtlMs":300_000}}]
        }})
    }

    fn after(kind: &str, payload: Value) -> Option<Resting> {
        let mut projection = queue::Projection::default();
        projection.apply(&snapshot()).unwrap();
        projection
            .apply(&json!({"kind":"event","sequence":2,"event":{"type":kind,"payload":payload}}))
            .unwrap()
            .resting
            .clone()
    }

    #[test]
    fn a_large_conversation_compacts_only_once_its_cache_expires() {
        let mut projection = queue::Projection::default();
        let state = projection.apply(&snapshot()).unwrap();
        let resting = state.resting.as_ref().unwrap();
        let config = json!({"providers":[
            {"instanceId":"claude","driver":"claudeAgent","slashCommands":[{"name":"compact"}]},
            {"instanceId":"codex","driver":"codex","slashCommands":[{"name":"compact"}]}
        ],"settings":{}});
        let providers = crate::environment_settings::Info::decode(&config).providers;
        let expired = resting.updated_ms + 300_000;
        let offered =
            |instance, text, now| resting.compacts(instance, &providers, text, now).is_some();
        assert!(offered("claude", "go on", expired));
        assert!(offered("claude", "/compactor", expired));
        assert!(!offered("claude", "go on", expired - 1));
        assert!(!offered("claude", "/compact keep the plan", expired));
        assert!(!offered("codex", "go on", expired));
    }

    #[test]
    fn later_changes_shrink_or_hide_the_resting_conversation() {
        let compaction = |tokens: u64| {
            json!({"id":"c","type":"compaction","status":"completed","providerThreadId":"native",
                "completedAt":"2026-01-01T01:00:00Z","afterTokenCount":tokens})
        };
        assert_eq!(after("turn-item.updated", compaction(30_000)), None);
        assert_eq!(
            after("turn-item.updated", compaction(210_000)).map(|resting| resting.tokens),
            Some(210_000)
        );
        let run = |id: &str, status: &str| json!({"id":id,"ordinal":1,"status":status,"startedAt":"2026-01-01T00:00:00Z"});
        assert_eq!(after("run.updated", run("r", "rolled_back")), None);
        assert_eq!(after("run.created", run("next", "running")), None);
        let answered = json!({"id":"q","kind":"user_input","status":"resolved","answers":{
            "This session is 2h 5m old and uses 240,000 tokens. Compact it before continuing?":"Don't ask again"
        }});
        assert_eq!(after("runtime-request.updated", answered), None);
    }

    #[test]
    fn the_reply_leaves_after_the_server_takes_the_compaction() {
        let start = |calls: &mut Calls| {
            let mut shell = Shell::default();
            shell.apply(&json!({"kind":"snapshot","snapshot":{"threads":[{"id":"t"}]}}));
            let access = Access {
                read: true,
                operate: true,
                ..Default::default()
            };
            let destination = Destination::Reply {
                id: "t".into(),
                queue: false,
                fresh: false,
                compact: true,
                files: vec![],
                context: vec![],
                model: None,
                runtime: None,
                ticket: None,
            };
            let frames = calls
                .send(
                    &mut Session::new(),
                    &shell,
                    access,
                    Some("t"),
                    destination,
                    "go on",
                )
                .unwrap();
            assert_eq!(frames.len(), 1);
            serde_json::from_str::<Value>(&frames[0]).unwrap()
        };
        let mut calls = Calls::default();
        let first = start(&mut calls);
        let id = first["id"].as_str().unwrap();
        assert_eq!(first["payload"]["text"], "/compact");
        assert_eq!(first["payload"]["idleCompaction"], "onReturn");
        let reply: Value = serde_json::from_str(&calls.after_compaction(id).unwrap()).unwrap();
        assert_eq!(reply["payload"]["text"], "go on");
        assert_eq!(
            reply["payload"]["dispatchMode"]["type"],
            "queue_after_active"
        );
        assert!(calls.after_compaction(id).is_none());

        let mut refused = Calls::default();
        let first = start(&mut refused);
        let id = first["id"].as_str().unwrap();
        assert!(matches!(
            refused.complete(id, Err("no")),
            Some(Update::Sent(Err(_)))
        ));
        assert!(refused.write.is_none());
    }
}
