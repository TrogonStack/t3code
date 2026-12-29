//! Apps that tools answer with, in the feed or over the whole screen.
use super::*;
use crate::composer_context::thread_link;
use crate::net::mcp_app::Reference;
use crate::net::thread_calls::{Answer, Method};
use crate::net::uploads::Picked;
use gpui::{AnyElement, AsyncApp, Div, Task, WeakEntity};
use host::{About, Act, Ask, Call, Download, Host, Source};
use serde_json::{Value, json};
use std::{collections::HashMap, rc::Rc, time::Duration};

mod host;
mod page;
mod relay;

const HEIGHT: f32 = 420.;
const LEAST_HEIGHT: f32 = 80.;
const BELOW: f32 = 8.;
/// More pages than this are not kept once they left the screen.
const KEPT: usize = 4;
const GOODBYE: Duration = Duration::from_secs(2);
const FILE_BYTES: usize = 25 * 1024 * 1024;
const FAILED: &str = "Request failed.";

#[derive(Default)]
pub(super) struct State {
    inline: HashMap<String, Frame>,
    full: Option<Frame>,
    drawn: u64,
}

/// What stands in the place of an app.
enum Stage {
    Asking,
    Open,
    Unsupported,
    /// The app went to another page, which has no say here.
    Left,
    Broken,
    Closed,
    Fullscreen,
    Missing,
}

#[derive(Clone, Copy)]
enum Then {
    Close,
    Expand,
}

struct Frame {
    app: Reference,
    full: bool,
    view: page::View,
    /// Names the document to the environment, which binds the app to it.
    document: String,
    secret: String,
    stage: Stage,
    loaded: bool,
    restarted: bool,
    height: f32,
    host: Host,
    tool: Option<Value>,
    call_known: Option<String>,
    shape: Option<Shape>,
    then: Option<Then>,
    drawn: u64,
    tasks: Vec<Task<()>>,
}

/// What the context of an app is made from, which is cheaper to compare than the context.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    width: f32,
    height: f32,
    colors: [u32; 5],
    tool: bool,
}

impl Frame {
    fn new(app: Reference, full: bool, cx: &Context<App>) -> Option<Self> {
        Some(Self {
            app,
            full,
            view: page::View::new(cx),
            document: crate::compose::new_id().ok()?,
            secret: crate::compose::new_id().ok()?,
            stage: Stage::Asking,
            loaded: false,
            restarted: false,
            height: HEIGHT,
            host: Host::default(),
            tool: None,
            call_known: None,
            shape: None,
            then: None,
            drawn: 0,
            tasks: vec![],
        })
    }

    fn about(&self) -> About<'_> {
        About {
            csp: &self.app.csp,
            permissions: &self.app.permissions,
        }
    }

    fn runs(&self) -> bool {
        matches!(self.stage, Stage::Asking | Stage::Open)
    }

    /// Ends the page, which must not speak or be heard any more.
    fn stop(&mut self, stage: Stage) {
        self.host.dispose();
        self.view.close();
        self.tasks.clear();
        self.stage = stage;
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        if let Some(Act::Post(goodbye)) = self.host.farewell() {
            self.view.tell(&goodbye);
        }
    }
}

fn inline_height(height: f64) -> f32 {
    if height <= 0. {
        return 0.;
    }
    (height as f32).clamp(LEAST_HEIGHT, HEIGHT).round()
}

fn color(color: u32) -> String {
    format!("#{color:06x}")
}

/// The words the contract has for a refusal, which does not carry them.
fn refusal(answer: Result<Answer, async_channel::RecvError>) -> Result<Value, String> {
    let failure = match answer {
        Ok(Ok(value)) => return Ok(value),
        Ok(Err(failure)) => failure,
        Err(_) => return Err(FAILED.into()),
    };
    if failure.tag.as_deref() != Some("McpAppRequestError") {
        let text = Some(failure.message).filter(|message| !message.trim().is_empty());
        return Err(text.unwrap_or_else(|| FAILED.into()));
    }
    Err(match failure.message.as_str() {
        "not-an-app" => "This tool call has no MCP app.",
        "provider-unsupported" => "This thread's provider cannot run MCP app requests.",
        "session-stopped" => "The app's thread is not running. Send a message in the thread that created it to use the app again.",
        "tool-not-callable" => "This app cannot call that tool.",
        "unsupported-content" => "Only text and structured content are supported.",
        _ => "The app's MCP server request failed.",
    }
    .into())
}

impl App {
    fn app_frame(&mut self, view: u64) -> Option<&mut Frame> {
        let inline = self.apps.inline.values_mut();
        let mut frames = inline.chain(self.apps.full.as_mut());
        frames.find(|frame| frame.view.id == view)
    }

