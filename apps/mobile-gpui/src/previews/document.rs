//! The page a web view loads to show a stream, built around the bundled stream script.
use serde_json::{Value, json};

const BROWSER: &str = include_str!("../../resources/preview-stream.js");
const DEVICE: &str = include_str!("../../resources/device-stream.js");
const STYLE: &str = "\n<style>
  html, body { height: 100%; overflow: hidden; }
  body { margin: 0; }
  body > div { position: fixed; left: 0; top: 0; width: 100%; height: 100%; overflow: hidden; }
  canvas, video { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; }
  canvas { touch-action: none; user-select: none; -webkit-user-select: none; -webkit-touch-callout: none; }
  video { pointer-events: none; }
  .agent-cursor { position: absolute; left: 0; top: 0; width: 20px; height: 20px; pointer-events: none; opacity: 0; transition: opacity 150ms ease-out, transform 150ms ease-out; }
  .agent-cursor svg { position: relative; display: block; filter: drop-shadow(0 1px 1px rgba(0,0,0,.35)); }
  .agent-cursor .ping { position: absolute; left: 2px; top: 2px; width: 16px; height: 16px; border-radius: 50%; background: rgba(59,130,246,.3); animation: agent-cursor-ping 600ms ease-out forwards; }
  @keyframes agent-cursor-ping { from { transform: scale(.6); opacity: 1; } to { transform: scale(2.2); opacity: 0; } }
  @media (prefers-reduced-motion: reduce) { .agent-cursor { transition: none; } .agent-cursor .ping { animation: none; opacity: 0; } }
  textarea { position: fixed; left: 0; top: 0; width: 1px; height: 1px; padding: 0; margin: -1px; border: 0; overflow: hidden; clip: rect(0, 0, 0, 0); white-space: nowrap; font-size: 16px; }
</style>";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Viewer {
    Browser,
    Device,
}

impl Viewer {
    fn parts(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Browser => ("T3PreviewStream", BROWSER, STYLE),
            Self::Device => ("T3DeviceStream", DEVICE, ""),
        }
    }

    /// Runs one of the viewer's functions, unless its page has not started or has ended.
    pub fn call(self, function: &str, argument: Option<&Value>) -> String {
        let argument = argument.map(Value::to_string).unwrap_or_default();
        format!("window.{}?.{function}({argument}); true;", self.parts().0)
    }
}

fn in_script(value: &Value) -> String {
    value.to_string().replace('<', "\\u003c")
}

/// `stopped` is what the page reports when its script breaks.
pub fn page(viewer: Viewer, config: &Value, stopped: &str) -> String {
    let (name, script, style) = viewer.parts();
    let failed = json!({"type":"status","status":"error","detail":stopped});
    let fail = format!(
        "window.ReactNativeWebView.postMessage(JSON.stringify({}));",
        in_script(&failed)
    );
    let config = in_script(config);
    let script = script
        .replace("</script", "<\\/script")
        .replace("</SCRIPT", "<\\/SCRIPT");
    format!(
        "<!doctype html><html><head><meta name=\"viewport\" content=\"width=device-width,\
        initial-scale=1,maximum-scale=1,user-scalable=no\">{style}</head><body><script>\
        window.addEventListener(\"error\",function(){{{fail}}});\
        window.addEventListener(\"unhandledrejection\",function(){{{fail}}});\n{script}\n\
        try{{{name}.start({config});}}catch{{{fail}}}</script></body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_in_a_page_can_end_its_script_early() {
        for viewer in [Viewer::Browser, Viewer::Device] {
            let config = json!({"tabId":"</script><script>alert(1)"});
            let page = page(viewer, &config, "</script>");
            assert_eq!(page.to_ascii_lowercase().matches("</script").count(), 1);
        }
        assert_eq!(
            Viewer::Device.call("command", Some(&json!("home"))),
            "window.T3DeviceStream?.command(\"home\"); true;"
        );
    }
}
