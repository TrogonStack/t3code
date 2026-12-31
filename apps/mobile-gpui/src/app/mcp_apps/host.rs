//! What an app may ask of us, and what it is told, in the words of the MCP Apps protocol.
use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde_json::{Map, Value, json};

const PROTOCOL: &str = "2026-01-26";
const MESSAGE_BYTES: usize = 256 * 1024;
const REQUESTS: usize = 16;
const FILE_NAME: usize = 200;

pub(super) const DECLINED: &str = "Declined by the user.";

/// The call of the tool that made the app.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Call {
    pub arguments: Value,
    pub result: Option<Value>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Ask {
    Tool { name: String, arguments: Value },
    Resource(String),
    Link(String),
    Message(String),
    Full(bool),
    Context(Value),
    Files(Vec<Download>),
}

#[derive(Debug, PartialEq)]
pub(super) struct Download {
    pub name: String,
    pub source: Source,
}

#[derive(Debug, PartialEq)]
pub(super) enum Source {
    Bytes(Vec<u8>),
    Resource(String),
}

/// What there is to do after the app said something.
#[derive(Debug, PartialEq)]
pub(super) enum Act {
    Post(Value),
    /// The answer goes back through `Host::answer` with the same id.
    Do(Value, Ask),
    Height(f64),
    /// The app wants to be closed.
    Close,
    /// The app is done and its page may go.
    Done,
}

#[derive(Default)]
pub(super) struct Host {
    ready: bool,
    over: bool,
    call: Option<Call>,
    call_sent: bool,
    pending: usize,
    told: Option<Value>,
    modes: Option<Vec<String>>,
    farewell: bool,
}

/// The facts about the app that it hears when it starts.
pub(super) struct About<'a> {
    pub csp: &'a Option<Value>,
    pub permissions: &'a Option<Value>,
}

const FAREWELL: &str = "t3-host-0";

impl Host {
    pub fn receive(&mut self, data: &Value, about: &About, context: &Value) -> Vec<Act> {
        if self.over || data["jsonrpc"] != "2.0" {
            return vec![];
        }
        let id = Some(&data["id"]).filter(|id| id.is_string() || id.is_number());
        let method = data["method"].as_str();
        if data.to_string().len() > MESSAGE_BYTES {
            let id = id.filter(|_| method.is_some());
            return id
                .map(|id| fail(id, -32600, "Message too large."))
                .into_iter()
                .collect();
        }
        let empty = Value::Object(Map::new());
        let params = Some(&data["params"]).filter(|p| p.is_object());
        let params = params.unwrap_or(&empty);
        match (method, id) {
            (None, Some(id)) => {
                let answers = data.get("result").is_some() || data.get("error").is_some();
                if self.farewell && answers && *id == FAREWELL {
                    self.over = true;
                    return vec![Act::Done];
                }
                vec![]
            }
            (None, None) => vec![],
            (Some(method), Some(id)) => vec![self.request(id, method, params, about, context)],
            (Some(method), None) => self.notice(method, params, context),
        }
    }