    /// Tells whether the page that asked is still there, since answers can take a while.
    fn app_lives(&mut self, view: u64) -> bool {
        self.app_frame(view).is_some_and(|frame| frame.runs())
    }

    fn app_waits_for_user(&self) -> bool {
        let state = self.opened().and_then(|opened| opened.row.state);
        matches!(state, Some("Approval" | "Input"))
    }

    pub(super) fn drop_apps(&mut self) {
        self.apps = State::default();
    }

    pub(super) fn shows_full_app(&self) -> bool {
        self.apps.full.is_some()
    }

    fn app_context(&self, frame: &Frame, shape: Shape) -> Value {
        let look = &self.settings.prefs.appearance;
        let p = look.palette();
        let mut box_size = json!({"width": shape.width});
        let limit = if frame.full { "height" } else { "maxHeight" };
        box_size[limit] = json!(shape.height);
        let hex = |value: u32| json!(color(value));
        let mut context = json!({
            "theme": if p.light { "light" } else { "dark" },
            "styles": {"variables": {
                "--color-background-primary": hex(p.bg),
                "--color-background-secondary": hex(p.card),
                "--color-background-tertiary": hex(p.subtle),
                "--color-background-inverse": hex(p.text),
                "--color-background-danger": hex(p.danger_bg),
                "--color-background-warning": hex(p.warning_bg),
                "--color-text-primary": hex(p.text),
                "--color-text-secondary": hex(p.muted),
                "--color-text-tertiary": hex(p.muted),
                "--color-text-inverse": hex(p.bg),
                "--color-text-danger": hex(p.danger),
                "--color-text-warning": hex(p.warning),
                "--color-border-primary": hex(p.line),
                "--color-border-secondary": hex(p.input_border),
                "--color-border-danger": hex(p.danger),
                "--color-ring-primary": hex(p.accent),
                "--font-sans": "-apple-system, system-ui, sans-serif",
                "--font-mono": "ui-monospace, Menlo, monospace",
                "--border-radius-md": "0.625rem",
            }},
            "displayMode": if frame.full { "fullscreen" } else { "inline" },
            "availableDisplayModes": ["inline", "fullscreen"],
            "containerDimensions": box_size,
            "platform": "mobile",
            "locale": self.language(),
            "timeZone": iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into()),
            "userAgent": concat!("t3-code/", env!("CARGO_PKG_VERSION")),
            "deviceCapabilities": {"touch": true, "hover": false},
            "safeAreaInsets": {"top": 0, "right": 0, "bottom": 0, "left": 0},
        });
        if let Some(tool) = &frame.tool {
            context["toolInfo"] = json!({"tool": tool});
        }
        context
    }

    fn call_app(&self, method: Method, payload: Value) -> Option<async_channel::Receiver<Answer>> {
        self.call_on(self.opened()?.owner, method, payload)
    }

    /// Asks for what the page of a frame still misses. A frame that waits for a connection asks
    /// again when it is next drawn.
    fn feed_frame(&mut self, frame: &mut Frame, cx: &Context<Self>) {
        let (view, app) = (frame.view.id, &frame.app);
        let target = json!({"threadId": app.thread, "itemId": app.item});
        if matches!(frame.stage, Stage::Asking) && frame.tasks.is_empty() {
            let resource = json!({
                "_tag": "attachment",
                "attachmentId": app.attachment,
                "fileName": app.file_name(),
                "mimeType": "text/html",
                "disposition": "inline",
                "renderIntent": "mcp-app",
                "mcpAppDocumentId": frame.document,
            });
            let asset = self.call_app(Method::AssetAddress, json!({"resource": resource}));
            let mut named = target.clone();
            named["name"] = json!(app.tool);
            let tool = self.call_app(Method::AppToolInfo, named);
            let (Some(asset), Some(tool)) = (asset, tool) else {
                return;
            };
            frame.tasks.push(cx.spawn(async move |this, cx| {
                let answer = asset.recv().await;
                let _ = this.update(cx, |app, cx| app.open_app_page(view, answer, cx));
            }));
            frame.tasks.push(cx.spawn(async move |this, cx| {
                if let Ok(Ok(info)) = tool.recv().await
                    && let Some(tool) = info.get("tool").filter(|tool| !tool.is_null())
                {
                    let _ = this.update(cx, |app, cx| {
                        if let Some(frame) = app.app_frame(view) {
                            frame.tool = Some(tool.clone());
                            cx.notify();
                        }
                    });
                }
            }));
        }
        if frame.runs()
            && frame.call_known.as_ref() != Some(&app.revision)
            && let Some(item) = self.call_app(Method::TurnItem, target)
        {
            frame.call_known = Some(app.revision.clone());
            frame.tasks.push(cx.spawn(async move |this, cx| {
                let Ok(Ok(answer)) = item.recv().await else {
                    return;
                };
                let _ = this.update(cx, |app, cx| app.learn_app_call(view, &answer, cx));
            }));
        }
    }

    fn learn_app_call(&mut self, view: u64, answer: &Value, cx: &mut Context<Self>) {
        let Some(frame) = self.app_frame(view) else {
            return;
        };
        let item = &answer["item"];
        if item.is_null() && frame.full {
            frame.stop(Stage::Missing);
            return cx.notify();
        }
        if item["type"] != "dynamic_tool" {
            return;
        }
        let result = item["output"].get("result").filter(|r| r.is_object());
        let acts = frame.host.set_call(Call {
            arguments: item["input"].clone(),
            result: result.cloned(),
        });
        self.do_app_acts(view, acts, false, cx);
    }

    fn open_app_page(
        &mut self,
        view: u64,
        answer: Result<Answer, async_channel::RecvError>,
        cx: &mut Context<Self>,
    ) {
        let base = self.opened().map(|opened| opened.owner).and_then(|owner| {
            let env = self.environments.iter().find(|env| env.id == owner)?;
            Some(env.base.clone())
        });
        let label = self.local("{server} app");
        let Some(frame) = self.app_frame(view) else {
            return;
        };
        cx.notify();
        let address = answer.ok().and_then(Result::ok).and_then(|asset| {
            let base = reqwest::Url::parse(&base?).ok()?;
            let url = base.join(asset["relativeUrl"].as_str()?).ok()?;
            let proof = asset["mcpAppDocumentProof"].as_str().map(str::to_owned);
            (url.origin() == base.origin()).then_some((url, proof))
        });
        match address {
            Some((url, Some(proof))) => {
                let page = relay::page(url.as_str(), &frame.app.allows(), &frame.secret, &proof);
                let label = label.replace("{server}", &frame.app.server);
                frame.view.set_page(page, label);
                frame.stage = Stage::Open;
            }
            // Only an environment that binds the app to its document gives it a bridge.
            Some((_, None)) => frame.stop(Stage::Unsupported),
            None => frame.stop(Stage::Broken),
        }
    }

    pub(super) fn app_event(&mut self, view: u64, event: page::Event, cx: &mut Context<Self>) {
        let Some(frame) = self.app_frame(view) else {
            return;
        };
        match event {
            page::Event::Loaded => frame.loaded = true,
            page::Event::Failed => frame.stop(Stage::Broken),
            page::Event::Gone if frame.restarted => frame.stop(Stage::Broken),
            page::Event::Gone => {
                if let Some(mut fresh) = Frame::new(frame.app.clone(), frame.full, cx) {
                    fresh.restarted = true;
                    *frame = fresh;
                }
            }
            page::Event::Said(text) => {
                let Ok(envelope) = serde_json::from_str::<Value>(&text) else {
                    return;
                };
                if envelope["secret"] != frame.secret.as_str() || !frame.runs() {
                    return;
                }
                let message = &envelope["message"];
                match message["t3"].as_str() {
                    Some("navigated") => frame.stop(Stage::Left),
                    Some("unlinked") => frame.stop(Stage::Unsupported),
                    _ => return self.hear_app(view, message, envelope["active"] == true, cx),
                }
            }
        }
        cx.notify();
    }

    fn hear_app(&mut self, view: u64, message: &Value, active: bool, cx: &mut Context<Self>) {
        let taken = match self.app_frame(view) {
            Some(frame) => std::mem::take(&mut frame.host),
            None => return,
        };
        let mut host = taken;
        let mut acts = vec![];
        let shape = self.app_frame(view).and_then(|frame| frame.shape);
        let frames = self.apps.inline.values().chain(self.apps.full.as_ref());
        if let Some(frame) = frames.into_iter().find(|frame| frame.view.id == view)
            && let Some(shape) = shape
        {
            let context = self.app_context(frame, shape);
            acts = host.receive(message, &frame.about(), &context);
        }
        if let Some(frame) = self.app_frame(view) {
            frame.host = host;
        }
        self.do_app_acts(view, acts, active, cx);
    }

    fn do_app_acts(&mut self, view: u64, acts: Vec<Act>, active: bool, cx: &mut Context<Self>) {
        for act in acts {
            let Some(frame) = self.app_frame(view) else {
                return;
            };
            match act {
                Act::Post(message) => frame.view.tell(&message),
                Act::Height(height) if !frame.full => {
                    let height = inline_height(height);
                    if frame.height != height {
                        frame.height = height;
                        let row = frame.app.id.clone();
                        self.remeasure_row(&row);
                        cx.notify();
                    }
                }
                Act::Height(_) => {}
                Act::Close => self.say_goodbye(view, Then::Close, cx),
                Act::Done => self.after_goodbye(view, cx),
                Act::Do(id, Ask::Full(full)) => self.ask_full(view, &id, full, active, cx),
                Act::Do(id, ask) => {
                    cx.spawn(async move |this, cx| {
                        let result = perform(&this, view, ask, cx).await;
                        let _ = this.update(cx, |app, _| app.answer_app(view, &id, result));
                    })
                    .detach();
                }
            }
        }
    }

    fn answer_app(&mut self, view: u64, id: &Value, result: Result<Value, String>) {
        if let Some(frame) = self.app_frame(view)
            && let Some(Act::Post(answer)) = frame.host.answer(id, result)
        {
            frame.view.tell(&answer);
        }
    }

    fn app_may_expand(&self) -> bool {
        matches!(self.screen, Screen::Thread { .. })
            && !self.app_waits_for_user()
            && !self.covers_thread()
            && !self.files.is_open()
            && !self.reviewing()
    }

    /// Only a touch in the app itself may take over the screen.
    fn ask_full(
        &mut self,
        view: u64,
        id: &Value,
        full: bool,
        active: bool,
        cx: &mut Context<Self>,
    ) {
        let now = self.app_frame(view).is_some_and(|frame| frame.full);
        if full == now || (full && !(active && self.app_may_expand())) {
            let mode = if now { "fullscreen" } else { "inline" };
            return self.answer_app(view, id, Ok(json!({"mode": mode})));
        }
        let then = if full { Then::Expand } else { Then::Close };
        self.say_goodbye(view, then, cx);
    }

    /// Lets the app save what it needs before its page goes away.
    fn say_goodbye(&mut self, view: u64, then: Then, cx: &mut Context<Self>) {
        let Some(frame) = self.app_frame(view) else {
            return;
        };
        if frame.then.replace(then).is_some() {
            return;
        }
        if let Some(Act::Post(goodbye)) = frame.host.farewell() {
            frame.view.tell(&goodbye);
            frame.tasks.push(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(GOODBYE).await;
                let _ = this.update(cx, |app, cx| app.after_goodbye(view, cx));
            }));
        } else {
            self.after_goodbye(view, cx);
        }
    }

    fn after_goodbye(&mut self, view: u64, cx: &mut Context<Self>) {
        let expands = self.app_may_expand();
        let Some(frame) = self.app_frame(view) else {
            return;
        };
        let app = frame.app.clone();
        match frame.then.take() {
            None => return,
            Some(Then::Close) if frame.full => self.close_full_app(cx),
            Some(Then::Close) => frame.stop(Stage::Closed),
            Some(Then::Expand) if expands => {
                frame.stop(Stage::Fullscreen);
                self.apps.full = Frame::new(app, true, cx);
            }
            Some(Then::Expand) => self.reopen_app(&app.id, cx),
        }
        cx.notify();
    }

    fn reopen_app(&mut self, row: &str, cx: &mut Context<Self>) {
        if let Some(frame) = self.apps.inline.get_mut(row)
            && let Some(fresh) = Frame::new(frame.app.clone(), false, cx)
        {
            *frame = fresh;
            self.remeasure_row(row);
            cx.notify();
        }
    }

    fn close_full_app(&mut self, cx: &mut Context<Self>) {
        if let Some(full) = self.apps.full.take() {
            self.reopen_app(&full.app.id, cx);
            cx.notify();
        }
    }

    /// Draws a frame after asking for what it misses and telling it what changed around it.
    fn draw_frame(
        &mut self,
        mut frame: Frame,
        (width, height): (f32, f32),
        cx: &Context<Self>,
    ) -> (Frame, AnyElement) {
        self.feed_frame(&mut frame, cx);
        let p = self.settings.prefs.appearance.palette();
        let shape = Shape {
            width,
            height,
            colors: [p.bg, p.text, p.card, p.accent, p.line],
            tool: frame.tool.is_some(),
        };
        if frame.shape.replace(shape) != Some(shape) {
            let context = self.app_context(&frame, shape);
            if let Some(Act::Post(change)) = frame.host.tell(&context) {
                frame.view.tell(&change);
            }
        }
        let note = |text: &str| {
            let text = self.local(text).replace("{server}", &frame.app.server);
            div()
                .min_w_0()
                .text_size(px(14.))
                .line_height(px(19.))
                .text_center()
                .text_color(rgb(p.muted))
                .child(text.replace("{product}", "T3 Code"))
        };
        let center = || div().size_full().flex().items_center().justify_center();
        let body = match frame.stage {
            Stage::Asking => center().into_any_element(),
            Stage::Open => div()
                .relative()
                .size_full()
                .child(frame.view.element((!frame.full).then(|| self.media.clear.clone())))
                .when(!frame.loaded, |d| {
                    d.child(
                        center()
                            .absolute()
                            .inset_0()
                            .child(self.spinner(20., p.muted, cx)),
                    )
                })
                .into_any_element(),
            Stage::Unsupported => center()
                .rounded(px(8.75))
                .border_1()
                .border_color(rgb(p.line))
                .px(px(14.))
                .child(note("The {server} app needs a newer {product} server on this environment. Update the server to use it."))
                .into_any_element(),
            Stage::Left => center()
                .child(note("The {server} app left its page and was stopped"))
                .into_any_element(),
            Stage::Broken => center()
                .child(note("Unable to load the {server} app"))
                .into_any_element(),
            Stage::Missing => center()
                .items_start()
                .justify_start()
                .p(px(21.))
                .child(note("This app cannot be shown."))
                .into_any_element(),
            Stage::Fullscreen => center()
                .rounded(px(8.75))
                .border_1()
                .border_color(rgb(p.line))
                .child(note("The {server} app is open full screen"))
                .into_any_element(),
            Stage::Closed => {
                let row = frame.app.id.clone();
                center()
                    .flex_col()
                    .gap(px(7.))
                    .rounded(px(8.75))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(note("The {server} app was closed"))
                    .child(
                        div()
                            .id("app-show")
                            .debug_selector(|| "app-show".into())
                            .role(gpui::Role::Button)
                            .aria_label(self.local("Show app"))
                            .h(px(38.5))
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(rgb(p.subtle))
                            .text_size(px(14.))
                            .font_weight(crate::MEDIUM)
                            .text_color(rgb(p.text))
                            .child(self.local("Show app"))
                            .on_click(cx.listener(move |app, _, _, cx| app.reopen_app(&row, cx))),
                    )
                    .into_any_element()
            }
        };
        (frame, body)
    }

    pub(super) fn app_row(&mut self, app: &Reference, width: f32, cx: &Context<Self>) -> Div {
        self.apps.drawn += 1;
        let drawn = self.apps.drawn;
        let known = self.apps.inline.remove(&app.id);
        let frame = known.filter(|frame| frame.app.same(app));
        let Some(mut frame) = frame.or_else(|| Frame::new(app.clone(), false, cx)) else {
            return div();
        };
        frame.app = app.clone();
        frame.drawn = drawn;
        if self.apps.inline.len() >= KEPT {
            let running = self.apps.inline.iter().filter(|(_, frame)| frame.runs());
            let oldest = running.min_by_key(|(_, frame)| frame.drawn);
            let oldest = oldest.filter(|(_, frame)| frame.drawn + 2 * KEPT as u64 <= drawn);
            if let Some(oldest) = oldest.map(|(id, _)| id.clone()) {
                self.apps.inline.remove(&oldest);
            }
        }
        let open = matches!(frame.stage, Stage::Open | Stage::Asking);
        let framed = app.border && frame.height > 0. && open;
        let edge = if framed { 2. } else { 0. };
        let mut height = frame.height + edge;
        if matches!(frame.stage, Stage::Closed | Stage::Fullscreen) {
            height = height.max(LEAST_HEIGHT);
        }
        let size = (width - if app.border { 2. } else { 0. }, HEIGHT);
        let (frame, body) = self.draw_frame(frame, size, cx);
        self.apps.inline.insert(app.id.clone(), frame);
        let p = self.settings.prefs.appearance.palette();
        div()
            .debug_selector(|| "mcp-app".into())
            .w_full()
            .flex_none()
            .h(px(height))
            .when(height > 0., |d| d.mb(px(BELOW)))
            .when(framed, |d| {
                d.rounded(px(8.75))
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(p.line))
            })
            .child(body)
    }

    /// The app over the whole screen.
    pub(super) fn app_screen(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        self.apps.full.as_ref()?;
        if self.app_waits_for_user() {
            self.close_full_app(cx);
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        let top = motion::safe_area(window, cx).top;
        let bottom = motion::bottom_inset(window, cx);
        let bar = px(conversation::HEADER);
        let size = window.viewport_size();
        let place = (
            f32::from(size.width),
            f32::from(size.height - top - bottom - bar),
        );
        let frame = self.apps.full.take()?;
        let title = match frame.stage {
            Stage::Missing => self.local("App"),
            _ => frame.app.server.clone(),
        };
        let (frame, body) = self.draw_frame(frame, place, cx);
        self.apps.full = Some(frame);
        Some(
            div()
                .debug_selector(|| "mcp-app-full".into())
                .occlude()
                .size_full()
                .bg(rgb(p.bg))
                .pt(top)
                .pb(bottom)
                .flex()
                .flex_col()
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .h(bar)
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .border_b(px(0.5))
                        .border_color(rgb(p.line))
                        .child(
                            div()
                                .id("app-exit")
                                .debug_selector(|| "app-exit".into())
                                .role(gpui::Role::Button)
                                .aria_label(self.local("Exit full screen"))
                                .size(px(44.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(rgb(p.card))
                                .border_1()
                                .border_color(rgb(p.line))
                                .child(crate::icons::feed("xmark", 17., p.label()))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    crate::phone::selection_tick();
                                    app.close_full_app(cx);
                                })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(7.))
                                .truncate()
                                .text_center()
                                .text_size(px(17.))
                                .line_height(px(22.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(p.label()))
                                .child(title),
                        )
                        .child(div().size(px(44.)).flex_none()),
                )
                .child(div().flex_1().min_h_0().child(body)),
        )
    }

    /// Asks the user on behalf of an app. A dismissed question is a no.
    fn ask_for_app(
        &self,
        title: &str,
        message: String,
        accept: &str,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        self.ask_anywhere(title.to_owned(), message, self.local(accept), cx)
    }
}

