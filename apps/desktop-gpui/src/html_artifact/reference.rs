//! Transcript metadata shared by the desktop and mobile clients.

use serde_json::Value;
use std::sync::{Arc, LazyLock};

const MAX_OUTPUT_BYTES: usize = 16_384;
const MAX_OUTPUT_BLOCKS: usize = 32;
const MAX_MEASURED_HEIGHTS: usize = 24;
const TERMINAL_OUTPUT_MARKER: &str = "\nCommand output:\n";

struct OutputBudget {
    bytes: usize,
    nodes: usize,
}

pub(crate) fn reference(tool: &str, output: &Value) -> Option<Reference> {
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
) -> Result<Option<Reference>, ()> {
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

fn read_reference(value: &Value) -> Option<Reference> {
    let attachment = value["attachmentId"].as_str()?;
    if !attachment.ends_with("-html") || attachment.len() > 256 {
        return None;
    }
    let height = value["height"].as_f64()?;
    if !height.is_finite() {
        return None;
    }
    let clamp = |height: f64| (height.round() as i64).clamp(80, 2000) as u32;
    let heights = (|| {
        let entries = value["heights"].as_array()?;
        if entries.is_empty() || entries.len() > MAX_MEASURED_HEIGHTS {
            return None;
        }
        let mut heights = Vec::with_capacity(entries.len());
        for entry in entries {
            let [width, height] = entry.as_array()?.as_slice() else {
                return None;
            };
            let width = width.as_f64()?;
            let height = height.as_f64()?;
            if !width.is_finite()
                || width.fract() != 0.0
                || !(1.0..=10_000.0).contains(&width)
                || !height.is_finite()
            {
                return None;
            }
            heights.push((width as u32, clamp(height)));
        }
        heights.sort_by_key(|(width, _)| *width);
        Some(heights)
    })()
    .unwrap_or_default();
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
    Some(Reference {
        attachment: Arc::<str>::from(attachment),
        title,
        height: clamp(height),
        heights,
    })
}

/// A completed `html_render` tool result, including the sizes the server measured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reference {
    pub(crate) attachment: Arc<str>,
    pub(crate) title: String,
    pub(crate) height: u32,
    pub(crate) heights: Vec<(u32, u32)>,
}

impl Reference {
    /// `htmlRenderFrameHeight` in the web client.
    pub(crate) fn frame_height(&self, width: f32) -> f32 {
        if self.heights.is_empty() {
            return self.height as f32;
        }
        let measured = |width: f32| {
            let above = self
                .heights
                .iter()
                .position(|(measured, _)| *measured as f32 >= width);
            let Some(above) = above else {
                return self
                    .heights
                    .last()
                    .map_or(self.height, |(_, height)| *height);
            };
            let low = if self.heights[above].0 as f32 == width {
                above
            } else {
                above.saturating_sub(1)
            };
            self.heights[low].1.max(self.heights[above].1)
        };
        let reference = self.height;
        let cap = if measured(728.) > reference {
            reference
        } else {
            2000
        };
        cap.min(measured(width)).clamp(80, 2000) as f32
    }
}

#[cfg(test)]
impl From<&str> for Reference {
    fn from(attachment: &str) -> Self {
        Self {
            attachment: attachment.into(),
            title: "HTML".to_owned(),
            height: 360,
            heights: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_height_matches_the_web_measurement_rule() {
        let reference = Reference {
            attachment: "report-html".into(),
            title: "Report".to_owned(),
            height: 600,
            heights: vec![(728, 350), (1000, 700), (1144, 250)],
        };
        assert_eq!(reference.frame_height(320.), 350.);
        assert_eq!(reference.frame_height(728.), 350.);
        assert_eq!(reference.frame_height(1000.), 700.);
        assert_eq!(reference.frame_height(1143.), 700.);
        assert_eq!(reference.frame_height(1144.), 250.);
        assert_eq!(reference.frame_height(1145.), 250.);
        assert_eq!(reference.frame_height(1300.), 250.);
        let plain = Reference {
            heights: Vec::new(),
            ..reference
        };
        assert_eq!(plain.frame_height(1144.), 600.);
    }

    #[test]
    fn reference_reads_the_servers_sorted_measurements() {
        let reference = read_reference(&serde_json::json!({
            "attachmentId": "report-html",
            "title": " Report ",
            "height": 600,
            "heights": [[1000, 700], [320, 480], [728, 350]],
        }))
        .unwrap();
        assert_eq!(reference.title, "Report");
        assert_eq!(reference.height, 600);
        assert_eq!(reference.heights, vec![(320, 480), (728, 350), (1000, 700)]);
    }

    #[test]
    fn invalid_measurements_do_not_discard_the_reference() {
        for heights in [
            serde_json::json!([[320, 480], [728, "bad"]]),
            serde_json::json!([[320, 480], [0, 700]]),
            serde_json::json!([[320, 480], [728, 350, 1]]),
        ] {
            let reference = read_reference(&serde_json::json!({
                "attachmentId": "report-html",
                "title": " Report ",
                "height": 600,
                "heights": heights,
            }))
            .unwrap();
            assert_eq!(reference.height, 600);
            assert!(reference.heights.is_empty());
        }
    }
}