    fn request(
        &mut self,
        id: &Value,
        method: &str,
        params: &Value,
        about: &About,
        context: &Value,
    ) -> Act {
        let wrong = |message| fail(id, -32602, message);
        let ask = match method {
            "ui/initialize" => {
                let modes = params["appCapabilities"]["availableDisplayModes"].as_array();
                self.modes = modes.map(|modes| {
                    let modes = modes.iter().filter_map(Value::as_str);
                    modes.map(str::to_owned).collect()
                });
                self.told = Some(context.clone());
                let mut sandbox = Map::new();
                let facts = [("csp", about.csp), ("permissions", about.permissions)];
                for (key, value) in facts {
                    if let Some(value) = value {
                        sandbox.insert(key.to_owned(), value.clone());
                    }
                }
                return answer(
                    id,
                    json!({
                        "protocolVersion": PROTOCOL,
                        "hostInfo": {"name": "t3-code", "version": env!("CARGO_PKG_VERSION")},
                        "hostCapabilities": {
                            "openLinks": {},
                            "serverTools": {},
                            "serverResources": {},
                            "logging": {},
                            "message": {"text": {}},
                            "updateModelContext": {"text": {}, "structuredContent": {}},
                            "downloadFile": {},
                            "sandbox": sandbox,
                        },
                        "hostContext": context,
                    }),
                );
            }
            "ping" => return answer(id, json!({})),
            "tools/call" => {
                let arguments = match &params["arguments"] {
                    Value::Null => json!({}),
                    arguments => arguments.clone(),
                };
                match params["name"].as_str() {
                    Some(name) if !name.trim().is_empty() && arguments.is_object() => Ask::Tool {
                        name: name.to_owned(),
                        arguments,
                    },
                    _ => return wrong("tools/call needs a tool name and object arguments."),
                }
            }
            "resources/read" => match params["uri"].as_str() {
                Some(uri) if !uri.trim().is_empty() => Ask::Resource(uri.to_owned()),
                _ => return wrong("resources/read needs a uri."),
            },
            "ui/open-link" => match params["url"].as_str() {
                Some(url) if is_web(url) => Ask::Link(url.to_owned()),
                _ => return wrong("Only http(s) links can be opened."),
            },
            "ui/message" => {
                let one = std::slice::from_ref(&params["content"]);
                let blocks = params["content"].as_array().map_or(one, Vec::as_slice);
                let text = |block: &Value| match block["type"] == "text" {
                    true => block["text"].as_str().map(str::to_owned),
                    false => None,
                };
                let texts: Option<Vec<String>> = blocks.iter().map(text).collect();
                let texts = texts.filter(|t| !t.is_empty() && params["role"] == "user");
                let Some(texts) = texts else {
                    return wrong("Only text messages from the user role are supported.");
                };
                match texts.join("\n").trim() {
                    "" => return wrong("ui/message needs non-empty text."),
                    text => Ask::Message(text.to_owned()),
                }
            }
            "ui/request-display-mode" => {
                let now = context["displayMode"].as_str().unwrap_or("inline");
                let mode = params["mode"].as_str().unwrap_or_default();
                let declared = self.modes.as_ref();
                let allowed = matches!(mode, "inline" | "fullscreen")
                    && declared.is_none_or(|modes| modes.iter().any(|known| known == mode));
                if !allowed || mode == now {
                    return answer(id, json!({"mode": now}));
                }
                Ask::Full(mode == "fullscreen")
            }
            "ui/update-model-context" => {
                let mut kept = Map::new();
                for (key, fits) in [
                    ("content", Value::is_array as fn(&Value) -> bool),
                    ("structuredContent", Value::is_object),
                ] {
                    match params.get(key) {
                        None => {}
                        Some(value) if fits(value) => {
                            kept.insert(key.to_owned(), value.clone());
                        }
                        Some(_) => {
                            return wrong(
                                "Model context needs content blocks or an object of structured content.",
                            );
                        }
                    }
                }
                Ask::Context(Value::Object(kept))
            }
            "ui/download-file" => match downloads(&params["contents"]) {
                Some(files) => Ask::Files(files),
                None => {
                    return wrong("ui/download-file needs embedded resources or resource links.");
                }
            },
            _ => return fail(id, -32601, &format!("Method not found: {method}")),
        };
        if self.pending >= REQUESTS {
            return fail(id, -32000, "Too many requests in flight.");
        }
        self.pending += 1;
        Act::Do(id.clone(), ask)
    }

    fn notice(&mut self, method: &str, params: &Value, context: &Value) -> Vec<Act> {
        match method {
            "ui/notifications/initialized" if !self.ready => {
                self.ready = true;
                let mut acts = self.send_call();
                acts.extend(self.tell(context));
                acts
            }
            "ui/notifications/size-changed" => {
                let height = params["height"].as_f64();
                height.map(Act::Height).into_iter().collect()
            }
            "ui/notifications/request-teardown" => vec![Act::Close],
            _ => vec![],
        }
    }

    /// Finishes a request the app is waiting for.
    pub fn answer(&mut self, id: &Value, result: Result<Value, String>) -> Option<Act> {
        self.pending = self.pending.saturating_sub(1);
        (!self.over).then(|| match result {
            Ok(result) => answer(id, result),
            Err(message) => fail(id, -32000, &message),
        })
    }

    pub fn set_call(&mut self, call: Call) -> Vec<Act> {
        if self.over {
            return vec![];
        }
        if !self.call_sent {
            if self.call.as_ref().is_none_or(|call| call.result.is_none()) {
                self.call = Some(call);
            }
            return self.send_call();
        }
        // The app already has the input, so it only needs the result, once.
        match (&mut self.call, call.result) {
            (Some(known), Some(result)) if known.result.is_none() => {
                known.result = Some(result.clone());
                vec![notify("ui/notifications/tool-result", tool_result(&result))]
            }
            _ => vec![],
        }
    }

    fn send_call(&mut self) -> Vec<Act> {
        let Some(call) = self.call.as_ref().filter(|_| self.ready && !self.call_sent) else {
            return vec![];
        };
        self.call_sent = true;
        let arguments = Some(&call.arguments).filter(|arguments| arguments.is_object());
        let arguments = arguments.cloned().unwrap_or_else(|| json!({}));
        let input = json!({"arguments": arguments});
        let result = call.result.as_ref();
        let result = result.map(|r| notify("ui/notifications/tool-result", tool_result(r)));
        let mut acts = vec![notify("ui/notifications/tool-input", input)];
        acts.extend(result);
        acts
    }