type Done = Result<Value, String>;

/// Does what an app asked for, once the user agreed where that is needed.
async fn perform(this: &WeakEntity<App>, view: u64, ask: Ask, cx: &mut AsyncApp) -> Done {
    let facts = this.update(cx, |app, _| {
        let opened = app.opened()?;
        let (owner, thread) = (opened.owner, opened.id.clone());
        let known = app.app_frame(view)?.app.clone();
        Some((owner, thread, known))
    });
    let Ok(Some((owner, conversation, app))) = facts else {
        return Err(FAILED.into());
    };
    let target = json!({"threadId": app.thread, "itemId": app.item});
    let caller = Caller {
        this,
        view,
        server: app.server,
        target,
    };
    match ask {
        Ask::Tool { name, arguments } => {
            let info = json!({"name": name});
            let info = caller.call(Method::AppToolInfo, info, cx).await?;
            caller.lives(cx)?;
            if info["callable"] != true {
                return Err("This app cannot call that tool.".into());
            }
            if info["readOnly"] != true {
                let tool = info["title"].as_str().unwrap_or(&name).to_owned();
                let shown = serde_json::to_string_pretty(&arguments).unwrap_or_default();
                let title = "Allow {server} to run {tool}?";
                caller.agree(title, &tool, shown, "Allow", cx).await?;
            }
            caller.lives(cx)?;
            let payload = json!({"name": name, "arguments": arguments});
            let result = caller.call(Method::AppCallTool, payload, cx).await?;
            Ok(host::tool_result(&result))
        }
        Ask::Resource(uri) => {
            let payload = json!({"uri": uri});
            caller.call(Method::AppReadResource, payload, cx).await
        }
        Ask::Link(url) => {
            // Nothing here proves that the user touched the link, so each one is asked about.
            let title = "Open a link from {server}?";
            caller.agree(title, "", url.clone(), "Open", cx).await?;
            caller.lives(cx)?;
            let outside = "The link could not be opened.";
            let opened = this.update(cx, |app, cx| {
                let (environment, thread) = thread_link(&url)?;
                let own = app.opened().and_then(|opened| opened.environment.clone());
                (environment.is_none() || environment == own)
                    .then(|| app.open_known_thread(own.as_deref(), &thread, cx))
            });
            let opened = match opened {
                Ok(Some(opened)) => opened,
                _ => crate::phone::open_link(&url).recv().await == Ok(true),
            };
            opened.then(|| json!({})).ok_or_else(|| outside.into())
        }
        Ask::Message(text) => {
            let title = "Send this message from {server}?";
            caller.agree(title, "", text.clone(), "Send", cx).await?;
            caller.lives(cx)?;
            let sent = this.update(cx, |app, cx| app.queue_text(owner, conversation, text, cx));
            let sent = sent.unwrap_or(false);
            sent.then(|| json!({})).ok_or_else(|| FAILED.into())
        }
        Ask::Context(mut context) => {
            context["conversationThreadId"] = json!(conversation);
            caller.call(Method::AppUpdateContext, context, cx).await?;
            Ok(json!({}))
        }
        Ask::Files(files) => {
            // The app hears of a refusal as a result and not as an error.
            let saved = caller.save(files, cx).await;
            Ok(saved.map_or_else(|_| json!({"isError": true}), |()| json!({})))
        }
        Ask::Full(_) => Err(FAILED.into()),
    }
}

