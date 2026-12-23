//! The full screen device: a live simulator or emulator that answers to touch.
use super::super::*;
use super::stream::{Failure, Phase, Source, Stream};
use super::{Content, State};
use crate::net::thread_calls::Method;
use crate::previews::devices::{self, Device};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) struct Shown {
    pub(super) device: Device,
    pub(super) stream: Stream,
    /// The person asked for it to be shut down, and it has not answered yet.
    ending: bool,
}

impl Shown {
    fn new(page: u64, device: Device) -> Self {
        let stream = Stream::new(page, Source::Device(device.clone()));
        Self {
            device,
            stream,
            ending: false,
        }
    }
}

impl State {
    fn devices(&self) -> Vec<Device> {
        let Some(watch) = &self.watch else {
            return vec![];
        };
        let state = watch.devices.as_ref().filter(|_| watch.key.device);
        state.map_or_else(Vec::new, |state| {
            devices::of_thread(state, &watch.key.thread)
        })
    }
}

impl App {
    pub(super) fn watch_devices(&self, owner: Owner, cx: &Context<Self>) -> gpui::Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let asked = this.update(cx, |app, _| {
                    app.call_on(owner, Method::DeviceState, json!({}))
                });
                let Ok(Some(states)) = asked else { return };
                while let Ok(Ok(state)) = states.recv().await {
                    let _ = this.update(cx, |app, cx| {
                        if let Some(watch) = &mut app.previews.watch {
                            watch.devices = Some(state);
                            app.devices_changed(cx);
                        }
                    });
                }
                cx.background_executor().timer(Duration::from_secs(5)).await;
            }
        })
    }

    pub(super) fn open_devices(&self) -> usize {
        self.previews.devices().len()
    }

    pub(super) fn open_device(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(device) = self.previews.devices().into_iter().next() else {
            return;
        };
        self.cover_with(|page| Content::Device(Shown::new(page, device)), window, cx);
        if let Some(page) = self.previews.open.as_ref().map(|open| open.page.id) {
            self.start_stream(page, Duration::ZERO, cx);
        }
    }

    fn device(&mut self) -> Option<(u64, &mut Shown)> {
        let open = self.previews.open.as_mut()?;
        match &mut open.content {
            Content::Device(shown) => Some((open.page.id, shown)),
            _ => None,
        }
    }

    /// Closes with the thread's last device, and shows another when this one is gone.
    fn devices_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let devices = self.previews.devices();
        let Some((page, shown)) = self.device() else {
            return;
        };
        match devices.iter().find(|device| device.is(&shown.device)) {
            // Its name can change without the stream having to start over.
            Some(device) if device.simlock == shown.device.simlock => {
                shown.device = device.clone();
            }
            found => match found.or(devices.first()).cloned() {
                Some(device) => self.select_device(page, device, cx),
                None => self.close_preview(cx),
            },
        }
    }

    fn select_device(&mut self, page: u64, device: Device, cx: &mut Context<Self>) {
        if let Some((_, shown)) = self.device() {
            *shown = Shown::new(page, device);
            self.start_stream(page, Duration::ZERO, cx);
        }
    }

    fn device_name(&self, device: &Device) -> String {
        device.name.clone().unwrap_or_else(|| {
            self.local(if device.ios {
                "iOS Simulator"
            } else {
                "Android Emulator"
            })
        })
    }

    pub(super) fn device_tap(&mut self, page: u64, id: &str, cx: &mut Context<Self>) {
        let Some((_, shown)) = self.device() else {
            return;
        };
        match id {
            "close" => self.close_preview(cx),
            "retry" | "reload" => self.retry_stream(page, cx),
            "home" | "back" | "appSwitcher" | "rotate" => {
                shown.stream.call("command", Some(&json!(id)));
            }
            "shutdown" => self.shut_down_device(cx),
            "check-tools" => self.ask_devices(json!({"inspectOnly":true})),
            "tools" => {
                let title = self.local("Device tool versions");
                let text = self.device_tools();
                self.report(title, text, cx);
            }
            _ => match id.split_once(':') {
                Some(("host", host)) => self.ask_devices(json!({"retryHostId":host})),
                Some(("device", at)) => {
                    let device = at
                        .parse::<usize>()
                        .ok()
                        .and_then(|at| self.previews.devices().into_iter().nth(at));
                    let Some(device) = device else { return };
                    let other = self
                        .device()
                        .is_some_and(|(_, shown)| !shown.device.is(&device));
                    if other {
                        self.select_device(page, device, cx);
                    }
                }
                _ => {}
            },
        }
    }

    /// The answer comes with the state that is already followed.
    fn ask_devices(&self, payload: Value) {
        if let Some(watch) = &self.previews.watch {
            let _ = self.call_on(watch.key.owner, Method::DeviceList, payload);
        }
    }

    fn shut_down_device(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.previews.watch.as_ref().map(|watch| watch.key.owner) else {
            return;
        };
        let Some((page, shown)) = self.device() else {
            return;
        };
        if std::mem::replace(&mut shown.ending, true) {
            return;
        }
        let device = shown.device.clone();
        let platform = if device.ios { "ios" } else { "android" };
        let call = json!({"hostId":device.host,"deviceId":device.id,"platform":platform});
        let answer = self.call_on(owner, Method::DeviceShutdown, call);
        cx.spawn(async move |this, cx| {
            let failure = match answer {
                Some(answer) => match answer.recv().await {
                    Ok(Ok(_)) => None,
                    Ok(Err(failure)) => Some(failure.message),
                    Err(_) => Some(String::new()),
                },
                None => Some(String::new()),
            };
            let _ = this.update(cx, |app, cx| {
                if let Some((open, shown)) = app.device()
                    && open == page
                    && shown.device.is(&device)
                {
                    shown.ending = false;
                }
                if let Some(message) = failure {
                    app.report(app.local("Could not shut down device"), message, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn device_tools(&self) -> String {
        let state = self
            .previews
            .watch
            .as_ref()
            .and_then(|watch| watch.devices.as_ref());
        let host = self.previews.open.as_ref().and_then(|open| {
            let Content::Device(shown) = &open.content else {
                return None;
            };
            Some(shown.device.host.as_str())
        });
        let (Some(state), Some(id)) = (state, host) else {
            return String::new();
        };
        let host = devices::hosts(state).find(|host| host["id"] == id);
        let tools = host.and_then(devices::tools);
        let policy = match &tools {
            None => "Versions have not been checked. Reconnect the host and check versions.",
            Some(tools) if tools.iter().any(devices::Tool::outdated) => {
                "Update pending. Required tools will install automatically when next used. The host needs network access; an older install is not used as a fallback."
            }
            Some(_) => {
                "Required tools are installed automatically when needed. Checking versions does not install or start anything."
            }
        };
        let versions = match &tools {
            None => self.local("Device tool versions have not been checked."),
            Some(tools) => ["Device hub", "Agent tools"]
                .into_iter()
                .zip(tools)
                .map(|(name, tool)| self.tool_line(name, tool))
                .collect::<Vec<_>>()
                .join("\n"),
        };
        let detail = host
            .and_then(|host| host["toolInspectionError"].as_str())
            .or_else(|| state["hostStatuses"][id]["detail"].as_str())
            .unwrap_or_default();
        let owner = self.local("This environment's T3 server chooses device tool versions for itself and its SSH hosts. Update that server to receive newer tool versions; updating only your browser or mobile app does not update a remote server.");
        let text = format!("{owner}\n\n{}\n\n{versions}\n{detail}", self.local(policy));
        text.trim_end().to_owned()
    }

    fn tool_line(&self, name: &str, tool: &devices::Tool) -> String {
        let installed = if tool.installed.is_empty() {
            self.local("none")
        } else {
            tool.installed.join(", ")
        };
        let line = match &tool.running {
            Some(running) => self
                .local("{name}: installed {installed}; required {required}; running {running}.")
                .replace("{running}", running),
            None => self.local("{name}: installed {installed}; required {required}."),
        };
        line.replace("{name}", &self.local(name))
            .replace("{installed}", &installed)
            .replace("{required}", &tool.required)
    }

    fn device_menu(&self, shown: &Shown) -> Vec<Value> {
        let item = |id: &str, icon: &str, label: &str, off: bool| json!({"id":id,"icon":icon,"label":self.local(label),"off":off});
        let input = shown.stream.facts.input;
        let mut items = Vec::new();
        let all = self.previews.devices();
        if all.len() > 1 {
            let rows: Vec<_> = all
                .iter()
                .enumerate()
                .map(|(at, device)| {
                    json!({
                        "id": format!("device:{at}"),
                        "label": self.device_name(device),
                        "note": device.note,
                        "on": device.is(&shown.device),
                    })
                })
                .collect();
            items.push(json!({"label":self.local("Devices"),"inline":true,"menu":rows}));
        }
        let state = self
            .previews
            .watch
            .as_ref()
            .and_then(|watch| watch.devices.as_ref());
        if let Some(state) = state {
            items.extend(devices::failed_hosts(state).into_iter().map(|(id, label)| {
                json!({
                    "id": format!("host:{id}"),
                    "icon": "arrow.clockwise",
                    "label": self.local("Retry {host}").replace("{host}", label),
                })
            }));
            if state["supportsToolInspection"] == true {
                let label = "Check device tool versions";
                items.push(item("check-tools", "arrow.clockwise", label, false));
            }
        }
        items.push(item("tools", "info.circle", "Device tool versions", false));
        items.push(item(
            "reload",
            "arrow.clockwise",
            "Reload stream",
            shown.ending,
        ));
        if !shown.device.ios {
            items.push(item("back", "arrow.left", "Back", !input));
        }
        items.push(item(
            "appSwitcher",
            "square.on.square",
            "App switcher",
            !input,
        ));
        if shown.device.ios {
            items.push(item("rotate", "arrow.clockwise", "Rotate device", !input));
        }
        let end = if shown.ending {
            "Shutting down…"
        } else {
            "Shut down device"
        };
        items.push(item("shutdown", "power", end, shown.ending));
        items
    }

    pub(super) fn device_view(&self, shown: &Shown) -> Value {
        let stream = &shown.stream;
        let input = stream.facts.input;
        let button = |label: &str| json!({"id":"retry","label":self.local(label)});
        let notice = match &stream.phase {
            Phase::Streaming | Phase::Off => Value::Null,
            Phase::Access | Phase::Connecting => {
                json!({"spin":true,"text":self.local("Connecting to device...")})
            }
            Phase::Refused(reason) => json!({"text":reason,"button":button("Retry")}),
            Phase::Failed(Failure { message, .. }) => {
                json!({"text":message,"button":button("Reconnect")})
            }
        };
        let close = json!({"id":"close","icon":"xmark","label":self.local("Close device preview")});
        json!({
            "notice": notice,
            "device": {
                "live": stream.phase != Phase::Off,
                "input": input,
                "name": self.device_name(&shown.device),
                "hide": self.local("Hide device controls"),
                "left": [close],
                "right": [
                    {"id":"home","icon":"house","label":self.local("Home"),"off":!input},
                    {
                        "id":"options","icon":"ellipsis","label":self.local("Device options"),
                        "menu": self.device_menu(shown),
                    },
                ],
                "small": [
                    close,
                    {
                        "id":"show-controls","icon":"chevron.down",
                        "label":self.local("Show device controls"),
                    },
                ],
            },
        })
    }
}
