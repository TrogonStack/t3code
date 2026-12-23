//! The devices and browser tabs of the open thread, live on this device.
use super::*;
use crate::net::thread_calls::Method;
use crate::previews::tabs::{Change, Reveals, Tabs};
use gpui::{AnyElement, Div, Stateful};
use serde_json::{Value, json};
use std::time::Duration;

mod bridge;
mod browser;
mod device;
mod float;
mod local;
mod stream;
mod tab_menu;

use bridge::Page;
use stream::{Phase, Stream};

#[derive(Default)]
pub(super) struct State {
    watch: Option<Watch>,
    open: Option<Preview>,
    float: Option<float::Float>,
    /// The app is not on the screen.
    away: bool,
}

/// What decides which previews are followed. Without an epoch the environment is out of reach.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    owner: Owner,
    thread: String,
    epoch: Option<u64>,
    browser: bool,
    device: bool,
}

struct Watch {
    key: Key,
    tabs: Tabs,
    reveals: Reveals,
    /// What the server last said about its devices.
    devices: Option<Value>,
    _tabs: Option<gpui::Task<()>>,
    _devices: Option<gpui::Task<()>>,
    _app: Page,
}

enum Content {
    Browser(browser::Browser),
    Device(device::Shown),
    Local(local::Local),
}

struct Preview {
    page: Page,
    content: Content,
    /// The last view the native side was given.
    shown: Value,
}

impl State {
    fn streams(&mut self) -> impl Iterator<Item = &mut Stream> {
        self.open
            .iter_mut()
            .filter_map(|open| match &mut open.content {
                Content::Browser(browser) => Some(&mut browser.stream),
                Content::Device(shown) => Some(&mut shown.stream),
                Content::Local(_) => None,
            })
            .chain(self.float.iter_mut().map(|float| &mut float.stream))
    }

    fn tabs(&self) -> Option<&Tabs> {
        self.watch.as_ref().map(|watch| &watch.tabs)
    }
}

impl App {
    fn preview_key(&self) -> Option<Key> {
        let (owner, thread) = self.panel_target()?;
        let env = self.panel_env()?;
        let info = env.info.as_ref();
        let live = env.status == Status::Connected && env.access.read;
        Some(Key {
            owner,
            thread,
            epoch: info.filter(|_| live).map(|_| env.access.epoch),
            browser: info.is_some_and(|info| info.server_browser),
            device: info.is_some_and(|info| info.device_support),
        })
    }

    /// Runs with every frame, and does something only when the thread, its environment or what
    /// an open preview shows has changed.
    pub(super) fn previews_frame(&mut self, cx: &mut Context<Self>) {
        let key = self.preview_key();
        if key.as_ref() != self.previews.watch.as_ref().map(|watch| &watch.key) {
            self.follow_previews(key, cx);
        }
        self.float_frame(cx);
        let view = self.live_view();
        if let (Some(view), Some(open)) = (view, &mut self.previews.open)
            && open.shown != view
        {
            bridge::send(open.page.id, &view);
            open.shown = view;
        }
    }

    fn follow_previews(&mut self, key: Option<Key>, cx: &mut Context<Self>) {
        let before = self.previews.watch.take();
        let Some(key) = key else {
            self.previews.open = None;
            self.previews.float = None;
            return;
        };
        let before =
            before.filter(|watch| watch.key.owner == key.owner && watch.key.thread == key.thread);
        let mut watch = before.unwrap_or_else(|| {
            self.previews.open = None;
            self.previews.float = None;
            Watch {
                key: Key {
                    epoch: None,
                    browser: false,
                    device: false,
                    ..key.clone()
                },
                tabs: Tabs::new(&key.thread),
                reveals: Reveals::default(),
                devices: None,
                _tabs: None,
                _devices: None,
                _app: Page::app(cx),
            }
        });
        let back = key.epoch.is_some() && key.epoch != watch.key.epoch;
        if key.epoch != watch.key.epoch || key.browser != watch.key.browser {
            watch._tabs = (key.epoch.is_some() && key.browser)
                .then(|| self.watch_tabs(key.owner, key.thread.clone(), cx));
        }
        if key.epoch != watch.key.epoch || key.device != watch.key.device {
            watch._devices =
                (key.epoch.is_some() && key.device).then(|| self.watch_devices(key.owner, cx));
        }
        watch.key = key;
        self.previews.watch = Some(watch);
        if back {
            let waiting: Vec<_> = self
                .previews
                .streams()
                .filter(|stream| stream.waits())
                .map(|stream| stream.page)
                .collect();
            for page in waiting {
                self.start_stream(page, Duration::ZERO, cx);
            }
        }
    }