struct Caller<'a> {
    this: &'a WeakEntity<App>,
    view: u64,
    server: String,
    /// The tool call that made the app, which limits it to its own server.
    target: Value,
}

impl Caller<'_> {
    fn lives(&self, cx: &mut AsyncApp) -> Result<(), String> {
        let lives = self.this.update(cx, |app, _| app.app_lives(self.view));
        let closed = || "The app document was closed.".to_owned();
        lives.unwrap_or(false).then_some(()).ok_or_else(closed)
    }

    async fn call(&self, method: Method, mut payload: Value, cx: &mut AsyncApp) -> Done {
        for key in ["threadId", "itemId"] {
            payload[key] = self.target[key].clone();
        }
        let answer = self
            .this
            .update(cx, |app, _| app.call_app(method, payload))
            .ok()
            .flatten()
            .ok_or(FAILED)?;
        refusal(answer.recv().await)
    }

    async fn agree(
        &self,
        title: &str,
        tool: &str,
        message: String,
        accept: &'static str,
        cx: &mut AsyncApp,
    ) -> Result<(), String> {
        let asked = self.this.update(cx, |app, cx| {
            let title = app.local(title).replace("{server}", &self.server);
            app.ask_for_app(&title.replace("{tool}", tool), message, accept, cx)
        });
        let agreed = match asked {
            Ok(asked) => asked.await,
            Err(_) => false,
        };
        agreed.then_some(()).ok_or_else(|| host::DECLINED.into())
    }

    async fn save(&self, files: Vec<Download>, cx: &mut AsyncApp) -> Result<(), String> {
        let names: Vec<_> = files.iter().map(|file| file.name.as_str()).collect();
        let title = "Save a file from {server}?";
        self.agree(title, "", names.join(", "), "Save", cx).await?;
        for file in files {
            self.lives(cx)?;
            let bytes = match file.source {
                Source::Bytes(bytes) => Some(bytes),
                Source::Resource(uri) => {
                    let payload = json!({"uri": uri});
                    let read = self.call(Method::AppReadResource, payload, cx).await?;
                    host::bytes(&read["contents"][0])
                }
            };
            let bytes = bytes
                .filter(|bytes| bytes.len() <= FILE_BYTES)
                .ok_or(FAILED)?;
            self.lives(cx)?;
            let id = crate::compose::new_id().map_err(|_| FAILED)?;
            let picked = Rc::new(Picked {
                reference: None,
                name: file.name,
                mime: String::new(),
                path: std::env::temp_dir().join(id),
                size: bytes.len() as u64,
                is_pasted_text: false,
            });
            std::fs::write(&picked.path, bytes).map_err(|_| FAILED)?;
            let shared = cx.update(|cx| {
                let window = *cx.windows().first()?;
                window
                    .update(cx, |_, window, _| link_menu::share_file(window, &picked))
                    .ok()
            });
            if shared != Some(true) {
                return Err(FAILED.into());
            }
        }
        Ok(())
    }
}

