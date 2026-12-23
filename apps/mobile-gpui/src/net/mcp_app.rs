//! The app a tool call answered with, which its server draws as a web page.
use serde_json::{Map, Value, json};

/// Names, texts and addresses the wire may not stretch.
const NAME: usize = 256;
const ADDRESS: usize = 4096;
const DOMAINS: usize = 32;

#[derive(Clone, PartialEq, Debug)]
pub struct Reference {
    /// The row of the feed that shows the app.
    pub id: String,
    pub thread: String,
    pub item: String,
    /// Moves on when the call of the app does.
    pub revision: String,
    pub attachment: String,
    pub server: String,
    pub tool: String,
    pub address: String,
    pub csp: Option<Value>,
    pub permissions: Option<Value>,
    pub border: bool,
}

impl Reference {
    pub fn same(&self, other: &Self) -> bool {
        (&self.attachment, &self.server, &self.tool, &self.address)
            == (
                &other.attachment,
                &other.server,
                &other.tool,
                &other.address,
            )
    }

    /// Only takes an app whose server and tool are those of the call, so that no tool can pass its
    /// page off as the app of another server.
    pub fn read(item: &Value) -> Option<Self> {
        if item["type"] != "dynamic_tool" {
            return None;
        }
        let app = &item["output"]["t3McpApp"];
        let name = |value: &Value| {
            let name = value.as_str()?;
            let fits = !name.trim().is_empty() && name.encode_utf16().count() <= NAME;
            fits.then(|| name.to_owned())
        };
        let (server, tool) = (name(&app["server"])?, name(&app["tool"])?);
        let called = item["toolName"].as_str()?;
        if called != format!("{server}.{tool}") && called != claude_name(&server, &tool) {
            return None;
        }
        let address = app["resourceUri"].as_str()?;
        if !address.starts_with("ui://") || address.encode_utf16().count() > ADDRESS {
            return None;
        }
        let (thread, id) = (item["threadId"].as_str()?, item["id"].as_str()?);
        let live = matches!(
            item["status"].as_str(),
            Some("pending" | "running" | "waiting")
        );
        Some(Self {
            id: format!("mcp-app:{id}"),
            thread: thread.to_owned(),
            item: id.to_owned(),
            revision: match item["updatedAt"].as_str() {
                Some(at) if !live => at.to_owned(),
                _ => "live".to_owned(),
            },
            attachment: name(&app["attachmentId"])?,
            server,
            tool,
            address: address.to_owned(),
            csp: csp(&app["csp"]),
            permissions: permissions(&app["permissions"]),
            border: app["prefersBorder"] == true,
        })
    }

    pub fn file_name(&self) -> String {
        let mut name = String::new();
        for char in self.tool.chars() {
            if char.is_ascii_alphanumeric() || "_.-".contains(char) {
                name.push(char);
            } else if !name.ends_with('\u{0}') {
                name.push('\u{0}');
            }
        }
        let name: String = name.replace('\u{0}', "-").chars().take(80).collect();
        let name = if name.is_empty() { "app" } else { &name };
        format!("{name}.html")
    }

    /// What the frame of the app may use, as its `allow` attribute.
    pub fn allows(&self) -> String {
        let features = [
            ("camera", "camera"),
            ("microphone", "microphone"),
            ("geolocation", "geolocation"),
            ("clipboardWrite", "clipboard-write"),
        ];
        let asks = |key: &str| {
            self.permissions
                .as_ref()
                .is_some_and(|p| p[key].is_object())
        };
        let asked = features.into_iter().filter(|(key, _)| asks(key));
        asked.map(|(_, name)| name).collect::<Vec<_>>().join("; ")
    }
}

/// How Claude Code names a tool of a server.
fn claude_name(server: &str, tool: &str) -> String {
    let safe = |name: &str| -> String {
        let keep = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        name.chars()
            .map(|c| if keep(c) { c } else { '_' })
            .collect()
    };
    let mut part = safe(server);
    if server.starts_with("claude.ai ") {
        while part.contains("__") {
            part = part.replace("__", "_");
        }
        part = part.trim_matches('_').to_owned();
    }
    format!("mcp__{part}__{}", safe(tool))
}

/// A scheme and a host that may begin with a wildcard, so that no entry widens the policy.
fn origin(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let Some((scheme, rest)) = lower.split_once("://") else {
        return false;
    };
    let rest = rest.strip_prefix("*.").unwrap_or(rest);
    let (host, port) = match rest.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (rest, None),
    };
    let label = |label: &str| {
        !label.is_empty()
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    text.len() <= NAME
        && matches!(scheme, "http" | "https" | "ws" | "wss")
        && host.split('.').all(label)
        && port.is_none_or(|port| {
            (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit())
        })
}

fn csp(value: &Value) -> Option<Value> {
    let mut read = Map::new();
    for key in [
        "connectDomains",
        "resourceDomains",
        "frameDomains",
        "baseUriDomains",
    ] {
        let all = value[key].as_array().into_iter().flatten();
        let kept = all.filter_map(Value::as_str).filter(|text| origin(text));
        let kept: Vec<_> = kept.take(DOMAINS).collect();
        if !kept.is_empty() {
            read.insert(key.to_owned(), json!(kept));
        }
    }
    (!read.is_empty()).then_some(Value::Object(read))
}

fn permissions(value: &Value) -> Option<Value> {
    let keys = ["camera", "microphone", "geolocation", "clipboardWrite"];
    let asked = keys.into_iter().filter(|key| value[key].is_object());
    let read: Map<_, _> = asked.map(|key| (key.to_owned(), json!({}))).collect();
    (!read.is_empty()).then_some(Value::Object(read))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(tool: &str) -> Value {
        json!({"id":"i","threadId":"t","type":"dynamic_tool","toolName":tool,"status":"completed",
            "updatedAt":"2026-01-01T00:00:00Z","output":{"t3McpApp":{
                "attachmentId":"a","server":"claude.ai  Maps","tool":"show map","resourceUri":"ui://maps/view",
                "csp":{"connectDomains":["https://*.maps.dev:443","https://maps.dev; script-src *","javascript:"]},
                "permissions":{"geolocation":{},"camera":true,"clipboardWrite":{}},"prefersBorder":true}}})
    }

    #[test]
    fn an_app_belongs_to_the_tool_that_answered_with_it() {
        let app = Reference::read(&item("mcp__claude_ai_Maps__show_map")).unwrap();
        assert_eq!(
            app.csp,
            Some(json!({"connectDomains":["https://*.maps.dev:443"]}))
        );
        assert_eq!(app.allows(), "geolocation; clipboard-write");
        assert_eq!(app.file_name(), "show-map.html");
        assert_eq!(app.id, "mcp-app:i");
        assert!(Reference::read(&item("claude.ai  Maps.show map")).is_some());
        for tool in ["mcp__other__show_map", "other.show map", "show map"] {
            assert_eq!(Reference::read(&item(tool)), None);
        }
        let mut web = item("claude.ai  Maps.show map");
        web["output"]["t3McpApp"]["resourceUri"] = json!("https://maps.dev");
        assert_eq!(Reference::read(&web), None);
    }
}
