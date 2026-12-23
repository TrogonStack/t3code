//! Earlier replies that stay outside a folded turn, as `turnFoldReplies.ts` picks them.

use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};

#[derive(Clone, Copy)]
pub struct Reply<'a> {
    pub id: &'a str,
    pub text: &'a str,
    pub phase: Phase,
    /// Sent on its own while the turn went on.
    pub later: bool,
}

pub enum Step<'a> {
    Reply(Reply<'a>),
    Steer,
    Answer,
    Pause,
    Thought,
    Tool(&'a str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Unknown,
    Commentary,
    Final,
}

fn regex(source: &str) -> Regex {
    Regex::new(source).unwrap()
}

static RICH: LazyLock<Regex> = LazyLock::new(|| regex(r"(?m)^#{1,6}\s+\S|^```|^\|.+\|\s*$"));
static LISTED: LazyLock<Regex> = LazyLock::new(|| regex(r"(?m)^\s*(?:[-*+]|\d+\.)\s+\S"));
static QUESTION: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)(?:^|[._:/-])(?:askuserquestion|ask_question)$"));
static PAUSE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)(?:^|[._:/-])(?:askuserquestion|ask_question|request_secret)$"));
static CHORE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)(?:^|[._:/-])(?:watch_pull_request|unwatch_pull_request|link_pull_requests?|link_issue|t3_background_wait|taskstop|manage_task|t3_preview_close|preview_close|device_close|t3_thread_organize)$",
    )
});
static NARRATION: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)^(?:now )?(?:let me|i(?:['’]ll| will| am|['’]m) (?:now |going to )?(?:check|read|look|inspect|run|search|edit|update|fix|test|verify|start|open|create|write|build|investigate|fetch|pull|push|commit|wait|watch|review|compare|trace|find|grep|scan|query|continue|proceed|try|clean|kill|stop)|i(?:['’]m| am) (?:now |still |currently )?(?:checking|reading|looking|inspecting|running|searching|editing|updating|fixing|testing|verifying|starting|opening|creating|writing|building|investigating|fetching|pulling|pushing|committing|waiting|watching|reviewing|comparing|tracing|finding|grepping|scanning|querying|continuing|proceeding|trying|cleaning|killing|stopping))\b",
    )
});
static EXPLAINS: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)^(?:now )?let me\s+(?:just |briefly )?(?:take a (?:moment|second) to )?(?:know|be (?:clear|honest|direct|upfront|explicit)|summarize|explain|clarify|recap|answer|restate|reiterate)\b",
    )
});

const CHORES: usize = 4;
const ANSWER: usize = 180;

fn length(text: &str) -> usize {
    text.trim().encode_utf16().count()
}

fn narrates(text: &str) -> bool {
    let text = text.trim();
    length(text) < 320
        && !text.contains("\n\n")
        && !RICH.is_match(text)
        && !LISTED.is_match(text)
        && NARRATION.is_match(text)
        && !EXPLAINS.is_match(text)
}

fn thin(text: &str) -> bool {
    let text = text.trim();
    length(text) <= 260 && !RICH.is_match(text) && LISTED.find_iter(text).take(2).count() < 2
}

/// The reply reached by walking back past thoughts and whatever `skip` accepts.
fn before<'s, 'a>(
    steps: &'s [Step<'a>],
    at: usize,
    mut skip: impl FnMut(&Step<'a>) -> bool,
) -> Option<Reply<'a>> {
    let step = steps
        .get(..at)?
        .iter()
        .rev()
        .find(|step| !matches!(step, Step::Thought) && !skip(step))?;
    match step {
        Step::Reply(reply) => Some(*reply),
        _ => None,
    }
}

pub fn retained<'a>(steps: &[Step<'a>]) -> HashSet<&'a str> {
    let mut kept = HashSet::new();
    let mut last = None;
    for (at, step) in steps.iter().enumerate() {
        match step {
            Step::Reply(reply) if reply.later => {
                kept.insert(reply.id);
            }
            Step::Reply(reply) => last = Some((at, reply)),
            Step::Answer => {
                let reply = before(steps, at, |step| match step {
                    Step::Reply(reply) => reply.later,
                    Step::Tool(name) => QUESTION.is_match(name),
                    _ => false,
                });
                kept.extend(
                    reply
                        .filter(|reply| reply.phase != Phase::Commentary)
                        .map(|reply| reply.id),
                );
            }
            Step::Steer => {
                let mut paused = false;
                let reply = before(steps, at, |step| match step {
                    Step::Reply(reply) => reply.later,
                    Step::Pause | Step::Answer => {
                        paused = true;
                        true
                    }
                    Step::Tool(name) if PAUSE.is_match(name) => {
                        paused = true;
                        true
                    }
                    _ => false,
                });
                kept.extend(
                    reply
                        .filter(|reply| {
                            reply.phase != Phase::Commentary
                                && (paused || (length(reply.text) >= 120 && !narrates(reply.text)))
                        })
                        .map(|reply| reply.id),
                );
            }
            Step::Pause | Step::Thought | Step::Tool(_) => {}
        }
    }
    if let Some((at, last)) = last.filter(|(_, last)| thin(last.text)) {
        let mut chores = 0;
        let reply = before(steps, at, |step| match step {
            Step::Reply(reply) => reply.later || length(reply.text) < ANSWER,
            Step::Tool(name) if CHORE.is_match(name) => {
                chores += 1;
                chores <= CHORES
            }
            _ => false,
        });
        kept.extend(
            reply
                .filter(|reply| {
                    reply.phase == Phase::Unknown
                        && 2 * length(reply.text) >= 3 * length(last.text)
                        && !narrates(reply.text)
                })
                .map(|reply| reply.id),
        );
    }
    kept
}

/// The first reply to a steer, when the agent goes straight on to another one.
pub fn steered<'a>(steps: &[Step<'a>]) -> HashSet<&'a str> {
    let mut kept = HashSet::new();
    let mut steer = false;
    let mut first = None;
    for step in steps {
        let reply = match step {
            Step::Thought => continue,
            Step::Reply(reply) if reply.later => continue,
            Step::Reply(reply) => Some(reply.id),
            _ => None,
        };
        if reply.is_some() {
            kept.extend(first);
        }
        first = reply.filter(|_| std::mem::take(&mut steer));
        steer |= matches!(step, Step::Steer);
    }
    kept
}
