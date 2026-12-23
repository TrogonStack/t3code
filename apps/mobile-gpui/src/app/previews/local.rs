//! A page of the environment's own localhost, loaded on this device through a tunnel.
use super::super::*;
use super::{Content, bridge, browser::Browser, stream};
use crate::net::thread_calls::Method;
use crate::previews::address;
use serde_json::{Value, json};
use std::time::Duration;

pub(super) struct Local {
    requested: String,
    /// The address the page is at, once it has one.
    at: Option<String>,
    back: bool,
    failure: Option<Failed>,
    /// The page has been asked for, so trying again repeats what it did last.
    loaded: bool,
    run: u64,
    port: Option<u64>,
    /// Why the tunnel's last connection was refused.
    cause: Option<String>,
    /// The streamed tab to go back to.
    under: Option<String>,
    _tunnel: Option<gpui::Task<()>>,
}

#[derive(PartialEq)]
enum Failed {
    /// This version of iOS cannot send a page through a tunnel.
    Unsupported,
    Page(Option<String>),
}

/// Which explanation a page that did not load gets.
#[derive(Debug, PartialEq)]
enum Reason {
    Outdated,
    Disconnected,
    Unreachable,
}

fn reason(cause: Option<&str>, connected: bool) -> Reason {
    match cause {
        Some("outdated") => Reason::Outdated,
        Some("environment") => Reason::Disconnected,
        _ if !connected => Reason::Disconnected,
        _ => Reason::Unreachable,
    }
}

impl Local {
    fn new(url: String, under: Option<String>) -> Self {
        Self {
            requested: url,
            at: None,
            back: false,
            failure: None,
            loaded: false,
            run: stream::next_run(),
            port: None,
            cause: None,
            under,
            _tunnel: None,
        }
    }
}

impl App {
    /// The address a link to the environment's localhost has on this device, if it can open there.
    pub(in crate::app) fn local_address(&self, url: &str) -> Option<String> {
        let off = self.panel_env()?.info.as_ref()?.preview_tunnel_off;
        address::loopback(url).filter(|_| !off)
    }

    pub(in crate::app) fn open_local(
        &mut self,
        url: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cover_with(|_| Content::Local(Local::new(url, None)), window, cx);
        self.reach_local(cx);
    }

    /// Shows the streamed tab's page in its place, from this device.
    pub(super) fn open_tab_here(&mut self, cx: &mut Context<Self>) {
        let Some((browser, tab)) = self.browser() else {
            return;
        };
        let under = Some(browser.tab.clone());
        let Some(url) = self.local_address(&tab.url) else {
            return;
        };
        if let Some(open) = &mut self.previews.open {
            bridge::send(open.page.id, &json!({"type":"stop"}));
            open.content = Content::Local(Local::new(url, under));
            self.reach_local(cx);
        }
    }

    fn local_page(&mut self) -> Option<(u64, &mut Local)> {
        let open = self.previews.open.as_mut()?;
        match &mut open.content {
            Content::Local(local) => Some((open.page.id, local)),
            _ => None,
        }
    }

    /// Opens the tunnel, on the port it had before if any, and then the page.
    pub(super) fn reach_local(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.previews.watch.as_ref().map(|watch| watch.key.owner) else {
            return;
        };
        let Some((_, local)) = self.local_page() else {
            return;
        };
        local._tunnel = None;
        let payload = local
            .port
            .map_or_else(|| json!({}), |port| json!({ "port": port }));
        let answers = self.call_on(owner, Method::Tunnel, payload);
        let task = cx.spawn(async move |this, cx| {
            let mut first = true;
            loop {
                let answer = match &answers {
                    Some(answers) => answers.recv().await.ok(),
                    None => None,
                };
                let more = this.update(cx, |app, cx| {
                    cx.notify();
                    let Some((_, local)) = app.local_page() else {
                        return false;
                    };
                    match answer {
                        Some(Ok(answer)) if first => {
                            local.port = answer["port"].as_u64();
                            app.load_local();
                            true
                        }
                        Some(Ok(answer)) => {
                            local.cause = answer["cause"].as_str().map(str::to_owned);
                            true
                        }
                        _ => {
                            if first {
                                local.cause = Some("environment".into());
                                local.failure = Some(Failed::Page(None));
                            }
                            false
                        }
                    }
                });
                first = false;
                if !matches!(more, Ok(true)) {
                    return;
                }
            }
        });
        if let Some((_, local)) = self.local_page() {
            local._tunnel = Some(task);
        }
        cx.notify();
    }

    fn load_local(&mut self) {
        let Some(watch) = &self.previews.watch else {
            return;
        };
        let key = self
            .environments
            .iter()
            .find(|env| env.id == watch.key.owner)
            .map(|env| env.base.clone());
        let Some((page, local)) = self.local_page() else {
            return;
        };
        let again = std::mem::replace(&mut local.loaded, true);
        // A page that already shows keeps running on the tunnel that just came back.
        if again && local.failure.is_none() {
            return;
        }
        local.failure = None;
        let command = if again {
            json!({"type":"go","way":"reload"})
        } else {
            json!({
                "type":"load",
                "url": local.requested,
                "port": local.port,
                "key": key,
                "run": local.run,
            })
        };
        bridge::send(page, &command);
    }

