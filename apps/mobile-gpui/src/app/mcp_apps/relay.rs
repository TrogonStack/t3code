//! The page that holds the frame of an app and passes on what the two sides say.
use serde_json::json;

/// How long the frame may take to hand over its port.
const PATIENCE_MS: u32 = 5_000;

/// Only this page knows the secret, so nothing the app posts by itself passes for it. The proof
/// shows that the frame still holds the document that the environment made for the app.
pub(super) fn page(source: &str, allow: &str, secret: &str, proof: &str) -> String {
    let script = |value: &str| json!(value).to_string().replace('<', "\\u003c");
    PAGE.replace("$PATIENCE", &PATIENCE_MS.to_string())
        .replace("$SECRET", &script(secret))
        .replace("$PROOF", &script(proof))
        .replace("$ALLOW", &script(allow))
        .replace("$SOURCE", &script(source))
}

const PAGE: &str = r#"<!doctype html><html><head><meta name="viewport" content="width=device-width, initial-scale=1">
<style>html,body{margin:0;height:100%;background:transparent}iframe{border:0;display:block;width:100%;height:100%}</style></head>
<body><script>(function(){
var frame=document.createElement("iframe"),secret=$SECRET,proof=$PROOF;
var port,live=true,loaded=false,timeout,unconfirmed=new Map(),probe=0;
var send=function(m){var u=navigator.userActivation;window.webkit.messageHandlers.t3McpApp.postMessage(JSON.stringify({secret:secret,active:!!(u&&u.isActive)&&document.activeElement===frame,message:m}));};
var dispose=function(){
  live=false;
  clearTimeout(timeout);
  if(port){port.onmessage=null;port.close();port=undefined;}
  unconfirmed.clear();
};
var stop=function(reason){dispose();send({t3:reason});};
window.addEventListener("pagehide",function(e){if(e.isTrusted&&live)stop(port?"navigated":"unlinked");});
frame.addEventListener("load",function(){
  if(!live)return;
  if(loaded)stop(port?"navigated":"unlinked");
  else if(!port)timeout=setTimeout(function(){stop("unlinked");},$PATIENCE);
  loaded=true;
});
window.addEventListener("message",function(e){
  if(!live||e.source!==frame.contentWindow)return;
  if(!port){
    if(!e.data||e.data.t3!=="t3-mcp-app-document"||e.data.proof!==proof||e.ports.length!==1){
      for(var candidate of e.ports)candidate.close();
      stop("unlinked");
      return;
    }
    clearTimeout(timeout);
    port=e.ports[0];
    port.onmessage=function(r){
      if(!live||!r.data)return;
      if(r.data.closed===true){stop("navigated");return;}
      var key=r.data.alive;
      if(!unconfirmed.has(key))return;
      var message=unconfirmed.get(key);
      unconfirmed.delete(key);
      send(message);
    };
    return;
  }
  if(unconfirmed.size>=256)return;
  unconfirmed.set(probe,e.data);
  port.postMessage({alive:probe++});
});
window.__t3McpAppReceive=function(m){if(live&&port)port.postMessage({message:m,origin:location.origin});};
frame.setAttribute("sandbox","allow-scripts allow-forms");
frame.setAttribute("allow",$ALLOW);
frame.setAttribute("referrerpolicy","no-referrer");
frame.src=$SOURCE;
document.body.append(frame);
})();</script></body></html>"#;

#[cfg(test)]
#[test]
fn nothing_the_environment_names_can_end_the_script() {
    let page = page(
        "https://a/</script><script>$PROOF",
        "camera",
        "s",
        "</script>",
    );
    assert_eq!(page.matches("</script>").count(), 1);
    assert!(page.contains(r#"setAttribute("sandbox","allow-scripts allow-forms")"#));
    assert!(page.contains(r#"proof="\u003c/script>""#));
    assert!(page.contains(r#"frame.src="https://a/\u003c/script>\u003cscript>$PROOF""#));
}
