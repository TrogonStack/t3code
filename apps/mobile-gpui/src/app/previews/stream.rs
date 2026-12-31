//! One live stream: getting access to it, starting its page, and following what that says.
use super::super::*;
use super::bridge;
use crate::net::thread_calls::Method;
use crate::previews::devices::Device;
use crate::previews::document::{self, Viewer};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Source {
    Tab {
        id: String,
        /// Whether touches reach the page.
        touch: bool,
    },
    Device(Device),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Failure {
    pub(super) message: String,
    /// The command to run on the host before trying again.
    pub(super) command: Option<String>,
    /// The tab no longer exists.
    pub(super) gone: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Phase {
    /// The app is in the background, so nothing is streamed.
    Off,
    /// Waiting for a ticket, or for the environment to come back.
    Access,
    Refused(String),
    Connecting,
    Streaming,
    Failed(Failure),
}

pub(super) struct Stream {
    pub(super) page: u64,
    pub(super) source: Source,
    pub(super) phase: Phase,
    /// Names one start, so that what an earlier page still says is ignored.
    run: u64,
    refusals: u8,
    /// The page was restarted after it died, and has not streamed since.
    recovered: bool,
    pub(super) facts: Facts,
    _job: Option<gpui::Task<()>>,
}

/// What the running page says about itself. Gone with that page.
#[derive(Default)]
pub(super) struct Facts {
    heard: bool,
    pub(super) control: Option<Value>,
    pub(super) chooser: Option<Value>,
    pub(super) sending: bool,
    pub(super) select: Option<Value>,
    pub(super) picture: (bool, bool),
    /// Touches reach the device.
    pub(super) input: bool,
}

impl Stream {
    pub(super) fn new(page: u64, source: Source) -> Self {
        Self {
            page,
            source,
            phase: Phase::Access,
            run: 0,
            refusals: 0,
            recovered: false,
            facts: Facts::default(),
            _job: None,
        }
    }

    fn viewer(&self) -> Viewer {
        match self.source {
            Source::Tab { .. } => Viewer::Browser,
            Source::Device(_) => Viewer::Device,
        }
    }

    pub(super) fn current(&self, event: &Value) -> bool {
        event["run"].as_u64() == Some(self.run)
    }

    pub(super) fn controls(&self) -> bool {
        self.facts
            .control
            .as_ref()
            .is_some_and(|control| control["controller"] == "you")
    }

    /// The person can act on the page.
    pub(super) fn ready(&self) -> bool {
        self.phase == Phase::Streaming && self.controls()
    }

    pub(super) fn call(&self, function: &str, argument: Option<&Value>) {
        let js = self.viewer().call(function, argument);
        bridge::send(self.page, &json!({"type":"script","js":js}));
    }

    pub(super) fn command(&self, command: Value) {
        self.call("command", Some(&command));
    }

    pub(super) fn halt(&mut self, phase: Phase) {
        self.phase = phase;
        self.facts = Facts::default();
        self._job = None;
        bridge::send(self.page, &json!({"type":"stop"}));
    }

    pub(super) fn waits(&self) -> bool {
        matches!(
            self.phase,
            Phase::Access | Phase::Refused(_) | Phase::Connecting
        )
    }
}

pub(super) fn next_run() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn hex(color: u32) -> String {
    format!("#{color:06x}")
}

impl App {
    fn stream(&mut self, page: u64) -> Option<&mut Stream> {
        self.previews.streams().find(|stream| stream.page == page)
    }

    /// The person asked to try again, so earlier refusals no longer count.
    pub(super) fn retry_stream(&mut self, page: u64, cx: &mut Context<Self>) {
        if let Some(stream) = self.stream(page) {
            stream.refusals = 0;
            stream.recovered = false;
            self.start_stream(page, Duration::ZERO, cx);
        }
    }

    pub(super) fn start_stream(&mut self, page: u64, delay: Duration, cx: &mut Context<Self>) {
        let Some(owner) = self.previews.watch.as_ref().map(|watch| watch.key.owner) else {
            return;
        };
        let away = self.previews.away;
        let Some(stream) = self.stream(page) else {
            return;
        };
        stream.run = next_run();
        stream.halt(if away { Phase::Off } else { Phase::Access });
        if away {
            return cx.notify();
        }
        let job = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let asked = this.update(cx, |app, _| {
                app.call_on(owner, Method::MediaTicket, json!({}))
            });
            let Ok(Some(answer)) = asked else { return };
            let Ok(answer) = answer.recv().await else {
                return;
            };
            let loaded = this.update(cx, |app, cx| {
                cx.notify();
                match answer {
                    Ok(ticket) => app.load_stream(page, owner, &ticket),
                    Err(failure) => {
                        if let Some(stream) = app.stream(page) {
                            stream.phase = Phase::Refused(failure.message);
                        }
                        false
                    }
                }
            });
            if !matches!(loaded, Ok(true)) {
                return;
            }
            cx.background_executor()
                .timer(Duration::from_secs(15))
                .await;
            let _ = this.update(cx, |app, cx| {
                let late = app
                    .stream(page)
                    .is_some_and(|stream| stream.phase == Phase::Connecting && !stream.facts.heard);
                if late {
                    app.fail_viewer(
                        page,
                        "Browser viewer could not start. Reconnect to try again.",
                        "Device viewer could not start. Reconnect to try again.",
                        cx,
                    );
                }
            });
        });
        if let Some(stream) = self.stream(page) {
            stream._job = Some(job);
        }
        cx.notify();
    }

    fn load_stream(&mut self, page: u64, owner: Owner, ticket: &Value) -> bool {
        let Some(base) = self
            .environments
            .iter()
            .find(|env| env.id == owner)
            .map(|env| env.base.trim_end_matches('/').to_owned())
        else {
            return false;
        };
        let Some(thread) = self
            .previews
            .watch
            .as_ref()
            .map(|watch| watch.key.thread.clone())
        else {
            return false;
        };
        let Some((viewer, source, run)) = self
            .stream(page)
            .map(|stream| (stream.viewer(), stream.source.clone(), stream.run))
        else {
            return false;
        };
        let p = self.settings.prefs.appearance.palette();
        let access = |path: &str, query: Value| {
            let http = format!("{base}{path}");
            json!({
                "httpBase": http,
                "wsBase": http.replacen("http", "ws", 1),
                "query": query,
                "credentials": false,
            })
        };
        let (config, stopped, typing) = match &source {
            Source::Tab { id, touch } => (
                json!({
                    "access": access("/api/preview-stream", json!({"wsTicket": ticket})),
                    "threadId": thread,
                    "tabId": id,
                    "interactive": touch,
                    "background": hex(p.bg),
                    "labels": {
                        "page": self.local("Browser page"),
                        "pageInput": self.local("Browser page input"),
                        "pictureInPictureNotReady":
                            self.local("The page has not shown yet. Try again in a moment."),
                        "pictureInPictureUnavailable":
                            self.local("Picture in picture is unavailable."),
                    },
                }),
                self.local("Browser viewer stopped unexpectedly."),
                *touch,
            ),
            Source::Device(device) => (
                self.device_config(
                    device,
                    access(
                        "/api/device-hub",
                        json!({"hostId": device.host, "wsTicket": ticket}),
                    ),
                ),
                self.local("Device viewer stopped unexpectedly."),
                false,
            ),
        };
        let html = document::page(viewer, &config, &stopped);
        bridge::send(
            page,
            &json!({"type":"load","html":html,"run":run,"typing":typing}),
        );
        if let Some(stream) = self.stream(page) {
            stream.phase = Phase::Connecting;
        }
        true
    }

    fn device_config(&self, device: &Device, access: Value) -> Value {
        let p = self.settings.prefs.appearance.palette();
        let screen = if device.ios {
            "iOS Simulator screen"
        } else {
            "Android Emulator screen"
        };
        let mut config = json!({
            "access": access,
            "platform": if device.ios { "ios" } else { "android" },
            "deviceId": device.id,
            "colors": {
                "background": hex(p.bg),
                "foreground": hex(p.text),
                "muted": hex(p.muted),
                "buttonBackground": hex(p.subtle),
                "buttonForeground": hex(p.text),
                "buttonBorder": hex(p.line),
            },
            "labels": {
                "screen": self.local(screen),
                "reconnectingControls": self.local("Reconnecting device controls..."),
            },
        });
        if device.simlock {
            config["serveSimOnly"] = true.into();
        }
        config
    }

    fn fail_stream(&mut self, page: u64, message: String, cx: &mut Context<Self>) {
        self.end_stream(
            page,
            Failure {
                message,
                ..Failure::default()
            },
            cx,
        );
    }

    fn fail_viewer(&mut self, page: u64, browser: &str, device: &str, cx: &mut Context<Self>) {
        let viewer = self.stream(page).map(|stream| stream.viewer());
        let text = self.local(if viewer == Some(Viewer::Device) {
            device
        } else {
            browser
        });
        self.fail_stream(page, text, cx);
    }

    /// What the page says went wrong: plain text, or a sentence with the values that go in it.
    fn stream_detail(&self, detail: &Value) -> Option<String> {
        if let Some(text) = detail.as_str() {
            return Some(self.local(text));
        }
        let mut text = self.local(detail["message"].as_str()?);
        for (name, value) in detail["values"].as_object().into_iter().flatten() {
            let value = self
                .stream_detail(value)
                .unwrap_or_else(|| value.to_string());
            text = text.replace(&format!("{{{name}}}"), &value);
        }
        Some(text)
    }

    fn end_stream(&mut self, page: u64, failure: Failure, cx: &mut Context<Self>) {
        if let Some(stream) = self.stream(page) {
            stream.halt(Phase::Failed(failure));
        }
        cx.notify();
    }

    /// The page died. It is started again once before the person is asked to.
    pub(super) fn stream_crashed(&mut self, page: u64, cx: &mut Context<Self>) {
        let Some(stream) = self.stream(page) else {
            return;
        };
        if !std::mem::replace(&mut stream.recovered, true) {
            return self.start_stream(page, Duration::ZERO, cx);
        }
        self.fail_viewer(
            page,
            "Browser viewer stopped. Reconnect to try again.",
            "Device viewer stopped. Reconnect to try again.",
            cx,
        );
    }

    pub(super) fn stream_unloaded(&mut self, page: u64, cx: &mut Context<Self>) {
        self.fail_viewer(
            page,
            "Browser viewer could not load. Reconnect to try again.",
            "Device viewer could not load. Reconnect to try again.",
            cx,
        );
    }

    pub(super) fn hear_stream(&mut self, page: u64, data: &Value, cx: &mut Context<Self>) {
        let refused = "This session can't open the browser stream. Reconnect to try again.";
        let Some(stream) = self.stream(page) else {
            return;
        };
        if !matches!(stream.phase, Phase::Connecting | Phase::Streaming) {
            return;
        }
        let text = |key: &str| data[key].as_str().map(str::to_owned);
        let some = |key: &str| Some(data[key].clone()).filter(|value| !value.is_null());
        match data["type"].as_str() {
            Some("status") => {
                let status = data["status"].as_str().unwrap_or_default();
                let device = stream.viewer() == Viewer::Device;
                if status != "connecting" || device {
                    stream.facts.heard = true;
                }
                match status {
                    "connecting" => {
                        stream.phase = Phase::Connecting;
                        stream.facts.control = None;
                    }
                    "streaming" => {
                        stream.phase = Phase::Streaming;
                        stream.refusals = 0;
                        stream.recovered = false;
                    }
                    "error" => {
                        let failed = if device {
                            "Device stream failed."
                        } else {
                            "Browser stream failed."
                        };
                        let detail = self
                            .stream_detail(&data["detail"])
                            .unwrap_or_else(|| self.local(failed));
                        return self.fail_stream(page, detail, cx);
                    }
                    _ => {}
                }
            }
            Some("unauthorized") => {
                stream.refusals = stream.refusals.saturating_add(1);
                let delay = match stream.refusals {
                    1 => Duration::ZERO,
                    // A device hub hands out as many passes as it takes.
                    _ if stream.viewer() == Viewer::Device => Duration::from_secs(2),
                    2 => Duration::from_secs(2),
                    _ => return self.fail_stream(page, self.local(refused), cx),
                };
                return self.start_stream(page, delay, cx);
            }
            Some("retry") => return self.retry_stream(page, cx),
            Some("input") => stream.facts.input = data["connected"] == true,
            Some("gone") => {
                let failure = Failure {
                    message: self.local("This tab was closed."),
                    gone: true,
                    command: None,
                };
                self.end_stream(page, failure, cx);
                return self.drop_float(page);
            }
            Some("viewport") => self.float_sized(page, data),
            Some("hostSetup") => {
                let message = if data["need"] == "sandbox" {
                    "This server's host blocks the sandbox its browser runs in. Run this once on the host, then try again:"
                } else {
                    "This server's host is missing libraries its browser needs. Run this once on the host, then try again:"
                };
                let failure = Failure {
                    message: self.local(message),
                    command: text("command"),
                    gone: false,
                };
                return self.end_stream(page, failure, cx);
            }
            Some("control") => {
                stream.facts.control = Some(data.clone());
                if !stream.controls() {
                    stream.facts.select = None;
                }
            }
            Some("fileChooser") => {
                stream.facts.chooser = some("chooser");
                stream.facts.sending = false;
            }
            Some("selectMenu") => stream.facts.select = some("menu"),
            Some("pictureInPicture") => {
                stream.facts.picture = (data["supported"] == true, data["active"] == true);
                if let Some(detail) = text("detail") {
                    let title = self.local("Picture in picture is unavailable");
                    self.report(title, detail, cx);
                }
            }
            Some("clipboard") => {
                if let Some(text) = text("text") {
                    cx.write_clipboard(
                        gpui::ClipboardKind::Standard,
                        gpui::ClipboardItem::new_string(text),
                    );
                }
            }
            Some("download") => {
                if let (Some(url), Some(name)) = (text("url"), text("fileName")) {
                    let title = self
                        .local("Downloaded {fileName}")
                        .replace("{fileName}", &name);
                    bridge::send(
                        page,
                        &json!({
                            "type":"download",
                            "title": title,
                            "later": self.local("Not now"),
                            "save": self.local("Save or share"),
                            "url": url,
                            "name": name,
                        }),
                    );
                }
            }
            _ => return,
        }
        cx.notify();
    }

    /// Hands the page the files it asked for, or none.
    pub(super) fn answer_chooser(&mut self, page: u64, pick: bool, cx: &mut Context<Self>) {
        let Some(stream) = self.stream(page) else {
            return;
        };
        let run = stream.run;
        let Some(chooser) = stream.facts.chooser.clone() else {
            return;
        };
        if std::mem::replace(&mut stream.facts.sending, true) {
            return;
        }
        bridge::send(
            page,
            &json!({
                "type":"chooser",
                "run": run,
                "url": chooser["uploadUrl"],
                "multiple": chooser["multiple"],
                "pick": pick,
            }),
        );
        cx.notify();
    }

    /// A refused upload leaves the page's chooser open, so it stays on offer.
    pub(super) fn files_sent(&mut self, page: u64, error: Option<&str>, cx: &mut Context<Self>) {
        if let Some(stream) = self.stream(page) {
            stream.facts.sending = false;
            if error.is_none() {
                stream.facts.chooser = None;
            }
        }
        if let Some(error) = error {
            let reason = if error.is_empty() {
                self.local("The upload was refused.")
            } else {
                error.to_owned()
            };
            let title = self.local("Could not send the files to the page");
            self.report(title, reason, cx);
        }
        cx.notify();
    }
}