    /// Loads another address. The person's own wish, so an earlier failure no longer shows.
    fn visit_local(&mut self, url: String, cx: &mut Context<Self>) {
        let Some((_, local)) = self.local_page() else {
            return;
        };
        local.requested = url;
        local.at = None;
        local.failure = None;
        local.loaded = false;
        if local.port.is_some() && local._tunnel.is_some() {
            self.load_local();
            return cx.notify();
        }
        self.reach_local(cx);
    }

    /// iOS closes listening ports of an app that is not on the screen.
    pub(super) fn local_seen(&mut self, cx: &mut Context<Self>) {
        if self
            .local_page()
            .is_some_and(|(_, local)| local.port.is_some())
        {
            self.reach_local(cx);
        }
    }

    pub(super) fn local_event(&mut self, kind: &str, event: &Value, cx: &mut Context<Self>) {
        let text = |key: &str| {
            event[key]
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        let Some((page, local)) = self.local_page() else {
            return;
        };
        let current = event["run"].as_u64() == Some(local.run);
        match kind {
            "page" if current => {
                if let Some(url) = text("url").filter(|url| url != "about:blank") {
                    local.at = Some(url);
                }
                local.back = event["back"] == true;
                if event["loading"] == true {
                    local.failure = None;
                }
            }
            "failed" if current => {
                if let Some(url) = text("url") {
                    local.requested = url;
                }
                local.failure = Some(Failed::Page(text("debug")));
            }
            "unsupported" if current => local.failure = Some(Failed::Unsupported),
            "address" => {
                let typed = event["text"].as_str().unwrap_or_default();
                match address::normalize(typed) {
                    Some(url) => self.visit_local(address::for_device(&url), cx),
                    None => self.bad_address(cx),
                }
            }
            "tap" => match event["id"].as_str() {
                Some("close") => self.leave_local(cx),
                Some("back") => bridge::send(page, &json!({"type":"go","way":"back"})),
                Some("reload" | "retry") => {
                    if local.failure.is_some() {
                        self.reach_local(cx);
                    } else {
                        bridge::send(page, &json!({"type":"go","way":"reload"}));
                    }
                }
                _ => {}
            },
            _ => return,
        }
        cx.notify();
    }

    fn leave_local(&mut self, cx: &mut Context<Self>) {
        let Some((page, local)) = self.local_page() else {
            return;
        };
        let under = local.under.take();
        let tab = under.filter(|tab| {
            self.previews
                .tabs()
                .is_some_and(|tabs| tabs.find(tab).is_some())
        });
        let (Some(tab), Some(open)) = (tab, &mut self.previews.open) else {
            return self.close_preview(cx);
        };
        open.content = Content::Browser(Browser::new(page, tab));
        self.start_stream(page, Duration::ZERO, cx);
    }

    pub(super) fn local_view(&self, local: &Local) -> Option<Value> {
        let watch = self.previews.watch.as_ref()?;
        let env = self
            .environments
            .iter()
            .find(|env| env.id == watch.key.owner)?;
        let off = env
            .info
            .as_ref()
            .is_some_and(|info| info.preview_tunnel_off);
        let failed = local.failure.is_some();
        let at = local.at.as_deref().filter(|_| !failed);
        let mut bar = json!({
            "tab": "local",
            "editable": true,
            "back": local.back,
            "hold": failed,
            "tinted": !failed && !off,
            "buttons": [],
        });
        self.bar_words(&mut bar, at.unwrap_or(&local.requested));
        let notice = if off || failed {
            self.local_notice(local, env, off, watch.key.epoch.is_some())
        } else {
            Value::Null
        };
        Some(json!({"bar":bar,"notice":notice}))
    }

    fn local_notice(&self, local: &Local, env: &Environment, off: bool, connected: bool) -> Value {
        let name = draft::machine_name(env);
        let words = |text: &str| {
            self.local(text)
                .replace("{environment}", &name)
                .replace("{host}", &address::host(&local.requested))
                .replace("{port}", &address::port(&local.requested))
        };
        if off {
            return json!({
                "title": words("{environment} doesn't share its localhost"),
                "text": words(
                    "The preview tunnel is off there, so its local servers only open in the streamed browser."
                ),
            });
        }
        let debug = match &local.failure {
            Some(Failed::Page(debug)) => debug.clone(),
            _ => {
                return json!({
                    "title": words("This device can't open localhost pages"),
                    "text": words("{reason} You can still use the streamed browser for this tab.")
                        .replace("{reason}", "")
                        .trim_start(),
                });
            }
        };
        let (title, text) = match reason(local.cause.as_deref(), connected) {
            Reason::Outdated => (
                "Update T3 Code on {environment}",
                "{environment} runs a version of T3 Code that can't open its localhost pages on this device. Update it there, then try again.",
            ),
            Reason::Disconnected => (
                "Not connected to {environment}",
                "Pages on {environment}’s localhost load through its connection. Try again once it reconnects.",
            ),
            Reason::Unreachable => (
                "Can't reach {host}",
                "Nothing is listening on port {port} on {environment}. Start the server there, then try again.",
            ),
        };
        json!({
            "title": words(title),
            "text": words(text),
            "button": {"id":"retry","label":self.local("Try again"),"tone":"primary"},
            "debug": debug,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_fails_names_the_side_that_has_to_act() {
        assert_eq!(reason(Some("outdated"), true), Reason::Outdated);
        assert_eq!(reason(Some("environment"), true), Reason::Disconnected);
        assert_eq!(reason(Some("port"), true), Reason::Unreachable);
        assert_eq!(reason(None, false), Reason::Disconnected);
    }
}