    fn watch_tabs(&self, owner: Owner, thread: String, cx: &Context<Self>) -> gpui::Task<()> {
        cx.spawn(async move |this, cx| {
            let pause = Duration::from_secs(5);
            loop {
                let call = |method, payload, cx: &mut gpui::AsyncApp| {
                    this.update(cx, |app, _| app.call_on(owner, method, payload))
                        .ok()
                        .flatten()
                };
                // Followed before the list is read, so no change falls between the two.
                let Some(events) = call(Method::PreviewEvents, json!({}), cx) else {
                    return;
                };
                'list: loop {
                    let payload = json!({ "threadId": thread });
                    let Some(list) = call(Method::PreviewList, payload, cx) else {
                        return;
                    };
                    match list.recv().await {
                        Ok(Ok(list)) => {
                            let _ = this.update(cx, |app, cx| {
                                if let Some(watch) = &mut app.previews.watch {
                                    watch.tabs.listed(&list);
                                    app.tabs_changed(cx);
                                }
                            });
                        }
                        Ok(Err(_)) => {
                            cx.background_executor().timer(pause).await;
                            continue 'list;
                        }
                        Err(_) => return,
                    }
                    loop {
                        let Ok(Ok(event)) = events.recv().await else {
                            break 'list;
                        };
                        let change = this.update(cx, |app, cx| {
                            let Some(watch) = &mut app.previews.watch else {
                                return Change::None;
                            };
                            let change = watch.tabs.receive(event);
                            if change == Change::Tabs {
                                app.tabs_changed(cx);
                            }
                            change
                        });
                        match change {
                            Ok(Change::Restarted) => continue 'list,
                            Ok(_) => {}
                            Err(_) => return,
                        }
                    }
                }
                cx.background_executor().timer(pause).await;
            }
        })
    }

    fn preview_event(&mut self, id: u64, event: &Value, cx: &mut Context<Self>) {
        let kind = event["type"].as_str().unwrap_or_default();
        if id == bridge::APP {
            return self.previews_seen(kind == "foreground", cx);
        }
        let of_run = matches!(kind, "message" | "failed" | "crashed" | "sent" | "saved");
        if of_run {
            let streamed = self.previews.streams().find(|stream| stream.page == id);
            match streamed {
                Some(stream) if kind != "saved" && !stream.current(event) => return,
                Some(_) => return self.stream_event(id, kind, event, cx),
                None => {}
            }
        }
        if kind == "tap" && self.previews.floats(id) {
            let event = event.clone();
            let Some(window) = cx.windows().first().copied() else {
                return;
            };
            let app = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    app.update(cx, |app, cx| app.float_event(&event, window, cx))
                });
            });
            return;
        }
        let Some(open) = self
            .previews
            .open
            .as_ref()
            .filter(|open| open.page.id == id)
        else {
            return;
        };
        match open.content {
            Content::Browser(_) => self.browser_event(id, kind, event, cx),
            Content::Device(_) => {
                if kind == "tap" {
                    let tapped = event["id"].as_str().unwrap_or_default();
                    self.device_tap(id, tapped, cx);
                }
            }
            Content::Local(_) => self.local_event(kind, event, cx),
        }
    }

    fn stream_event(&mut self, page: u64, kind: &str, event: &Value, cx: &mut Context<Self>) {
        match kind {
            "message" => self.hear_stream(page, &event["data"], cx),
            "failed" => self.stream_unloaded(page, cx),
            "crashed" => self.stream_crashed(page, cx),
            "sent" => self.files_sent(page, event["error"].as_str(), cx),
            _ => {
                let title = self.local("Could not save the download");
                let reason = event["error"].as_str().unwrap_or_default();
                self.report(title, reason.to_owned(), cx);
            }
        }
    }

    /// Nothing streams while the app is off the screen, except into picture in picture.
    fn previews_seen(&mut self, seen: bool, cx: &mut Context<Self>) {
        self.previews.away = !seen;
        let mut resumed = Vec::new();
        for stream in self.previews.streams() {
            if !seen && !stream.facts.picture.1 {
                stream.halt(Phase::Off);
            } else if seen && stream.phase == Phase::Off {
                resumed.push(stream.page);
            }
        }
        for page in resumed {
            self.start_stream(page, Duration::ZERO, cx);
        }
        if seen {
            self.local_seen(cx);
        }
        cx.notify();
    }

    fn live_view(&self) -> Option<Value> {
        let open = self.previews.open.as_ref()?;
        let mut view = match &open.content {
            Content::Browser(browser) => self.browser_view(browser)?,
            Content::Device(shown) => self.device_view(shown),
            Content::Local(local) => self.local_view(local)?,
        };
        view["type"] = "view".into();
        self.dress_view(&mut view);
        Some(view)
    }

    fn dress_view(&self, view: &mut Value) {
        let p = self.settings.prefs.appearance.palette();
        view["theme"] = json!({
            "bg": p.bg,
            "subtle": p.subtle,
            "subtleStrong": p.subtle_strong,
            "text": p.text,
            "muted": p.muted,
            "line": p.line,
            "accent": p.accent,
            "onPrimary": p.on_primary,
            "link": p.link,
            "card": p.card,
            "input": p.card,
            "inputLine": p.input_border,
            "placeholder": p.placeholder,
            "light": p.light,
            "ownFont": self.settings.prefs.appearance.font() == "DM Sans",
        });
        view["pdfWords"] = json!({
            "loading": self.local("Loading PDF..."),
            "title": self.local("Could not load PDF"),
            "failed": self.local("The PDF could not be loaded."),
            "status": self.local("The server returned HTTP {statusCode}."),
        });
    }

    fn cover_with(
        &mut self,
        make: impl FnOnce(u64) -> Content,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.dismiss_virtual_keyboard();
        self.previews.float = None;
        self.previews.open = None;
        let page = Page::new(cx);
        page.open(window);
        let content = make(page.id);
        self.previews.open = Some(Preview {
            page,
            content,
            shown: Value::Null,
        });
        cx.notify();
    }

    fn close_preview(&mut self, cx: &mut Context<Self>) {
        self.previews.open = None;
        cx.notify();
    }

    pub(super) fn has_previews(&self) -> bool {
        self.open_tabs() > 0 || self.open_devices() > 0
    }

    fn open_tabs(&self) -> usize {
        self.previews.tabs().map_or(0, |tabs| tabs.list.len())
    }

    /// The buttons of the pill that open the previews. They are small next to anything else.
    pub(super) fn preview_segment(&self, alone: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let (devices, tabs) = (self.open_devices(), self.open_tabs());
        let alone = alone && (devices == 0 || tabs == 0);
        let device = (devices > 0).then(|| {
            self.preview_button(
                "open-device",
                "iphone",
                devices,
                alone.then(|| self.open_label(devices, "One device open", "{count} devices open")),
                self.local_count("View {count} devices", devices as i64),
            )
            .on_click(cx.listener(|app, _, window, cx| app.open_device(window, cx)))
        });
        let browser = (tabs > 0).then(|| {
            self.preview_button(
                "open-browser",
                "globe",
                tabs,
                alone.then(|| self.open_label(tabs, "One tab open", "{count} tabs open")),
                self.local_count("View {count} browser tabs", tabs as i64),
            )
            .on_click(cx.listener(|app, _, window, cx| app.open_browser(None, window, cx)))
        });
        if device.is_none() && browser.is_none() {
            return None;
        }
        let row = div().flex_none().h_full().flex().children(device);
        Some(row.children(browser).into_any_element())
    }

    fn open_label(&self, count: usize, one: &str, many: &str) -> String {
        self.local(if count == 1 { one } else { many })
            .replace("{count}", &count.to_string())
    }

    fn preview_button(
        &self,
        id: &'static str,
        icon: &'static str,
        count: usize,
        label: Option<String>,
        spoken: String,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let button = div()
            .id(id)
            .debug_selector(move || id.into())
            .role(gpui::Role::Button)
            .aria_label(spoken)
            .flex_none()
            .h_full()
            .flex()
            .items_center()
            .justify_center();
        if let Some(label) = label {
            return button
                .gap(px(7.))
                .px(px(14.))
                .child(crate::icons::feed(icon, 20., p.text))
                .child(label);
        }
        button
            .relative()
            .w(px(38.5))
            .child(crate::icons::feed(icon, 20., p.text))
            .children((count > 1).then(|| {
                div()
                    .absolute()
                    .right(px(5.25))
                    .top(px(5.25))
                    .min_w(px(14.))
                    .px(px(3.5))
                    .rounded_full()
                    .bg(rgb(p.accent))
                    .flex()
                    .justify_center()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(p.on_primary))
                    .child(count.to_string())
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use crate::net::thread_calls::Request;

    #[gpui::test]
    fn a_stream_ends_in_the_background_after_refusals_and_with_its_tab(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, requests) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            let mut env = Environment::new(1, "https://one.test".into());
            env.access = Access {
                read: true,
                ..Default::default()
            };
            env.status = Status::Connected;
            env.info = Some(Box::new(crate::environment_settings::Info::decode(
                &json!({"environment":{"capabilities":{"serverBrowser":true}}}),
            )));
            app.environments.push(env);
            app.open(1, "a".into(), "Test".into(), cx);
            app
        });
        draw(cx);
        cx.run_until_parked();
        let mut asked: Vec<Request> = Vec::new();
        let mut take = |method: Method| {
            asked.extend(std::iter::from_fn(|| requests.try_recv().ok()).filter_map(
                |(_, command)| match command {
                    Command::ThreadCall(request) => Some(*request),
                    _ => None,
                },
            ));
            let at = asked.iter().position(|request| request.method == method)?;
            Some(asked.remove(at).reply)
        };
        let events = take(Method::PreviewEvents).unwrap();
        let tab = json!({"threadId":"a","tabId":"t","runtime":"server","updatedAt":"1",
            "navStatus":{"_tag":"Success","url":"http://localhost:3000/","title":"Page"}});
        take(Method::PreviewList)
            .unwrap()
            .try_send(Ok(json!({"serverEpoch":"s","revision":1,"sessions":[tab]})))
            .unwrap();
        cx.run_until_parked();
        assert!(take(Method::MediaTicket).is_none());
        draw(cx);
        tap(cx, "open-browser");
        cx.run_until_parked();

        let phase = |cx: &mut gpui::VisualTestContext| {
            view.update(cx, |app, _| {
                app.previews
                    .streams()
                    .next()
                    .map(|stream| (stream.page, stream.phase.clone()))
            })
        };
        let ticket = take(Method::MediaTicket).unwrap();
        ticket.try_send(Ok("pass".into())).unwrap();
        cx.run_until_parked();
        let (page, connecting) = phase(cx).unwrap();
        assert_eq!(connecting, Phase::Connecting);

        view.update(cx, |app, cx| app.previews_seen(false, cx));
        assert_eq!(phase(cx).unwrap().1, Phase::Off);
        view.update(cx, |app, cx| app.previews_seen(true, cx));

        for _ in 0..3 {
            cx.executor().advance_clock(Duration::from_secs(2));
            cx.run_until_parked();
            let ticket = take(Method::MediaTicket).unwrap();
            ticket.try_send(Ok("pass".into())).unwrap();
            cx.run_until_parked();
            view.update(cx, |app, cx| {
                app.hear_stream(page, &json!({"type":"unauthorized"}), cx);
            });
        }
        assert!(matches!(phase(cx).unwrap().1, Phase::Failed(_)));
        cx.run_until_parked();
        assert!(take(Method::MediaTicket).is_none());

        events
            .try_send(Ok(json!({"type":"closed","threadId":"a","tabId":"t",
                "serverEpoch":"s","revision":2})))
            .unwrap();
        cx.run_until_parked();
        assert!(phase(cx).is_none());
        view.read_with(cx, |app, _| assert!(app.previews.open.is_none()));
    }
}
