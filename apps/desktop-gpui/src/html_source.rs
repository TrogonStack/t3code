use serde_json::Value;
use std::sync::LazyLock;

const MAX_OUTPUT_BYTES: usize = 16_384;
const MAX_OUTPUT_BLOCKS: usize = 32;
const TERMINAL_OUTPUT_MARKER: &str = "\nCommand output:\n";

struct OutputBudget {
    bytes: usize,
    nodes: usize,
}

pub fn reference(tool: &str, output: &Value) -> Option<(String, String)> {
    static HTML_TOOL: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^(?:execute|html_render|",
            r"(?i:mcp__t3[-_]?code(?:[-_]direct)?__)html_render|",
            r"(?i:(?:mcp[-_]{1,2})?t3[-_ ]?code(?:__|[-_.:/ ]|\s*·\s*|[-_]direct[.:/]))html_render|",
            r"(?i:t3-code-).*_html_render)(?:\s+(?i:complete|completed))?$",
        ))
        .expect("the tool pattern is static")
    });
    HTML_TOOL.is_match(tool.trim()).then_some(())?;
    let mut budget = OutputBudget {
        bytes: MAX_OUTPUT_BYTES,
        nodes: 128,
    };
    read_result(output, &mut budget, 0).ok()?
}

// Older provider items may keep the result inside a JSON string or MCP text block.
fn read_result(
    value: &Value,
    budget: &mut OutputBudget,
    depth: usize,
) -> Result<Option<(String, String)>, ()> {
    if depth > 4 {
        return Err(());
    }
    budget.nodes = budget.nodes.checked_sub(1).ok_or(())?;
    if let Some(text) = value.as_str() {
        budget.bytes = budget.bytes.checked_sub(text.len()).ok_or(())?;
        return match serde_json::from_str(text) {
            Ok(parsed) => read_result(&parsed, budget, depth + 1),
            Err(_) => Ok(None),
        };
    }
    if let Some(blocks) = value.as_array() {
        if blocks.len() > MAX_OUTPUT_BLOCKS {
            return Err(());
        }
        let mut reference = None;
        for block in blocks {
            let text = &block["text"];
            let next = read_result(text.get("text").unwrap_or(text), budget, depth + 1)?;
            reference = reference.or(next);
        }
        return Ok(reference);
    }
    if value["isError"].as_bool() == Some(true)
        || value["is_error"].as_bool() == Some(true)
        || value["_tag"].as_str() == Some("OrchestratorMcpFailure")
        || !value["error"].is_null()
    {
        return Err(());
    }
    if let Some(nested) = [&value["structuredContent"], &value["content"]]
        .into_iter()
        .find(|value| !value.is_null())
    {
        return read_result(nested, budget, depth + 1);
    }
    if let Some((_, stdout)) = value["output"]
        .as_str()
        .and_then(|output| output.split_once(TERMINAL_OUTPUT_MARKER))
    {
        budget.bytes = budget.bytes.checked_sub(stdout.len()).ok_or(())?;
        if let Ok(parsed) = serde_json::from_str(stdout) {
            return read_result(&parsed, budget, depth + 2);
        }
        return Ok(None);
    }
    Ok(read_reference(&value["htmlRender"]))
}

fn read_reference(value: &Value) -> Option<(String, String)> {
    let attachment = value["attachmentId"].as_str()?;
    if !attachment.ends_with("-html") || attachment.len() > 256 || !value["height"].is_number() {
        return None;
    }
    let title: String = value["title"]
        .as_str()?
        .trim()
        .chars()
        .filter(|character| !character.is_control())
        .take(200)
        .collect();
    let title = if title.is_empty() {
        "HTML".into()
    } else {
        title
    };
    Some((attachment.to_owned(), title))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub text: String,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
pub struct Reply(async_channel::Sender<Option<Source>>);

impl PartialEq for Reply {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_channel(&other.0)
    }
}

impl Eq for Reply {}

impl Reply {
    pub fn channel() -> (Self, async_channel::Receiver<Option<Source>>) {
        let (sender, receiver) = async_channel::bounded(1);
        (Self(sender), receiver)
    }

    pub fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    pub async fn closed(&self) {
        self.0.closed().await;
    }

    pub fn finish(self, source: Option<Source>) {
        let _ = self.0.try_send(source);
    }
}
