//! What one turn item shows in the work log. The wording and rules follow
//! `packages/client-runtime/src/work-log` and are computed once per item update.

pub mod command;
mod links;
mod logo;
mod plan;
mod text;
mod tools;

use super::Value;
pub use links::{Link, picture};
pub use logo::{Logo, Origin};
pub use plan::Plan;
pub use text::failure_text;
use text::{clean, clip, lines, one_line, paths, pretty, string, title_case};
pub use tools::Call;

const ROW: usize = 200;
const BODY: usize = 32_768;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Reasoning,
    Command,
    FileChange,
    FileSearch,
    WebSearch,
    Approval,
    Question,
    Tool,
    Subagent,
    Compaction,
    Handoff,
    Notification,
    Notice,
    Error,
    Interrupt,
    Update,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Running,
    Idle,
    Done,
    Failed,
    Stopped,
    Declined,
}

impl Stage {
    pub(crate) fn read(item: &Value) -> Self {
        match item["status"].as_str() {
            Some("completed") => Self::Done,
            Some("failed") => Self::Failed,
            Some("cancelled" | "interrupted") if item["toolNonExecutionKind"] == "declined" => {
                Self::Declined
            }
            Some("cancelled" | "interrupted") => Self::Stopped,
            Some("idle") => Self::Idle,
            _ => Self::Running,
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Failed => "Failed",
            Self::Declined => "Declined",
            Self::Stopped => "Stopped",
            Self::Done | Self::Idle => "Ran",
        }
    }
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Body {
    pub command: String,
    pub args: Vec<Arg>,
    /// Shown muted when there is no command or argument, and as Markdown for reasoning.
    pub text: String,
    pub output: String,
    pub output_json: bool,
    pub exit: Option<i64>,
    /// The server withheld the output until `getTurnItem` asks for it.
    pub omitted: bool,
    /// How many pictures the output holds, for `Asset::Output`.
    pub images: usize,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Arg {
    pub key: String,
    pub text: String,
    pub language: &'static str,
    /// The value is a bare number, boolean or null, so it stays beside its name.
    pub literal: bool,
}

/// A server of the agent that needs its user to sign in.
#[derive(Clone, PartialEq, Debug)]
pub struct SignIn {
    pub server: String,
    pub provider_thread: String,
    pub noticed_ms: i64,
}

impl SignIn {
    fn read(item: &Value) -> Option<Self> {
        Some(Self {
            server: item["mcpSignIn"]["server"].as_str()?.to_owned(),
            provider_thread: item["providerThreadId"].as_str()?.to_owned(),
            noticed_ms: item["updatedAt"]
                .as_str()
                .and_then(crate::shell_model::timestamp_ms)?,
        })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Answer {
    pub question: String,
    pub text: String,
    pub files: Vec<super::transcript::File>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Activity {
    pub kind: Kind,
    pub stage: Stage,
    pub provider_turn: Option<String>,
    /// The tool ran into an error, even when the provider calls it completed.
    pub failed: bool,
    pub limited: bool,
    /// When the provider accepts work again.
    pub resets_ms: Option<i64>,
    pub prominent: bool,
    /// The item's own name, the text of its row, and its text when it stands for a group.
    pub label: String,
    pub row: String,
    pub solo: String,
    pub live: String,
    pub call: Option<Call>,
    pub source: Option<(String, bool)>,
    pub logo: Option<Logo>,
    pub origin: Option<Origin>,
    pub action: &'static str,
    pub symbol: &'static str,
    pub files: Vec<String>,
    /// The picture that the tool looked at.
    pub image: Option<String>,
    pub link: Option<Link>,
    pub plan: Option<Box<Plan>>,
    pub body: Body,
    pub expands: bool,
    pub answers: Vec<Answer>,
    pub sign_in: Option<SignIn>,
    pub app: Option<std::sync::Arc<super::mcp_app::Reference>>,
    pub preview: String,
    pub tool: String,
    pub message: String,
    pub verify: Option<String>,
    pub ended_ms: Option<i64>,
    pub request: Option<String>,
    /// The id the server knows a subagent by.
    pub agent: Option<String>,
    /// The thread a subagent works in.
    pub child: Option<String>,
    pub driver: String,
    /// The turn waits here until someone replies.
    pub pauses: bool,
    pub ask: Option<std::sync::Arc<super::asks::Ask>>,
}

impl Activity {
    pub fn tool_like(&self) -> bool {
        matches!(
            self.kind,
            Kind::Reasoning
                | Kind::Command
                | Kind::FileChange
                | Kind::FileSearch
                | Kind::WebSearch
                | Kind::Approval
                | Kind::Question
                | Kind::Tool
                | Kind::Subagent
        )
    }

    /// Never folded into a group with its neighbours.
    pub fn alone(&self) -> bool {
        self.prominent
            || !self.answers.is_empty()
            || matches!(
                self.kind,
                Kind::Compaction | Kind::Handoff | Kind::Notification
            )
    }

    pub fn running(&self) -> bool {
        self.stage == Stage::Running
    }

    pub fn copy(&self) -> String {
        let body = &self.body;
        let args = body
            .args
            .iter()
            .map(|arg| format!("{} {}", arg.key, arg.text))
            .collect::<Vec<_>>()
            .join("\n");
        let mut parts: Vec<&str> = Vec::new();
        for part in [
            self.label.as_str(),
            &self.message,
            &body.command,
            &args,
            &body.text,
            &body.output,
        ] {
            if !part.trim().is_empty() && !parts.contains(&part) {
                parts.push(part);
            }
        }
        parts.join("\n")
    }

    /// None for messages and for items the feed never shows.
    pub fn read(item: &Value) -> Option<Self> {
        let raw = item["type"].as_str()?;
        let kind = match raw {
            "reasoning" => Kind::Reasoning,
            "command_execution" => Kind::Command,
            "file_change" => Kind::FileChange,
            "file_search" => Kind::FileSearch,
            "web_search" => Kind::WebSearch,
            "approval_request" => Kind::Approval,
            "user_input_request" => Kind::Question,
            "dynamic_tool" => Kind::Tool,
            "subagent" => Kind::Subagent,
            "compaction" => Kind::Compaction,
            "handoff" => Kind::Handoff,
            "notification" => Kind::Notification,
            "system_notice" => Kind::Notice,
            "error" => Kind::Error,
            "run_interrupt_result" => Kind::Interrupt,
            "fork" | "thread_created" | "secret_request" | "feedback_request"
            | "handoff_request" | "link_request" | "proposed_plan" => Kind::Update,
            _ => return None,
        };
        let stage = Stage::read(item);
        if (kind == Kind::Command && item["input"] == "Preparing workspace")
            || (item["status"] == "cancelled"
                && (kind == Kind::Interrupt
                    || item["failure"]["code"] == "workspace_preparation_failed"))
        {
            return None;
        }
        let limited = item["failure"]["class"] == "usage_limit";
        let call = (kind == Kind::Tool).then(|| tools::call(item)).flatten();
        let tool = string(&item["toolName"]);
        let action = action(item, kind, call.as_ref());
        let files = match action {
            "edit" if kind == Kind::FileChange => changed(item),
            "read" | "edit" => paths(item),
            _ => vec![],
        };
        let label = label(item, kind, stage, call.as_ref(), action, &files);
        let mut out = Self {
            kind,
            stage,
            provider_turn: item["providerTurnId"].as_str().map(str::to_owned),
            failed: matches!(stage, Stage::Failed | Stage::Declined) && kind != Kind::Reasoning
                || failed(item, kind, call.is_some()),
            limited,
            resets_ms: item["failure"]["resetAt"]
                .as_str()
                .and_then(crate::shell_model::timestamp_ms),
            prominent: kind == Kind::Notice
                || kind == Kind::Update
                || (kind == Kind::Error && stage == Stage::Failed),
            row: String::new(),
            solo: String::new(),
            live: String::new(),
            source: item["toolSource"]["name"]
                .as_str()
                .filter(|_| call.is_none())
                .map(|name| (name.to_owned(), item["toolSource"]["kind"] == "integration")),
            logo: Logo::of(item),
            origin: Origin::of(item),
            symbol: symbol(item, kind, call.as_ref(), action, limited, stage),
            image: links::viewed(item, action, &files),
            plan: item["markdown"]
                .as_str()
                .filter(|_| raw == "proposed_plan")
                .map(|markdown| Box::new(Plan::read(markdown))),
            link: links::thread(item, kind, call.as_ref().map(|call| call.tool.name)),
            body: body(item, kind, action, &files),
            answers: answers(item),
            sign_in: SignIn::read(item),
            app: super::mcp_app::Reference::read(item).map(std::sync::Arc::new),
            preview: String::new(),
            message: match kind {
                Kind::Error => clip(&string(&item["failure"]["message"]), BODY),
                Kind::Interrupt => string(&item["message"]),
                _ => String::new(),
            },
            verify: item["failure"]["verificationUrl"]
                .as_str()
                .map(str::to_owned),
            ended_ms: item["completedAt"]
                .as_str()
                .or_else(|| item["updatedAt"].as_str())
                .and_then(crate::shell_model::timestamp_ms),
            request: item["requestId"].as_str().map(str::to_owned),
            agent: item["subagentId"].as_str().map(str::to_owned),
            child: item["childThreadId"].as_str().map(str::to_owned),
            driver: string(&item["driver"]),
            pauses: matches!(
                raw,
                "secret_request" | "link_request" | "feedback_request" | "handoff_request"
            ),
            ask: super::asks::Ask::read(item).map(std::sync::Arc::new),
            expands: false,
            label,
            call,
            action,
            files,
            tool,
        };
        out.row = row(item, &out);
        out.solo = solo(item, &out);
        out.live = live(item, &out);
        out.preview = preview(&out);
        out.expands = kind != Kind::Error
            && !out.link.as_ref().is_some_and(|link| link.whole)
            && (!out.answers.is_empty()
                || !out.body.command.is_empty()
                || !out.body.args.is_empty()
                || !out.body.text.is_empty()
                || !out.body.output.is_empty()
                || out.body.omitted
                || out.body.images > 0
                || out.body.exit.is_some_and(|code| code != 0));
        Some(out)
    }
}

fn failed(item: &Value, kind: Kind, own: bool) -> bool {
    match kind {
        Kind::Command => item["exitCode"].as_i64().map_or_else(
            || {
                item["outputIndicatesFailure"] == true
                    || item["output"].as_str().is_some_and(failure_text)
            },
            |code| code != 0,
        ),
        Kind::Tool => {
            let output = &item["output"];
            output["isError"] == true
                || output["success"] == false
                || if own {
                    tools::failed(output, 0)
                } else {
                    output.as_str().is_some_and(failure_text)
                }
        }
        Kind::Notification => item["outcome"] == "failed",
        _ => false,
    }
}

fn action(item: &Value, kind: Kind, call: Option<&Call>) -> &'static str {
    let title = item["title"].as_str().unwrap_or_default().trim();
    match kind {
        Kind::Command => "command",
        Kind::FileChange => "edit",
        Kind::FileSearch => {
            let pattern = string(&item["pattern"]);
            let files = format!("Searched files {pattern}");
            if !pattern.is_empty() && (title == files || title.starts_with(&format!("{files} in ")))
            {
                "file-search"
            } else {
                "code-search"
            }
        }
        Kind::WebSearch
            if title
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word.eq_ignore_ascii_case("grep")) =>
        {
            "code-search"
        }
        Kind::WebSearch => "search",
        Kind::Tool => {
            if let Some(call) = call {
                return match (call.tool.summary, call.tool.icon) {
                    (
                        summary
                        @ ("link-pr" | "unlink-pr" | "list-prs" | "watch-pr" | "unwatch-pr"),
                        _,
                    ) => summary,
                    (_, icon @ ("browser" | "device")) => icon,
                    _ => "other",
                };
            }
            if item["viewedImagePath"].is_string() {
                return "read";
            }
            tools::classify(item)
        }
        Kind::Approval | Kind::Question | Kind::Subagent | Kind::Reasoning => "other",
        _ if item["type"] == "thread_created" => "thread-create",
        _ => "update",
    }
}

fn symbol(
    item: &Value,
    kind: Kind,
    call: Option<&Call>,
    action: &str,
    limited: bool,
    stage: Stage,
) -> &'static str {
    if let Some(call) = call {
        return match call.tool.icon {
            "browser" => "safari",
            "device" => "iphone",
            "pull-request" => "arrow.triangle.pull",
            _ => "wrench",
        };
    }
    match kind {
        Kind::Reasoning => "brain",
        Kind::Command => "terminal",
        Kind::FileChange => "square.and.pencil",
        Kind::FileSearch => "magnifyingglass",
        Kind::WebSearch => "globe",
        Kind::Approval if item["requestKind"] == "permission" => "lock",
        Kind::Approval | Kind::Question => "bubble.left",
        Kind::Tool => match action {
            "read" => "eye",
            "code-search" | "file-search" => "magnifyingglass",
            _ if tools::javascript(item) => "chevron.left.forwardslash.chevron.right",
            _ => "wrench",
        },
        Kind::Subagent => "hammer",
        Kind::Compaction | Kind::Handoff => "bolt",
        Kind::Notification => match item["source"]["kind"].as_str() {
            Some("subagent" | "delegated_task") => "hammer",
            Some("command") => "terminal",
            Some("monitor") => "eye",
            _ => "bolt",
        },
        Kind::Notice if item["level"] == "info" => "bolt",
        Kind::Notice => "xmark",
        Kind::Error if limited && stage == Stage::Done => "checkmark",
        Kind::Error => "exclamationmark.triangle",
        Kind::Interrupt => "stop.fill",
        Kind::Update => match item["type"].as_str() {
            Some("secret_request") => "lock",
            Some("feedback_request") => "bubble.left",
            Some("handoff_request") => "desktopcomputer",
            Some("link_request") => "globe",
            Some("proposed_plan") => "checkmark",
            _ => "bolt",
        },
    }
}

fn label(
    item: &Value,
    kind: Kind,
    stage: Stage,
    call: Option<&Call>,
    action: &str,
    files: &[String],
) -> String {
    let title = match kind {
        Kind::Tool => tools::title(item),
        _ => item["title"].as_str().unwrap_or_default().trim().to_owned(),
    };
    let named = |fallback: &str| {
        if title.is_empty() {
            fallback.to_owned()
        } else {
            clean(&title_case(&title)).to_owned()
        }
    };
    match kind {
        Kind::Notification => one_line(&string(&item["summary"]), ROW),
        Kind::Notice => clip(&string(&item["message"]), BODY),
        Kind::Compaction => compaction(item, stage),
        Kind::Subagent => tools::subagent(&title),
        Kind::Reasoning => named("Thinking"),
        Kind::Command => named("Command"),
        Kind::FileChange => {
            let changes = item["changes"].as_array().map_or(0, Vec::len);
            if changes > 1 {
                named(&format!("Changed {changes} files"))
            } else {
                named(&format!("Changed {}", string(&item["fileName"])))
            }
        }
        Kind::FileSearch => named(&tools::search(item).unwrap_or("Searched files".into())),
        Kind::WebSearch => named("Searched the web"),
        Kind::Approval => named("Approval requested"),
        Kind::Question => named("Input requested"),
        Kind::Interrupt => named("Run interrupted"),
        Kind::Error if item["failure"]["class"] == "usage_limit" => "Usage limit reached".into(),
        Kind::Error => named("Provider error"),
        Kind::Handoff => named("Context handed off"),
        Kind::Tool => {
            if let Some(call) = call {
                return call.sentence(stage);
            }
            named(&match action {
                "read" => read_label(files),
                "code-search" => tools::search(item)
                    .or_else(|| item["toolName"].as_str().map(str::to_owned))
                    .unwrap_or("Tool call".into()),
                _ => item["toolName"].as_str().unwrap_or("Tool call").to_owned(),
            })
        }
        Kind::Update => match item["type"].as_str() {
            Some("fork") => named("Thread forked"),
            Some("thread_created") => named("Thread created"),
            Some("secret_request") => one_line(&string(&item["label"]), ROW),
            Some("feedback_request") => named("Feedback for the T3 team"),
            Some("handoff_request") => named("Move this thread"),
            Some("link_request") => named(&match item["label"].as_str() {
                Some(target) => format!("Link {target}"),
                None => "Link an environment".into(),
            }),
            _ => named("Proposed plan"),
        },
    }
}

fn changed(item: &Value) -> Vec<String> {
    let paths: Vec<_> = item["changes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|change| change["path"].as_str())
        .map(str::to_owned)
        .collect();
    if paths.is_empty() {
        return item["fileName"]
            .as_str()
            .map(str::to_owned)
            .into_iter()
            .collect();
    }
    paths
}

fn read_label(files: &[String]) -> String {
    match files {
        [] => "Read file".into(),
        [path] => format!("Read {path}"),
        [path, rest @ ..] => format!("Read {path} +{} more", rest.len()),
    }
}

fn compaction(item: &Value, stage: Stage) -> String {
    let tokens = |key: &str| item[key].as_f64().map(crate::usage_data::format_tokens);
    match stage {
        Stage::Failed => "Context compaction failed".into(),
        Stage::Stopped | Stage::Declined => "Context compaction stopped".into(),
        Stage::Running | Stage::Idle => "Compacting context".into(),
        Stage::Done => match (tokens("beforeTokenCount"), tokens("afterTokenCount")) {
            (Some(before), Some(after)) => format!("Context compacted {before} → {after} tokens"),
            _ => "Context compacted".into(),
        },
    }
}

fn detail(item: &Value, a: &Activity) -> String {
    match a.kind {
        Kind::Reasoning => string(&item["text"]),
        Kind::Command => string(&item["input"]),
        Kind::FileChange => string(&item["fileName"]),
        Kind::FileSearch => string(&item["pattern"]),
        Kind::WebSearch => lines(&item["patterns"], ", "),
        Kind::Approval => string(&item["prompt"]),
        Kind::Question => item["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|q| q["question"].as_str())
            .collect::<Vec<_>>()
            .join(" · "),
        Kind::Subagent => ["result", "progress", "prompt"]
            .iter()
            .find_map(|key| item[*key].as_str())
            .unwrap_or_default()
            .to_owned(),
        Kind::Compaction | Kind::Handoff => string(&item["summary"]),
        Kind::Error | Kind::Interrupt => a.message.clone(),
        Kind::Notification => string(&item["detail"]),
        Kind::Notice => string(&item["message"]),
        Kind::Update => string(&item["markdown"]),
        Kind::Tool => String::new(),
    }
}

fn row(item: &Value, a: &Activity) -> String {
    if let Some(call) = &a.call {
        return call.sentence(a.stage);
    }
    match a.kind {
        Kind::Reasoning => match one_line(&string(&item["text"]), ROW) {
            text if text.is_empty() && a.running() => "Thinking".into(),
            text if text.is_empty() => "Thought".into(),
            text => text,
        },
        Kind::Command => {
            let command = one_line(&command::display(&string(&item["input"])), ROW);
            let generic = matches!(a.label.as_str(), "Ran command" | "Run command" | "Command");
            match (command.is_empty(), generic) {
                (false, _) => command,
                (true, true) => format!("{} command", a.stage.verb()),
                (true, false) => a.label.clone(),
            }
        }
        Kind::FileChange => match a.files.as_slice() {
            [] => a.label.clone(),
            [path] => one_line(path, ROW),
            [path, rest @ ..] => format!("{} +{} more", one_line(path, ROW), rest.len()),
        },
        Kind::FileSearch | Kind::Subagent => a.label.clone(),
        Kind::Tool if a.action == "read" => read_label(&a.files),
        Kind::Tool if a.action != "other" => a.label.clone(),
        Kind::WebSearch | Kind::Approval | Kind::Question | Kind::Interrupt => {
            match one_line(&detail(item, a), ROW) {
                text if text.is_empty() => a.label.clone(),
                text => text,
            }
        }
        _ => a.label.clone(),
    }
}

fn solo(item: &Value, a: &Activity) -> String {
    match a.kind {
        _ if a.call.is_some() => a.label.clone(),
        Kind::Command => a.row.clone(),
        Kind::Reasoning => match thought(&string(&item["text"])) {
            text if text.is_empty() => "Thought".into(),
            text => text,
        },
        _ => a.label.clone(),
    }
}

/// The text of the step at the end of a turn under way. The turn goes on after a
/// step is done, so a finished one still reads as running.
fn live(item: &Value, a: &Activity) -> String {
    let stage = match a.stage {
        Stage::Done => Stage::Running,
        stage => stage,
    };
    if let Some(call) = &a.call {
        return call.sentence(stage);
    }
    match a.kind {
        Kind::Reasoning => match thought(&string(&item["text"])) {
            text if text.is_empty() => "Thinking".into(),
            text => text,
        },
        Kind::Command => {
            let program = command::program(&command::display(&string(&item["input"])));
            format!(
                "{} {}",
                stage.verb(),
                program.as_deref().unwrap_or("command")
            )
        }
        Kind::Tool if a.action == "read" => a.row.clone(),
        Kind::Notification => a.label.clone(),
        _ => match one_line(&detail(item, a), ROW) {
            text if text.is_empty() => a.label.clone(),
            text => text,
        },
    }
}

/// `text` on one line, without its Markdown marks.
pub fn plain(text: &str) -> String {
    static LINK: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap());
    static MARK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?m)^\s*(?:#{1,6}\s+|[-*+]\s+|\d+\.\s+|>\s*)|\*\*|__|`|\*").unwrap()
    });
    let text = clip(text, 2_000);
    let text = LINK.replace_all(&text, "$1");
    let text = MARK.replace_all(&text, "");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first heading or sentence of a thought, without its Markdown marks.
pub fn thought(text: &str) -> String {
    let text = text.trim();
    let first = text.lines().next().unwrap_or_default().trim();
    if let Some(heading) = first
        .strip_prefix("**")
        .and_then(|rest| rest.strip_suffix("**"))
        .filter(|heading| !heading.is_empty() && !heading.contains("**"))
    {
        return heading.trim().to_owned();
    }
    let text = plain(text);
    let mut end = text.len();
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let mut stop = at + c.len_utf8();
        if matches!(c, '。' | '！' | '？') {
            end = stop;
            break;
        }
        if matches!(c, '.' | '?' | '!') {
            if let Some((at, c)) = chars.next_if(|(_, c)| matches!(c, '"' | '\'' | '”' | '’' | ')'))
            {
                stop = at + c.len_utf8();
            }
            if chars.peek().is_some_and(|(_, c)| c.is_whitespace()) {
                end = stop;
                break;
            }
        }
    }
    text.get(..end).unwrap_or(&text).to_owned()
}

fn preview(a: &Activity) -> String {
    let join = |parts: Vec<&str>, by: &str| {
        one_line(
            &parts
                .into_iter()
                .filter(|part| !part.trim().is_empty())
                .collect::<Vec<_>>()
                .join(by),
            ROW,
        )
    };
    let texts = join(a.answers.iter().map(|x| x.text.as_str()).collect(), " · ");
    if !texts.is_empty() {
        return texts;
    }
    let files = join(
        a.answers
            .iter()
            .flat_map(|x| &x.files)
            .map(|file| file.name.as_str())
            .collect(),
        ", ",
    );
    if !files.is_empty() {
        return files;
    }
    join(
        a.answers.iter().map(|x| x.question.as_str()).collect(),
        " · ",
    )
}

fn answer_text(value: &Value, question: &Value) -> String {
    match value {
        Value::String(text) => question["options"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|option| option["value"] == *text)
            .and_then(|option| option["label"].as_str())
            .unwrap_or(text)
            .to_owned(),
        Value::Array(values) => values
            .iter()
            .map(|value| answer_text(value, question))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(value) => value
            .get("answers")
            .map(|answers| answer_text(answers, question))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn answers(item: &Value) -> Vec<Answer> {
    let reply = &item["questionAnswer"];
    if !reply.is_object() {
        return vec![];
    }
    let questions = item["questions"].as_array().map_or(&[][..], Vec::as_slice);
    let mut ids: Vec<&str> = questions.iter().filter_map(|q| q["id"].as_str()).collect();
    for map in ["questionTextById", "answers", "attachmentsByQuestionId"] {
        for id in reply[map]
            .as_object()
            .into_iter()
            .flat_map(|map| map.keys())
        {
            if !ids.contains(&id.as_str()) {
                ids.push(id);
            }
        }
    }
    let answers: Vec<_> = ids
        .into_iter()
        .map(|id| {
            let question = questions
                .iter()
                .find(|q| q["id"] == id)
                .unwrap_or(&Value::Null);
            Answer {
                question: reply["questionTextById"][id]
                    .as_str()
                    .or_else(|| question["question"].as_str())
                    .unwrap_or(id)
                    .to_owned(),
                text: clip(&answer_text(&reply["answers"][id], question), BODY),
                files: reply["attachmentsByQuestionId"][id]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(super::transcript::File::read)
                    .collect(),
            }
        })
        .collect();
    if answers
        .iter()
        .all(|answer| answer.text.is_empty() && answer.files.is_empty())
    {
        return vec![];
    }
    answers
}

/// An item with where it comes from, as its opened row lists it.
fn source(item: Value) -> Value {
    serde_json::json!({
        "visibility": "local",
        "sourceThreadId": item["threadId"],
        "sourceItemId": item["id"],
        "item": item,
    })
}

fn argument(key: &str, value: &Value, script: bool) -> Arg {
    let text = match value {
        Value::String(text) if !text.is_empty() => text.clone(),
        value => value.to_string(),
    };
    let literal = value.is_null() || value.is_boolean() || value.is_number();
    let trimmed = text.trim();
    let language = if literal {
        "json"
    } else if key == "html" {
        "html"
    } else if script {
        "typescript"
    } else if (trimmed.starts_with(['{', '[']) || trimmed.contains('\n')) && text::is_json(trimmed)
    {
        "json"
    } else {
        ""
    };
    Arg {
        key: clean(key).to_owned(),
        text: clip(&text, BODY),
        language,
        literal,
    }
}

fn body(item: &Value, kind: Kind, action: &str, files: &[String]) -> Body {
    let mut out = Body {
        exit: item["exitCode"].as_i64(),
        images: if item["type"] == "dynamic_tool" && links::shown(item).is_none() {
            tools::images(&item["output"])
        } else {
            0
        },
        omitted: item["outputOmitted"] == true || item["textOmitted"] == true,
        ..Default::default()
    };
    match kind {
        Kind::Reasoning => out.text = string(&item["text"]),
        Kind::Command => {
            out.command = clip(&command::display(&string(&item["input"])), BODY);
            out.output = string(&item["output"]);
        }
        Kind::FileSearch => {
            if let Some(pattern) = item["pattern"].as_str() {
                out.args.push(Arg {
                    key: "pattern".into(),
                    text: pattern.into(),
                    ..Default::default()
                });
            }
            out.output = tools::file_results(item);
        }
        Kind::WebSearch => {
            let query = lines(&item["patterns"], ", ");
            if !query.is_empty() {
                out.args.push(Arg {
                    key: "query".into(),
                    text: query,
                    ..Default::default()
                });
            }
            out.output = tools::web_results(item);
        }
        Kind::Tool if action == "read" => {
            out.text = files.join("\n");
            out.output = tools::output(&item["output"]);
        }
        Kind::Tool => {
            match &item["input"] {
                Value::Object(input) => {
                    for (key, value) in input {
                        out.args
                            .push(argument(key, value, tools::scripted(item, key)));
                    }
                }
                Value::Null => {}
                Value::String(text) if text.trim().is_empty() => {}
                Value::String(text) => out.args.push(Arg {
                    language: if text::is_json(text) { "json" } else { "" },
                    text: clip(text, BODY),
                    ..Default::default()
                }),
                value => out.args.push(Arg {
                    text: clip(&value.to_string(), BODY),
                    language: "json",
                    ..Default::default()
                }),
            }
            out.output = tools::output(&item["output"]);
        }
        Kind::Approval => out.text = string(&item["prompt"]),
        Kind::Notification => out.text = string(&item["detail"]),
        Kind::Notice => out.text = string(&item["message"]),
        Kind::Compaction | Kind::Handoff => out.text = string(&item["summary"]),
        Kind::Subagent => {
            out.text = string(&item["prompt"]);
            out.output = item["result"]
                .as_str()
                .or_else(|| item["progress"].as_str())
                .unwrap_or_default()
                .to_owned();
        }
        Kind::Update if item["markdown"].is_string() => out.text = string(&item["markdown"]),
        Kind::FileChange => {
            let mut shown = item.clone();
            if let Some(shown) = shown.as_object_mut() {
                for key in ["oldStr", "newStr"] {
                    shown.remove(key);
                }
                if item["status"] != "failed" {
                    shown.remove("diffStr");
                }
            }
            out.text = pretty(&source(shown));
        }
        Kind::Question => out.text = pretty(&source(item.clone())),
        Kind::Interrupt | Kind::Update | Kind::Error => {}
    }
    out.text = clip(&out.text, BODY);
    out.output_json = text::is_json(&out.output);
    out.output = clip(&out.output, BODY);
    if !out.output.trim().is_empty() {
        out.omitted = false;
    }
    out
}

#[cfg(test)]
mod tests;
