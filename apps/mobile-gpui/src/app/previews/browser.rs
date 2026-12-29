//! The full screen browser: a live tab of the thread, with its bar, prompts and dialogs.
use super::super::*;
use super::Content;
use super::stream::{Phase, Source, Stream};
use crate::previews::{address, tabs::Tab};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) struct Browser {
    pub(super) tab: String,
    pub(super) stream: Stream,
}

impl Browser {
    pub(super) fn new(page: u64, tab: String) -> Self {
        let source = Source::Tab {
            id: tab.clone(),
            touch: true,
        };
        Self {
            tab,
            stream: Stream::new(page, source),
        }
    }
}

/// Changes with every dialog, so that an answer half typed never goes to the next one.
fn dialog_key(dialog: &Value) -> Value {
    [
        "type",
        "dialogId",
        "authChallengeId",
        "message",
        "defaultValue",
    ]
    .map(|part| dialog[part].clone())
    .to_vec()
    .into()
}

impl App {
    pub(super) fn open_browser(
        &mut self,
        tab: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs = self.previews.tabs();
        let tab = tabs.and_then(|tabs| tab.and_then(|id| tabs.find(id)).or(tabs.latest()));
        let Some(tab) = tab.map(|tab| tab.id.clone()) else {
            return;
        };
        self.cover_with(|page| Content::Browser(Browser::new(page, tab)), window, cx);
        if let Some(page) = self.previews.open.as_ref().map(|open| open.page.id) {
            self.start_stream(page, Duration::ZERO, cx);
        }
    }

