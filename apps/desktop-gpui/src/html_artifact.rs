//! Interactive HTML artifacts rendered in an isolated, ephemeral WebKit view.
//!
//! The view receives bytes fetched through the environment's signed asset route, never the signed
//! URL itself. A per-view scheme handler serves a static wrapper and the artifact, both with
//! response policies that deny network access and native bridges. The artifact frame is sandboxed
//! without `allow-same-origin`, so its origin is opaque even though the wrapper is trusted.

use serde_json::Value;
use std::sync::{Arc, LazyLock};

pub(crate) const MAX_ARTIFACT_BYTES: usize = 25 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 16_384;
const MAX_OUTPUT_BLOCKS: usize = 32;
const MAX_MEASURED_HEIGHTS: usize = 24;
const TERMINAL_OUTPUT_MARKER: &str = "\nCommand output:\n";

pub(crate) const SCHEME: &str = "t3-html-artifact";
pub(crate) const WRAPPER_URL: &str = "t3-html-artifact://bundle/wrapper";
pub(crate) const ARTIFACT_URL: &str = "t3-html-artifact://bundle/artifact";

pub(crate) const WRAPPER_CSP: &str = "default-src 'none'; script-src 'none'; style-src 'unsafe-inline'; frame-src t3-html-artifact:; object-src 'none'; base-uri 'none'; form-action 'none'";
pub(crate) const ARTIFACT_CSP: &str = "sandbox allow-scripts allow-forms; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; media-src data:; connect-src 'none'; frame-src 'none'; child-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; manifest-src 'none'; worker-src 'none'";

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Artifact {
    pub(crate) html: Arc<str>,
}

#[derive(Clone, Debug)]
pub(crate) struct Reply(async_channel::Sender<Option<Artifact>>);

impl PartialEq for Reply {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_channel(&other.0)
    }
}

impl Eq for Reply {}

impl Reply {
    pub(crate) fn channel() -> (Self, async_channel::Receiver<Option<Artifact>>) {
        let (sender, receiver) = async_channel::bounded(1);
        (Self(sender), receiver)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    pub(crate) async fn closed(&self) {
        self.0.closed().await;
    }

    pub(crate) fn finish(self, artifact: Option<Artifact>) {
        let _ = self.0.try_send(artifact);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SchemeResource {
    Wrapper,
    Artifact,
    NotFound,
}

pub(crate) fn scheme_resource(url: &str) -> SchemeResource {
    match url {
        WRAPPER_URL => SchemeResource::Wrapper,
        ARTIFACT_URL => SchemeResource::Artifact,
        _ => SchemeResource::NotFound,
    }
}

/// Only the wrapper's main frame and the artifact child frame may navigate.
pub(crate) fn navigation_allowed(url: &str, target_main_frame: Option<bool>) -> bool {
    match target_main_frame {
        Some(true) => url == WRAPPER_URL,
        Some(false) => url == ARTIFACT_URL,
        None => false,
    }
}

pub(crate) fn response_allowed(url: &str, mime_type: Option<&str>) -> bool {
    mime_type
        .and_then(|mime| mime.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/html"))
        && !matches!(scheme_resource(url), SchemeResource::NotFound)
}

/// No script, handler, or variable page data lives in the wrapper.
pub(crate) fn wrapper_html() -> String {
    format!(
        r##"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
html,body{{margin:0;width:100%;height:100%;overflow:hidden;background:transparent}}
iframe{{display:block;width:100%;height:100%;border:0;background:transparent}}
</style>
</head>
<body>
<iframe title="HTML artifact" src="{ARTIFACT_URL}" sandbox="allow-scripts allow-forms" referrerpolicy="no-referrer"></iframe>
</body>
</html>"##
    )
}

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub(crate) use macos::ArtifactWebView;

#[cfg(all(target_os = "macos", not(test)))]
pub(crate) use macos::restricted_ui_delegate;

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
    fn only_the_two_fixed_scheme_resources_exist() {
        assert_eq!(scheme_resource(WRAPPER_URL), SchemeResource::Wrapper);
        assert_eq!(scheme_resource(ARTIFACT_URL), SchemeResource::Artifact);
        for url in [
            "t3-html-artifact://bundle/wrapper?next=https://example.com",
            "t3-html-artifact://bundle/other",
            "t3-html-artifact://other/wrapper",
            "https://example.com/",
            "file:///etc/passwd",
        ] {
            assert_eq!(scheme_resource(url), SchemeResource::NotFound, "{url}");
        }
    }

    #[test]
    fn navigation_is_limited_to_the_wrapper_and_artifact_frames() {
        assert!(navigation_allowed(WRAPPER_URL, Some(true)));
        assert!(navigation_allowed(ARTIFACT_URL, Some(false)));
        assert!(!navigation_allowed(ARTIFACT_URL, Some(true)));
        assert!(!navigation_allowed(WRAPPER_URL, Some(false)));
        assert!(!navigation_allowed(ARTIFACT_URL, None));
        assert!(!navigation_allowed("https://example.com", Some(false)));
        assert!(!navigation_allowed("file:///etc/passwd", Some(true)));
    }

    #[test]
    fn wrapper_and_artifact_policies_are_opaque_and_offline() {
        let wrapper = wrapper_html();
        assert!(wrapper.contains(r#"sandbox="allow-scripts allow-forms""#));
        assert!(!wrapper.contains("allow-same-origin"));
        assert!(!wrapper.contains("<script"));
        assert!(WRAPPER_CSP.contains("script-src 'none'"));
        assert!(WRAPPER_CSP.contains("frame-src t3-html-artifact:"));
        assert!(ARTIFACT_CSP.contains("sandbox allow-scripts allow-forms"));
        assert!(!ARTIFACT_CSP.contains("allow-same-origin"));
        assert!(!ARTIFACT_CSP.contains("allow-popups"));
        assert!(!ARTIFACT_CSP.contains("allow-downloads"));
        for directive in [
            "default-src 'none'",
            "connect-src 'none'",
            "frame-src 'none'",
            "object-src 'none'",
            "base-uri 'none'",
            "form-action 'none'",
            "worker-src 'none'",
        ] {
            assert!(ARTIFACT_CSP.contains(directive), "{directive}");
        }
    }

    #[test]
    fn response_policy_rejects_downloads_and_foreign_urls() {
        assert!(response_allowed(
            ARTIFACT_URL,
            Some("text/html; charset=utf-8")
        ));
        assert!(response_allowed(ARTIFACT_URL, Some("text/html")));
        assert!(!response_allowed("https://example.com", Some("text/html")));
        assert!(!response_allowed(WRAPPER_URL, Some("application/pdf")));
    }

    #[test]
    fn artifact_reply_cancels_when_its_receiver_is_dropped() {
        let (reply, receiver) = Reply::channel();
        assert!(!reply.is_closed());
        drop(receiver);
        assert!(reply.is_closed());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_view_has_no_script_bridge_or_host_file_loading() {
        let source = include_str!("html_artifact/macos.rs");
        for forbidden in [
            "addScriptMessageHandler",
            "addUserScript",
            "evaluateJavaScript",
            "loadFileURL",
            "loadHTMLString",
        ] {
            assert!(!source.contains(forbidden), "{forbidden}");
        }
        assert!(source.contains("nonPersistentDataStore"));
        assert!(source.contains("runOpenPanelWithParameters"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn artifact_urls_are_valid_foundation_urls() {
        use objc2_foundation::{NSString, NSURL};
        for url in [WRAPPER_URL, ARTIFACT_URL] {
            assert!(
                NSURL::URLWithString(&NSString::from_str(url)).is_some(),
                "{url}"
            );
        }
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