    /// Tells the app what changed around it. Before it is ready it may hear nothing.
    pub fn tell(&mut self, context: &Value) -> Option<Act> {
        let told = self.told.as_mut().filter(|_| self.ready && !self.over)?;
        let changes: Map<_, _> = context
            .as_object()?
            .iter()
            .filter(|(key, value)| told.get(key.as_str()) != Some(value))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        *told = context.clone();
        (!changes.is_empty())
            .then(|| notify("ui/notifications/host-context-changed", changes.into()))
    }

    /// Asks the app to wrap up. Without an answer there is nothing to wait for.
    pub fn farewell(&mut self) -> Option<Act> {
        if self.over || !self.ready || self.farewell {
            self.over |= !self.ready;
            return None;
        }
        self.farewell = true;
        Some(Act::Post(json!({
            "jsonrpc": "2.0", "id": FAREWELL, "method": "ui/resource-teardown", "params": {},
        })))
    }

    pub fn dispose(&mut self) {
        self.over = true;
    }
}

fn answer(id: &Value, result: Value) -> Act {
    Act::Post(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn fail(id: &Value, code: i32, message: &str) -> Act {
    let error = json!({"code": code, "message": message});
    Act::Post(json!({"jsonrpc": "2.0", "id": id, "error": error}))
}

fn notify(method: &str, params: Value) -> Act {
    Act::Post(json!({"jsonrpc": "2.0", "method": method, "params": params}))
}

fn is_web(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Leaves out what the kit of the app would refuse the whole result over.
pub(super) fn tool_result(result: &Value) -> Value {
    let known = |block: &&Value| {
        let has = |keys: &[&str]| keys.iter().all(|key| block[key].is_string());
        match block["type"].as_str() {
            Some("text") => has(&["text"]),
            Some("image" | "audio") => has(&["data", "mimeType"]),
            Some("resource_link") => has(&["uri", "name"]),
            Some("resource") => {
                let resource = &block["resource"];
                resource["uri"].is_string()
                    && (resource["text"].is_string() || resource["blob"].is_string())
            }
            _ => false,
        }
    };
    let content = result["content"].as_array().into_iter().flatten();
    let content: Vec<_> = content.filter(known).collect();
    let mut kept = json!({"content": content});
    for key in ["structuredContent", "_meta"] {
        if result[key].is_object() {
            kept[key] = result[key].clone();
        }
    }
    if result["isError"] == true {
        kept["isError"] = json!(true);
    }
    kept
}

pub(super) fn bytes(content: &Value) -> Option<Vec<u8>> {
    if let Some(text) = content["text"].as_str() {
        return Some(text.as_bytes().to_vec());
    }
    BASE64_STANDARD.decode(content["blob"].as_str()?).ok()
}

fn file_name(uri: &Value, name: &Value) -> String {
    let named = name.as_str().filter(|name| !name.trim().is_empty());
    let raw = named.unwrap_or_else(|| {
        let path = uri.as_str().and_then(|uri| uri.split(['?', '#']).next());
        let last = path.and_then(|path| path.rsplit('/').find(|part| !part.is_empty()));
        last.unwrap_or("download")
    });
    let mut safe = String::new();
    let mut units = 0;
    for char in raw.chars() {
        let char = if r#"\/:*?"<>|"#.contains(char) || (char as u32) < 32 {
            '-'
        } else {
            char
        };
        units += char.len_utf16();
        if units > FILE_NAME {
            break;
        }
        safe.push(char);
    }
    safe
}

fn downloads(contents: &Value) -> Option<Vec<Download>> {
    let contents = contents.as_array().filter(|all| !all.is_empty())?;
    let read = |entry: &Value| {
        let resource = &entry["resource"];
        Some(match entry["type"].as_str()? {
            "resource" if resource.is_object() => Download {
                name: file_name(&resource["uri"], &resource["name"]),
                source: Source::Bytes(bytes(resource)?),
            },
            "resource_link" => Download {
                name: file_name(&entry["uri"], &entry["name"]),
                source: Source::Resource(entry["uri"].as_str()?.to_owned()),
            },
            _ => return None,
        })
    };
    contents.iter().map(read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABOUT: About = About {
        csp: &None,
        permissions: &None,
    };

    fn say(host: &mut Host, id: Option<u64>, method: &str, params: Value) -> Vec<Act> {
        let mut data = json!({"jsonrpc":"2.0","method":method,"params":params});
        if let Some(id) = id {
            data["id"] = json!(id);
        }
        let context = json!({"displayMode":"inline","theme":"dark"});
        host.receive(&data, &ABOUT, &context)
    }

    fn error(acts: &[Act]) -> i64 {
        match acts {
            [Act::Post(post)] => post["error"]["code"].as_i64().unwrap_or(0),
            _ => 0,
        }
    }

    #[test]
    fn an_app_hears_its_call_once_it_is_ready_and_the_result_only_once() {
        let mut host = Host::default();
        let call = |result: Option<&str>| {
            Call {
            arguments: json!({"q":1}),
            result: result.map(|text| {
                json!({"content":[{"type":"text","text":text},{"type":"image"}],"_meta":null})
            }),
        }
        };
        assert_eq!(host.set_call(call(None)), []);
        assert_eq!(host.tell(&json!({"theme":"light"})), None);
        say(&mut host, Some(1), "ui/initialize", json!({}));
        let started = say(&mut host, None, "ui/notifications/initialized", json!({}));
        assert_eq!(
            started,
            [notify(
                "ui/notifications/tool-input",
                json!({"arguments":{"q":1}})
            )]
        );
        assert_eq!(
            host.set_call(call(Some("a"))),
            [notify(
                "ui/notifications/tool-result",
                json!({"content":[{"type":"text","text":"a"}]})
            )]
        );
        assert_eq!(host.set_call(call(Some("b"))), []);
        assert_eq!(
            host.tell(&json!({"displayMode":"inline","theme":"light"})),
            Some(notify(
                "ui/notifications/host-context-changed",
                json!({"theme":"light"})
            ))
        );
        host.farewell().unwrap();
        let bye = json!({"jsonrpc":"2.0","id":FAREWELL,"result":{}});
        assert_eq!(host.receive(&bye, &ABOUT, &json!({})), [Act::Done]);
        assert_eq!(say(&mut host, Some(2), "ping", json!({})), []);
    }

    #[test]
    fn requests_that_reach_outside_are_checked_before_anyone_is_asked() {
        let mut host = Host::default();
        for (method, params) in [
            ("ui/open-link", json!({"url":"javascript:alert(1)"})),
            ("ui/open-link", json!({"url":"t3code://threads/a/b"})),
            ("tools/call", json!({"name":" "})),
            ("tools/call", json!({"name":"a","arguments":[]})),
            (
                "ui/message",
                json!({"role":"assistant","content":{"type":"text","text":"a"}}),
            ),
            (
                "ui/message",
                json!({"role":"user","content":[{"type":"image"}]}),
            ),
            (
                "ui/download-file",
                json!({"contents":[{"type":"resource","resource":{}}]}),
            ),
            ("ui/update-model-context", json!({"content":"a"})),
        ] {
            assert_eq!(
                error(&say(&mut host, Some(1), method, params)),
                -32602,
                "{method}"
            );
        }
        assert_eq!(
            error(&say(&mut host, Some(1), "fs/read", json!({}))),
            -32601
        );
        let big = json!({"url":"https://a".repeat(MESSAGE_BYTES / 8)});
        assert_eq!(error(&say(&mut host, Some(1), "ui/open-link", big)), -32600);
        let files = json!({"contents":[{"type":"resource_link","uri":"ui://a/b.txt?c"},
            {"type":"resource","resource":{"uri":"","name":"../x","blob":"aGk="}}]});
        let asked = say(&mut host, Some(1), "ui/download-file", files);
        let [Act::Do(_, Ask::Files(files))] = &asked[..] else {
            panic!("{asked:?}")
        };
        assert_eq!((&*files[0].name, &*files[1].name), ("b.txt", "..-x"));
        assert_eq!(files[1].source, Source::Bytes(b"hi".to_vec()));
        for _ in 1..REQUESTS {
            let act = say(
                &mut host,
                Some(1),
                "resources/read",
                json!({"uri":"ui://a"}),
            );
            assert!(matches!(act[..], [Act::Do(..)]));
        }
        let act = say(
            &mut host,
            Some(1),
            "resources/read",
            json!({"uri":"ui://a"}),
        );
        assert_eq!(error(&act), -32000);
    }

    #[test]
    fn a_mode_the_app_did_not_declare_leaves_it_where_it_is() {
        let mut host = Host::default();
        let capable = json!({"appCapabilities":{"availableDisplayModes":["inline"]}});
        say(&mut host, Some(1), "ui/initialize", capable);
        let full = json!({"mode":"fullscreen"});
        let stays = answer(&json!(2), json!({"mode":"inline"}));
        assert_eq!(
            say(&mut host, Some(2), "ui/request-display-mode", full.clone()),
            [stays]
        );
        say(&mut host, Some(1), "ui/initialize", json!({}));
        let asked = say(&mut host, Some(2), "ui/request-display-mode", full);
        assert_eq!(asked, [Act::Do(json!(2), Ask::Full(true))]);
    }
}