    /// Follows the thread's tabs: the browser closes with the last one and never shows a closed one.
    pub(super) fn tabs_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if !self.previews.tabs().is_some_and(|tabs| tabs.loaded) {
            return;
        }
        self.reveal_tab(cx);
        let Some(tabs) = self.previews.tabs() else {
            return;
        };
        let latest = tabs.latest().map(|tab| tab.id.clone());
        let ids: Vec<_> = tabs.list.iter().map(|tab| tab.id.clone()).collect();
        let Some(open) = &self.previews.open else {
            return;
        };
        let Content::Browser(browser) = &open.content else {
            return;
        };
        if ids.contains(&browser.tab) {
            return;
        }
        match latest {
            Some(tab) => self.select_tab(tab, cx),
            None => self.close_preview(cx),
        }
    }

    fn select_tab(&mut self, tab: String, cx: &mut Context<Self>) {
        let Some(open) = &mut self.previews.open else {
            return;
        };
        let page = open.page.id;
        let Content::Browser(browser) = &mut open.content else {
            return;
        };
        if browser.tab == tab {
            return;
        }
        *browser = Browser::new(page, tab);
        self.start_stream(page, Duration::ZERO, cx);
    }

    pub(super) fn browser(&self) -> Option<(&Browser, &Tab)> {
        let Content::Browser(browser) = &self.previews.open.as_ref()?.content else {
            return None;
        };
        Some((browser, self.previews.tabs()?.find(&browser.tab)?))
    }

    pub(super) fn browser_event(
        &mut self,
        page: u64,
        kind: &str,
        event: &Value,
        cx: &mut Context<Self>,
    ) {
        match kind {
            "tap" => {
                let id = event["id"].as_str().unwrap_or_default();
                self.browser_tap(page, id, cx);
            }
            "address" => {
                let typed = event["text"].as_str().unwrap_or_default();
                match address::normalize(typed) {
                    Some(url) => self.browser_command(json!({"type":"navigate","url":url})),
                    None => self.bad_address(cx),
                }
            }
            "answer" => self.browser_answer(page, event, cx),
            "select" => {
                let Some(open) = &mut self.previews.open else {
                    return;
                };
                let Content::Browser(browser) = &mut open.content else {
                    return;
                };
                let menu = browser.stream.facts.select.take();
                let index = event["index"].as_i64().filter(|index| *index >= 0);
                if let (Some(menu), Some(index)) = (menu, index) {
                    browser
                        .stream
                        .command(json!({"type":"selectMenu","id":menu["id"],"index":index}));
                }
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn bad_address(&self, cx: &mut Context<Self>) {
        self.report(
            self.local("Could not open this address"),
            self.local("Enter an http or https URL."),
            cx,
        );
    }

    pub(super) fn browser_command(&self, command: Value) {
        if let Some((browser, _)) = self.browser() {
            browser.stream.command(command);
        }
    }

    fn browser_tap(&mut self, page: u64, id: &str, cx: &mut Context<Self>) {
        match id {
            "close" => self.close_preview(cx),
            "back" => self.browser_command(json!({"type":"history","delta":-1})),
            "reload" => self.browser_command(json!({"type":"reload"})),
            "take-control" => self.browser_command(json!({"type":"takeControl"})),
            "retry" => self.retry_stream(page, cx),
            "picture" => {
                if let Some((browser, _)) = self.browser() {
                    browser.stream.call("pictureInPicture", None);
                }
            }
            "copy" => {
                if let Some((browser, _)) = self.browser()
                    && let Phase::Failed(failure) = &browser.stream.phase
                    && let Some(command) = failure.command.clone()
                {
                    cx.write_clipboard(
                        gpui::ClipboardKind::Standard,
                        gpui::ClipboardItem::new_string(command),
                    );
                }
            }
            _ => match id.strip_prefix("tab:") {
                Some(tab) => self.select_tab(tab.to_owned(), cx),
                None => self.choose_tab_action(id, cx),
            },
        }
    }

    fn browser_answer(&mut self, page: u64, event: &Value, cx: &mut Context<Self>) {
        let accept = match event["id"].as_str() {
            Some("files") => return self.answer_chooser(page, true, cx),
            Some("no-files") => return self.answer_chooser(page, false, cx),
            Some("accept") => true,
            _ => false,
        };
        let Some((browser, _)) = self.browser() else {
            return;
        };
        let Some(control) = &browser.stream.facts.control else {
            return;
        };
        let dialog = &control["dialog"];
        let field = |at: usize| event["fields"][at].as_str().unwrap_or_default();
        let mut command = json!({"type":"dialog","accept":accept});
        if !dialog["authChallengeId"].is_null() {
            command["authChallengeId"] = dialog["authChallengeId"].clone();
        }
        if accept && dialog["type"] == "prompt" {
            command["promptText"] = field(0).into();
        }
        if accept && dialog["type"] == "auth" {
            command["username"] = field(0).into();
            command["password"] = field(1).into();
        }
        browser.stream.command(command);
    }

    pub(super) fn bar_words(&self, bar: &mut Value, url: &str) {
        let host = address::host(url);
        bar["expand"] = self
            .local("Address {url}. Show the browser controls")
            .replace("{url}", &host)
            .into();
        bar["host"] = host.into();
        bar["url"] = url.into();
        bar["address"] = self.local("Address").into();
        bar["hint"] = self.local("Enter a URL").into();
        bar["reload"] = self.local("Reload page").into();
        bar["close"] = self.local("Close browser").into();
        bar["backLabel"] = self.local("Back").into();
    }

    pub(super) fn browser_view(&self, browser: &Browser) -> Option<Value> {
        let tabs = self.previews.tabs()?;
        let tab = tabs.find(&browser.tab)?;
        let stream = &browser.stream;
        let watch = self.previews.watch.as_ref()?;
        let base = &self
            .environments
            .iter()
            .find(|env| env.id == watch.key.owner)?
            .base;
        let pdf = tab
            .loaded
            .then(|| address::pdf(&tab.url, base))
            .flatten()
            .filter(|_| stream.phase != Phase::Off);
        let ready = stream.ready();
        let mut buttons = Vec::new();
        let (supported, active) = stream.facts.picture;
        if supported && (active || pdf.is_none()) {
            let (icon, label) = if active {
                ("pip.exit", "Exit picture in picture")
            } else {
                ("pip.enter", "Picture in picture")
            };
            buttons.push(json!({"id":"picture","icon":icon,"label":self.local(label)}));
        }
        if tabs.list.len() > 1 {
            let menu: Vec<_> = tabs
                .list
                .iter()
                .map(|entry| {
                    let name = Some(entry.name()).filter(|name| !name.is_empty());
                    json!({
                        "id": format!("tab:{}", entry.id),
                        "label": name.unwrap_or_else(|| self.local("New tab")),
                        "note": entry.url,
                        "on": entry.id == tab.id,
                    })
                })
                .collect();
            buttons.push(json!({
                "id":"tabs","icon":"square.on.square","label":self.local("Tabs"),"menu":menu,
            }));
        }
        buttons.push(json!({
            "id":"options","icon":"ellipsis","label":self.local("Browser tab options"),
            "menu": self.tab_menu(tab, stream),
        }));
        let mut bar = json!({
            "tab": tab.id,
            "editable": ready,
            "back": ready && tab.can_go_back,
            "buttons": buttons,
        });
        self.bar_words(&mut bar, &tab.url);
        let streaming = stream.phase == Phase::Streaming;
        let mut view = json!({
            "bar": bar,
            "pdf": pdf,
            "notice": self.stream_notice(stream),
        });
        if streaming {
            view["control"] = self.control_row(stream);
            view["card"] = self.browser_card(stream);
            view["select"] = self.select_sheet(stream);
        }
        Some(view)
    }

    fn stream_notice(&self, stream: &Stream) -> Value {
        let button = |label: &str| json!({"id":"retry","label":self.local(label)});
        match &stream.phase {
            Phase::Streaming | Phase::Off => Value::Null,
            Phase::Access | Phase::Connecting => {
                json!({"spin":true,"text":self.local("Connecting to browser...")})
            }
            Phase::Refused(reason) => json!({"text":reason,"button":button("Retry")}),
            Phase::Failed(failure) => {
                let mut notice = json!({"text":failure.message});
                if let Some(command) = &failure.command {
                    notice["code"] = command.as_str().into();
                    notice["copy"] = self.local("Copy").into();
                    notice["copyLabel"] = self
                        .local("Copy {command}")
                        .replace("{command}", command)
                        .into();
                }
                if !failure.gone {
                    notice["button"] = button(if failure.command.is_some() {
                        "Try again"
                    } else {
                        "Reconnect"
                    });
                }
                notice
            }
        }
    }

    /// Who controls the page. With control, the menu offers to release it instead.
    fn control_row(&self, stream: &Stream) -> Value {
        if stream.controls() {
            return Value::Null;
        }
        let Some(control) = &stream.facts.control else {
            return json!({"text":self.local("Connecting...")});
        };
        let may = control["canOperate"] == true;
        let other = control["controller"] == "another-viewer";
        let text = match control["controller"].as_str() {
            _ if !may => "Read-only",
            Some("agent") => "Agent has control",
            Some("another-viewer") => "Another viewer has control",
            _ => "Watching",
        };
        let mut row = json!({"text":self.local(text)});
        if may {
            row["button"] =
                json!({"id":"take-control","label":self.local("Take control"),"off":other});
        }
        row
    }

    fn browser_card(&self, stream: &Stream) -> Value {
        let mine = stream.controls();
        let button = |id: &str, label: &str, tone: &str, off: bool| json!({"id":id,"label":self.local(label),"tone":tone,"off":off});
        let dialog = stream
            .facts
            .control
            .as_ref()
            .map(|control| &control["dialog"])
            .filter(|dialog| !dialog.is_null());
        if let Some(dialog) = dialog {
            let mut card = json!({"key":dialog_key(dialog),"text":dialog["message"]});
            if !mine {
                card["note"] = self.local("Take control to respond.").into();
                return card;
            }
            let first = &dialog["defaultValue"];
            card["fields"] = match dialog["type"].as_str() {
                Some("prompt") => {
                    json!([{"label":self.local("Dialog response"),"value":first}])
                }
                Some("auth") => json!([
                    {"label":self.local("Username"),"value":first,"hint":true},
                    {"label":self.local("Password"),"value":first,"hint":true,"secure":true},
                ]),
                _ => json!([]),
            };
            card["buttons"] = json!([
                button("dismiss", "Dismiss", "text", false),
                button("accept", "Accept", "secondary", false),
            ]);
            return card;
        }
        let Some(chooser) = stream.facts.chooser.as_ref().filter(|_| mine) else {
            return Value::Null;
        };
        let (text, pick) = if chooser["multiple"] == true {
            ("The page asks for files.", "Choose files")
        } else {
            ("The page asks for a file.", "Choose file")
        };
        let busy = stream.facts.sending;
        json!({
            "key": "files",
            "text": self.local(text),
            "buttons": [
                button("no-files", "Cancel", "text", busy),
                button("files", pick, "secondary", busy),
            ],
        })
    }

    fn select_sheet(&self, stream: &Stream) -> Value {
        let Some(menu) = stream.facts.select.as_ref().filter(|_| stream.controls()) else {
            return Value::Null;
        };
        json!({
            "id": menu["id"],
            "title": self.local("Choose an option"),
            "options": menu["options"],
            "selected": menu["selectedIndex"],
        })
    }
}