#[cfg(all(test, target_os = "macos", feature = "headless-screenshots"))]
pub(super) enum Shown {
    Loading,
    Closed,
    Unsupported,
    Broken,
    Full,
    Missing,
}

#[cfg(all(test, target_os = "macos", feature = "headless-screenshots"))]
impl App {
    pub(super) fn show_app(&mut self, shown: Shown, cx: &mut Context<Self>) {
        let frame = self.apps.inline.values_mut().next().unwrap();
        frame.stage = match shown {
            Shown::Loading => Stage::Open,
            Shown::Closed => Stage::Closed,
            Shown::Unsupported => Stage::Unsupported,
            Shown::Broken => Stage::Broken,
            Shown::Full | Shown::Missing => Stage::Fullscreen,
        };
        let app = frame.app.clone();
        if let Shown::Full | Shown::Missing = shown {
            let mut full = Frame::new(app, true, cx).unwrap();
            let missing = matches!(shown, Shown::Missing);
            full.stage = if missing { Stage::Missing } else { Stage::Open };
            self.apps.full = Some(full);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use crate::net::{Command, thread_calls::Request, transcript::Media};

    type Calls = async_channel::Receiver<(Owner, Command)>;

    fn next(calls: &Calls, method: Method) -> Request {
        std::iter::from_fn(|| calls.try_recv().ok())
            .find_map(|(_, command)| match command {
                Command::ThreadCall(request) if request.method == method => Some(*request),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {method:?}"))
    }

    fn says(app: &mut App, view: u64, active: bool, message: Value, cx: &mut Context<App>) {
        let secret = app.app_frame(view).unwrap().secret.clone();
        let text = json!({"secret": secret, "active": active, "message": message}).to_string();
        app.app_event(view, page::Event::Said(text), cx);
    }

    fn told(app: &mut App, view: u64) -> Vec<Value> {
        app.app_frame(view).unwrap().view.told.take()
    }

    #[gpui::test]
    fn an_app_reaches_outside_only_after_the_user_agreed(cx: &mut gpui::TestAppContext) {
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            let mut env = Environment::new(1, "https://example.test".into());
            env.status = Status::Connected;
            env.access.read = true;
            env.rows.push(ThreadRow {
                id: "a".into(),
                ..Default::default()
            });
            app.environments.push(env);
            app.open(1, "a".into(), "First".into(), cx);
            let item = json!({"id":"i","threadId":"a","type":"dynamic_tool","status":"completed",
                "toolName":"maps.show","updatedAt":"2026-01-01T00:00:00Z","output":{"t3McpApp":{
                "attachmentId":"x","server":"maps","tool":"show","resourceUri":"ui://maps"}}});
            let frame =
                json!({"kind":"snapshot","projection":{"visibleTurnItems":[{"item":item}]}});
            let media = Media::read(&frame).unwrap();
            app.apply(1, Update::Media("a".into(), media), cx);
            let entry = Entry {
                id: "i".into(),
                kind: Kind::Work,
                text: "maps".into(),
            };
            app.apply(1, Update::Transcript("a".into(), vec![entry]), cx);
            app
        });
        draw(cx);
        let asset = next(&calls, Method::AssetAddress);
        assert_eq!(asset.payload["resource"]["renderIntent"], "mcp-app");
        let address = json!({"relativeUrl":"/api/assets/x","mcpAppDocumentProof":"p"});
        asset.reply.try_send(Ok(address)).unwrap();
        while calls.try_recv().is_ok() {}
        cx.run_until_parked();
        draw(cx);
        let id = view.update(cx, |app, cx| {
            let frame = app.apps.inline.values().next().unwrap();
            assert!(matches!(frame.stage, Stage::Open));
            let id = frame.view.id;
            let forged =
                json!({"secret":"guess","message":{"jsonrpc":"2.0","id":1,"method":"ping"}});
            app.app_event(id, page::Event::Said(forged.to_string()), cx);
            assert_eq!(told(app, id), Vec::<Value>::new());
            for (n, method, params) in [
                (1, "ui/open-link", json!({"url":"https://maps.dev"})),
                (2, "ui/request-display-mode", json!({"mode":"fullscreen"})),
            ] {
                let message = json!({"jsonrpc":"2.0","id":n,"method":method,"params":params});
                says(app, id, false, message, cx);
            }
            let stays = json!({"jsonrpc":"2.0","id":2,"result":{"mode":"inline"}});
            assert_eq!(told(app, id), [stays]);
            id
        });
        cx.run_until_parked();
        cx.platform().simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        view.update(cx, |app, cx| {
            assert_eq!(told(app, id)[0]["error"]["message"], host::DECLINED);
            let call =
                json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"zoom"}});
            says(app, id, true, call, cx);
        });
        cx.run_until_parked();
        let info = next(&calls, Method::AppToolInfo);
        assert_eq!(
            info.payload,
            json!({"threadId":"a","itemId":"i","name":"zoom"})
        );
        info.reply
            .try_send(Ok(json!({"callable":true,"readOnly":false})))
            .unwrap();
        cx.run_until_parked();
        assert!(calls.is_empty());
        cx.platform().simulate_prompt_answer("Allow");
        cx.run_until_parked();
        let call = next(&calls, Method::AppCallTool);
        assert_eq!(call.payload["arguments"], json!({}));
        view.update(cx, |app, cx| {
            let full = json!({"jsonrpc":"2.0","id":4,"method":"ui/request-display-mode",
                "params":{"mode":"fullscreen"}});
            says(app, id, true, full, cx);
            assert!(app.shows_full_app());
        });
        draw(cx);
        tap(cx, "app-exit");
        view.update(cx, |app, _| {
            assert!(!app.shows_full_app());
            let frame = app.apps.inline.values().next().unwrap();
            assert!(matches!(frame.stage, Stage::Asking) && frame.view.id != id);
        });
    }
}
