//! The menu of one browser tab.
use super::super::*;
use super::stream::{Phase, Stream};
use crate::net::thread_calls::Method;
use crate::previews::tabs::{DEVICES, Tab, zoom};
use serde_json::{Value, json};

impl App {
    pub(super) fn tab_menu(&self, tab: &Tab, stream: &Stream) -> Vec<Value> {
        let item = |id: &str, icon: &str, label: &str| json!({"id":id,"icon":icon,"label":self.local(label)});
        let mut close = item("close-tab", "xmark", "Close tab");
        close["danger"] = true.into();
        close["off"] = (!self.panel_allows(|access| access.preview_operate)).into();
        let mut items = Vec::new();
        if self.local_address(&tab.url).is_some() {
            items.push(item("local", "iphone", "Open on this device"));
        }
        if stream.phase != Phase::Streaming {
            items.push(close);
            return items;
        }
        if stream.ready() {
            items.push(item("paste", "doc.on.clipboard", "Paste"));
            items.push(item("release", "hand.raised", "Release control"));
        }
        items.push(item("hard", "arrow.clockwise.circle", "Hard reload"));
        let mut appearance = item("", "circle.lefthalf.filled", "Appearance");
        appearance["menu"] = [("system", "System"), ("light", "Light"), ("dark", "Dark")]
            .into_iter()
            .map(|(scheme, label)| {
                json!({
                    "id": format!("scheme:{scheme}"),
                    "label": self.local(label),
                    "on": tab.scheme == scheme,
                })
            })
            .collect();
        items.push(appearance);
        let percent = (tab.zoom * 100.).round().to_string();
        items.push(json!({
            "icon": "plus.magnifyingglass",
            "label": self.local("Zoom ({percent}%)").replace("{percent}", &percent),
            "menu": [
                item("zoom:in", "plus.magnifyingglass", "Zoom in"),
                item("zoom:out", "minus.magnifyingglass", "Zoom out"),
                item("zoom:reset", "1.magnifyingglass", "Actual size"),
            ],
        }));
        let mut viewport = item(
            "",
            "rectangle.and.arrow.up.right.and.arrow.down.left",
            "Viewport",
        );
        let mut sizes = vec![json!({
            "id": "view:fill",
            "label": self.local("Fit to screen"),
            "on": tab.viewport == "fill",
        })];
        sizes.extend(DEVICES.iter().map(|(label, id, name, ..)| {
            json!({
                "id": format!("view:{id}"),
                "label": self.local(label).replace("{device}", name),
                "on": tab.viewport == *id,
            })
        }));
        viewport["menu"] = sizes.into();
        items.push(viewport);
        let mut data = item("", "trash", "Site data");
        data["menu"] = json!([
            {"id":"clear:cookies","label":self.local("Clear cookies"),"danger":true},
            {"id":"clear:cache","label":self.local("Clear cache"),"danger":true},
        ]);
        items.push(data);
        items.push(close);
        items
    }

    pub(super) fn choose_tab_action(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some((browser, tab)) = self.browser() else {
            return;
        };
        let level = tab.zoom;
        if id == "local" {
            return self.open_tab_here(cx);
        }
        let change = match id {
            "paste" => {
                let text = cx
                    .read_clipboard(gpui::ClipboardKind::Standard)
                    .and_then(|item| item.text());
                if let Some(text) = text.filter(|text| !text.is_empty()) {
                    browser.stream.command(json!({"type":"text","text":text}));
                }
                return;
            }
            "release" => {
                browser.stream.command(json!({"type":"releaseControl"}));
                return;
            }
            "close-tab" => {
                let failed = "Could not close this browser tab";
                return self.change_tab(Method::PreviewClose, json!({}), failed, cx);
            }
            "hard" => json!({"hardReload":true}),
            "zoom:in" => json!({"zoomFactor":zoom(level, 1)}),
            "zoom:out" => json!({"zoomFactor":zoom(level, -1)}),
            "zoom:reset" => json!({"zoomFactor":1}),
            _ => match id.split_once(':') {
                Some(("scheme", scheme)) => json!({"colorScheme":scheme}),
                Some(("clear", kind)) => json!({"clear":kind}),
                Some(("view", size)) => {
                    let device = DEVICES.iter().find(|(_, id, ..)| *id == size);
                    let viewport = match device {
                        Some((_, id, _, width, height)) => {
                            json!({"_tag":"preset","presetId":id,"width":width,"height":height})
                        }
                        None => json!({"_tag":"fill"}),
                    };
                    return self.change_tab(
                        Method::PreviewResize,
                        json!({"viewport":viewport}),
                        "Could not change the viewport",
                        cx,
                    );
                }
                _ => return,
            },
        };
        self.change_tab(
            Method::PreviewAdjust,
            change,
            "Could not change this browser tab",
            cx,
        );
    }

    fn change_tab(
        &mut self,
        method: Method,
        mut change: Value,
        failed: &'static str,
        cx: &mut Context<Self>,
    ) {
        let (Some((_, tab)), Some(watch)) = (self.browser(), &self.previews.watch) else {
            return;
        };
        change["threadId"] = watch.key.thread.as_str().into();
        change["tabId"] = tab.id.as_str().into();
        let answer = self.call_on(watch.key.owner, method, change);
        cx.spawn(async move |this, cx| {
            let done = match answer {
                Some(answer) => matches!(answer.recv().await, Ok(Ok(_))),
                None => false,
            };
            if !done {
                let _ = this.update(cx, |app, cx| {
                    app.report(app.local(failed), String::new(), cx);
                });
            }
        })
        .detach();
    }
}
