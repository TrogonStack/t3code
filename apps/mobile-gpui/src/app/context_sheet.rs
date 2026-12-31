use super::draft::syntax::Source;
use super::queue_sheet::{
    INSET, RETURN, SCALE, SLIDE, ease, sheet_bar, sheet_button, stop_fling, touches,
};
use super::*;
use crate::icons;
use code::{Kind, Line};
use gpui::{
    AnyElement, Bounds, Div, Pixels, Point, ScrollDelta, ScrollEvent, ScrollHandle, ScrollSource,
    Stateful, TouchPhase, canvas, fill, point, size,
};
use serde_json::Value;
use std::{cell::Cell, rc::Rc, time::Instant};

pub(super) mod code;

pub(super) const HEADER: f32 = 73.3;
const CODE_ROW: f32 = 22.;
const CODE_LEFT: f32 = 50.;
const CHANGE_BAR: f32 = 4.;
pub(super) const EXPAND_AT: f32 = 60.;
pub(super) const CLOSE_AT: f32 = 100.;

pub(super) struct Sheet {
    title: SharedString,
    parts: Rc<[Part]>,
    stop: Stop,
    /// How far the sheet stands above its short height. It is negative on the way out.
    lift: f32,
    glide: Option<(Instant, f32)>,
    touch: Option<Touch>,
    header: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Stop {
    Closed,
    Short,
    Tall,
}

pub(super) struct Touch {
    pub(super) from: Point<Pixels>,
    pub(super) total: Point<Pixels>,
    pub(super) lift: f32,
    pub(super) pulls: Option<bool>,
}

pub(super) enum Part {
    Note(String),
    Text(String),
    Terminal(String),
    Field(String, String),
    Mono(String, String),
    Code(String, &'static str, Code),
    Comment(Comment),
    Link(String, String),
    Quote(quotes::Quoted),
    Group(Vec<Part>),
    Setup,
    SignIn,
}

pub(super) struct Code {
    source: String,
    lines: Vec<Line>,
    syntax: Source,
    scroll: ScrollHandle,
}

/// A note on a part of a change, with the lines it is about.
pub(super) struct Comment {
    path: String,
    section: String,
    range: String,
    text: String,
    blocks: Rc<[transcript::Block]>,
    diff: Option<Diff>,
}

enum Diff {
    Lines(Code),
    Plain(String, String, Source),
}

impl Code {
    fn new(source: String, lines: Vec<Line>) -> Self {
        Self {
            source,
            lines,
            syntax: Source::default(),
            scroll: ScrollHandle::new(),
        }
    }
}

impl Comment {
    pub(super) fn new(
        [path, section, range, text]: [String; 4],
        patch: &str,
        language: Option<&str>,
    ) -> Self {
        let changes = language.is_none_or(|language| language == "diff");
        let lines = changes.then(|| code::diff(patch)).flatten();
        let diff = match lines {
            Some(lines) => {
                let shown = lines.iter().map(|line| match line.kind {
                    Kind::Hunk => "",
                    _ => &line.text,
                });
                let source = shown.collect::<Vec<_>>().join("\n");
                Some(Diff::Lines(Code::new(source, lines)))
            }
            None if patch.trim().is_empty() => None,
            None => {
                let language = language.unwrap_or("diff").to_owned();
                let patch = patch.trim_end_matches('\n').to_owned();
                Some(Diff::Plain(language, patch, Source::default()))
            }
        };
        Self {
            path,
            section,
            range,
            blocks: transcript::blocks(&text),
            text,
            diff,
        }
    }
}

impl Part {
    fn scrolls(&self) -> Vec<&ScrollHandle> {
        match self {
            Self::Code(_, _, code) => vec![&code.scroll],
            Self::Comment(Comment {
                diff: Some(Diff::Lines(code)),
                ..
            }) => vec![&code.scroll],
            Self::Group(parts) => parts.iter().flat_map(Self::scrolls).collect(),
            _ => vec![],
        }
    }
}

impl Sheet {
    pub(super) fn parts(&self) -> &[Part] {
        &self.parts
    }

    fn lift(&self, target: f32, now: Instant) -> f32 {
        match self.glide {
            Some((since, from)) => from + (target - from) * ease(since, now, self.length()),
            None if self.touch.as_ref().is_some_and(|t| t.pulls == Some(true)) => self.lift,
            None => target,
        }
    }

    fn length(&self) -> std::time::Duration {
        if self.stop == Stop::Tall {
            RETURN
        } else {
            SLIDE
        }
    }
}

/// The two heights of the sheet.
fn heights(window: &Window, cx: &gpui::App) -> (f32, f32) {
    let tall = f32::from(window.viewport_size().height - motion::safe_area(window, cx).top);
    (tall / 2., tall)
}

pub(super) fn target(stop: Stop, (short, tall): (f32, f32)) -> f32 {
    match stop {
        Stop::Closed => -short - INSET,
        Stop::Short => 0.,
        Stop::Tall => tall - short,
    }
}

pub(super) fn selectable(body: Div, text: &str) -> Div {
    let text = text.to_owned();
    media::on_hold(body, move |_, window, _| {
        artifact::select_text(window, &text);
    })
}

impl App {
    pub(super) fn open_context(
        &mut self,
        label: String,
        record: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = record.and_then(|record| record["terminalLabel"].as_str());
        let title = title.map_or(label, str::to_owned);
        self.present_context(title.into(), self.context_parts(record), window, cx);
    }

    pub(super) fn open_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.local("Worktree setup");
        self.present_context(title.into(), vec![Part::Setup], window, cx);
    }

    pub(super) fn show_sign_in(
        &mut self,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.present_context(title.into(), vec![Part::SignIn], window, cx);
    }

    pub(super) fn present_context(
        &mut self,
        title: SharedString,
        parts: Vec<Part>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.popup = None;
        let now = cx.background_executor().now();
        let closed = target(Stop::Closed, heights(window, cx));
        self.media.context = Some(Sheet {
            title,
            parts: parts.into(),
            stop: Stop::Short,
            lift: 0.,
            glide: (!motion::reduce_motion(cx)).then_some((now, closed)),
            touch: None,
            header: Default::default(),
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    /// Whether the sheet is on its way out. An unsaved change can hold it back.
    pub(super) fn close_context(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.settle_context(Stop::Closed, window, cx);
        let sheet = self.media.context.as_ref();
        sheet.is_none_or(|sheet| sheet.stop == Stop::Closed)
    }

    /// Closes the sheet without saving what was changed in it.
    pub(super) fn drop_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.blur(cx);
        self.glide_context(Stop::Closed, window, cx);
    }

    pub(super) fn raise_context(&mut self, window: &Window, cx: &mut Context<Self>) {
        let sheet = self.media.context.as_ref();
        if sheet.is_some_and(|sheet| sheet.stop == Stop::Short) {
            self.glide_context(Stop::Tall, window, cx);
        }
    }

    /// Scrolls up what the keyboard covers by this much.
    pub(super) fn reveal_in_context(&self, covered: Pixels) {
        if let Some(sheet) = &self.media.context
            && covered > px(0.)
        {
            let offset = sheet.scroll.offset();
            sheet.scroll.set_offset(point(offset.x, offset.y - covered));
        }
    }

    fn settle_context(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self.media.context.as_ref().map(|sheet| sheet.stop) else {
            return;
        };
        let held = stop == Stop::Closed && from != stop && !self.finish_quote(window, cx);
        self.glide_context(if held { from } else { stop }, window, cx);
    }

    fn glide_context(&mut self, stop: Stop, window: &Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let sizes = heights(window, cx);
        let still = motion::reduce_motion(cx);
        let Some(sheet) = &mut self.media.context else {
            return;
        };
        let from = sheet.lift(target(sheet.stop, sizes), now);
        sheet.stop = stop;
        sheet.touch = None;
        if stop == Stop::Closed {
            self.sign_ins.close();
            window.dismiss_virtual_keyboard();
        }
        sheet.glide = (!still).then_some((now, from));
        if still && stop == Stop::Closed {
            self.media.context = None;
        }
        cx.notify();
    }

    fn advance_context(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(sheet) = &mut self.media.context else {
            return;
        };
        let length = sheet.length();
        if sheet
            .glide
            .is_some_and(|(since, _)| now.saturating_duration_since(since) >= length)
        {
            sheet.glide = None;
            if sheet.stop == Stop::Closed {
                self.media.context = None;
            }
        }
        cx.notify();
    }

    fn context_touch(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        if event.source != ScrollSource::Touch {
            return;
        }
        let now = cx.background_executor().now();
        let sizes = heights(window, cx);
        let Some(sheet) = &mut self.media.context else {
            return;
        };
        let lift = sheet.lift(target(sheet.stop, sizes), now);
        if event.touch_phase == TouchPhase::Started {
            sheet.touch = (sheet.stop != Stop::Closed).then_some(Touch {
                from: event.position,
                total: delta,
                lift,
                pulls: None,
            });
            return;
        }
        let Some(touch) = &mut sheet.touch else {
            return;
        };
        touch.total += delta;
        let total = touch.total;
        if touch.pulls.is_none() && total != Point::default() {
            let from = touch.from;
            let resting = |scroll: &ScrollHandle| scroll.offset().y >= px(0.);
            let inner = sheet.parts.iter().flat_map(Part::scrolls);
            let mut inner = inner.filter(|scroll| scroll.bounds().contains(&from));
            let at_top = resting(&sheet.scroll) && inner.all(resting);
            let vertical = total.y.abs() >= total.x.abs();
            touch.lift = lift;
            touch.pulls = Some(
                sheet.header.get().contains(&from)
                    || (vertical && (sheet.stop == Stop::Short || (total.y > px(0.) && at_top))),
            );
        }
        let pulls = touch.pulls == Some(true);
        let start = touch.lift;
        let ended = matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled);
        if !pulls {
            if ended {
                sheet.touch = None;
            }
            return;
        }
        cx.stop_propagation();
        let (short, tall) = sizes;
        sheet.glide = None;
        sheet.lift = (start - f32::from(total.y)).min(tall - short);
        if ended {
            let moved = sheet.lift - target(sheet.stop, sizes);
            let stop = match sheet.stop {
                stop if event.touch_phase == TouchPhase::Cancelled => stop,
                Stop::Short if moved > EXPAND_AT => Stop::Tall,
                Stop::Short if moved < -CLOSE_AT => Stop::Closed,
                Stop::Tall if moved < short / 2. - tall => Stop::Closed,
                Stop::Tall if moved < (short - tall) / 2. => Stop::Short,
                stop => stop,
            };
            stop_fling(event.position, window, cx);
            self.settle_context(stop, window, cx);
        }
        cx.notify();
    }

    fn context_parts(&self, record: Option<&Value>) -> Vec<Part> {
        let Some(record) = record else {
            return vec![Part::Text(self.local("Context unavailable. The reference was copied without its payload. Copy it again from the original message or remove it."))];
        };
        let text = |key: &str| record[key].as_str().unwrap_or_default().to_owned();
        let kind = record["kind"].as_str().unwrap_or_default();
        let known = record.get("payload").is_none();
        let mut parts = match kind {
            "terminal" if known => {
                let lines = self.local("Lines {start}–{end}");
                let lines = lines
                    .replace("{start}", &record["lineStart"].to_string())
                    .replace("{end}", &record["lineEnd"].to_string());
                vec![Part::Note(lines), Part::Terminal(text("text"))]
            }
            "review-comment" if known => self.review_parts(record),
            "preview-annotation" if known => {
                let title = record["pageTitle"].as_str().unwrap_or(&text("pageUrl")).to_owned();
                let changes = record["styleChanges"].as_array().into_iter().flatten();
                let changes: Vec<_> = changes.filter_map(Value::as_str).collect();
                let elements = record["elements"].as_array().into_iter().flatten();
                let mut parts = vec![
                    Part::Field(self.local("Page"), title),
                    Part::Field(self.local("URL"), text("pageUrl")),
                    Part::Field(self.local("Comment"), text("comment")),
                    Part::Field(self.local("Selection"), text("targetSummary")),
                    Part::Field(self.local("Requested changes"), changes.join("\n")),
                ];
                parts.extend(elements.map(|element| Part::Group(self.element_parts(element))));
                parts
            }
            "element" if known => {
                let mut parts = vec![Part::Field(self.local("Page"), text("pageUrl"))];
                parts.extend(self.element_parts(record));
                parts
            }
            "mention" if known => vec![Part::Mono(self.local("Path"), text("path"))],
            "environment" if known => vec![Part::Field(self.local("Machine"), text("label"))],
            "skill" if known => vec![Part::Group(vec![
                Part::Field(self.local("Skill"), text("name")),
                Part::Field(
                    self.local("Description"),
                    self.local("No description is available for this skill."),
                ),
            ])],
            _ => vec![Part::Text(self.local("This context type is not supported by this version of the app. Its payload will be preserved when sent."))],
        };
        parts.retain(|part| match part {
            Part::Field(_, value) | Part::Mono(_, value) => !value.is_empty(),
            _ => true,
        });
        parts
    }

    fn element_parts(&self, element: &Value) -> Vec<Part> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let name = match element["componentName"].as_str() {
            Some(name) => name.to_owned(),
            None => text(&element["tagName"]),
        };
        let source = &element["source"];
        let mut place = text(&source["fileName"]);
        if !place.is_empty() {
            for key in ["lineNumber", "columnNumber"] {
                let Some(number) = source[key].as_u64() else {
                    break;
                };
                place.push_str(&format!(":{number}"));
            }
        }
        let place = [text(&source["functionName"]), place];
        let place: Vec<_> = place.into_iter().filter(|part| !part.is_empty()).collect();
        let code = |label, path, key: &str| {
            let source = text(&element[key]);
            let lines = code::numbered(&source);
            Part::Code(self.local(label), path, Code::new(source, lines))
        };
        let mut parts = vec![
            Part::Field(self.local("Element"), name),
            Part::Mono(self.local("Selector"), text(&element["selector"])),
            Part::Mono(self.local("Source"), place.join("\n")),
            code("HTML", "element.html", "htmlPreview"),
            code("Styles", "styles.css", "styles"),
        ];
        parts.retain(|part| match part {
            Part::Field(_, value) | Part::Mono(_, value) => !value.is_empty(),
            Part::Code(_, _, code) => !code.source.is_empty(),
            _ => true,
        });
        parts
    }

    fn review_parts(&self, record: &Value) -> Vec<Part> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let mut parts = vec![];
        let pull = &record["pullRequest"];
        if pull.is_object() {
            let state = match pull["state"].as_str() {
                _ if pull["isDraft"] == true => "draft",
                Some("open") => "open",
                Some("closed") => "closed",
                _ => "merged",
            };
            let [title, head, base] =
                ["title", "headBranch", "baseBranch"].map(|key| text(&pull[key]));
            parts.push(Part::Field(
                format!("#{} · {}", pull["number"], self.local(state)),
                format!("{title}\n{head} → {base}"),
            ));
        }
        if !text(&record["sectionId"]).starts_with("pull-request:") {
            parts.push(Part::Comment(Comment::new(
                [
                    text(&record["filePath"]),
                    text(&record["sectionTitle"]),
                    self.range_words(&text(&record["rangeLabel"])),
                    text(&record["text"]),
                ],
                &text(&record["diff"]),
                record["fenceLanguage"].as_str(),
            )));
        }
        let url = text(&pull["url"]);
        let scheme = url
            .split_once("://")
            .map(|(scheme, _)| scheme.to_lowercase());
        if matches!(scheme.as_deref(), Some("http" | "https")) {
            parts.push(Part::Link(self.local("Open pull request"), url));
        }
        parts
    }

    pub(super) fn context_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let now = cx.background_executor().now();
        let sheet = self.media.context.as_ref()?;
        if sheet.glide.is_some() {
            cx.on_next_frame(window, Self::advance_context);
        }
        let sizes = heights(window, cx);
        let (short, tall) = sizes;
        let lift = sheet.lift(target(sheet.stop, sizes), now);
        let open = (lift / (tall - short)).clamp(0., 1.);
        let drop = (-lift).max(0.);
        let inset = INSET * (1. - open);
        let s = SCALE + (1. - SCALE) * open;
        let (parts, title) = (sheet.parts.clone(), sheet.title.clone());
        let (header, scroll) = (sheet.header.clone(), sheet.scroll.clone());
        let p = self.settings.prefs.appearance.palette();
        let view = window.viewport_size();
        let below = motion::bottom_inset(window, cx);
        let width = f32::from(view.width) - 2. * inset;
        let dim = if p.light { 0.2 } else { 0.5 } * (1. - (drop / (short + INSET)).clamp(0., 1.));
        let inner = width - 2. * 20. * s;
        let body: Vec<_> = parts
            .iter()
            .enumerate()
            .map(|(at, part)| self.context_part(part, &at.to_string(), s, inner, window, cx))
            .collect();
        let bar = sheet_bar(p, s, title)
            .h(px(HEADER * s))
            .child(
                canvas(move |bounds, _, _| header.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(
                sheet_button("close-context", p, self.local("Close"), 45. * s)
                    .top(px((42. - 22.5) * s))
                    .right(px(19.3 * s))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.close_context(window, cx);
                    })),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .child(touches(cx, Self::context_touch))
                .child(
                    div()
                        .id("context-backdrop")
                        .debug_selector(|| "context-backdrop".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Close"))
                        .absolute()
                        .inset_0()
                        .bg(gpui::black().opacity(dim))
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.close_context(window, cx);
                        })),
                )
                .child(
                    div()
                        .debug_selector(|| "context-sheet".into())
                        .absolute()
                        .left(px(inset))
                        .w(px(width))
                        .bottom(px(inset - drop))
                        .h(px(short + lift.max(0.)))
                        .occlude()
                        .overflow_hidden()
                        .rounded_t(px(38.))
                        .rounded_b(px(47. * (1. - open)))
                        .bg(rgb(p.bg))
                        .border_1()
                        .border_color(appearance::tint(p.line, 0.5))
                        .text_color(rgb(p.text))
                        .flex()
                        .flex_col()
                        .child(bar)
                        .child(
                            div()
                                .id("context-body")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .restrict_scroll_to_axis()
                                .track_scroll(&scroll)
                                .px(px(20. * s - 1.))
                                .pt(px(12. * s))
                                .pb(below.max(px(20.)))
                                .child(div().flex().flex_col().gap(px(16. * s)).children(body)),
                        ),
                ),
        )
    }

    fn context_part(
        &mut self,
        part: &Part,
        id: &str,
        s: f32,
        width: f32,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let prefs = &self.settings.prefs.appearance;
        let (p, mono) = (prefs.palette(), prefs.mono());
        let sized = |text: f32, line: f32| {
            div()
                .min_w_0()
                .text_size(px(text * s))
                .line_height(px(line * s))
        };
        let label = |text: &str| {
            sized(13., 17.7)
                .text_color(rgb(p.muted))
                .child(text.to_owned())
        };
        let field = |name: &str| {
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(3.5 * s))
                .child(label(name))
        };
        match part {
            Part::Quote(quoted) => self.quote_part(quoted, s, cx),
            Part::Setup => self.setup_details(s, cx).into_any_element(),
            Part::SignIn => self.sign_in_form(s, window, cx).into_any_element(),
            Part::Note(text) => sized(14., 19.)
                .text_color(rgb(p.muted))
                .child(text.clone())
                .into_any_element(),
            Part::Text(text) => sized(16., 23.).child(text.clone()).into_any_element(),
            Part::Terminal(text) => {
                let body = div()
                    .id(SharedString::from(format!("context-terminal-{id}")))
                    .flex()
                    .rounded(px(10.5 * s))
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .child(
                        div()
                            .flex_none()
                            .p(px(12. * s))
                            .whitespace_nowrap()
                            .font_family(mono)
                            .text_size(px(13. * s))
                            .line_height(px(20. * s))
                            .child(text.clone()),
                    );
                selectable(div().child(body), text).into_any_element()
            }
            Part::Field(name, value) => selectable(
                field(name).child(sized(16., 23.).child(value.clone())),
                value,
            )
            .into_any_element(),
            Part::Mono(name, value) => selectable(
                field(name).child(sized(14., 19.).font_family(mono).child(value.clone())),
                value,
            )
            .into_any_element(),
            Part::Code(name, path, code) => {
                let rows = code.lines.len() as f32;
                let body = self.code_lines(code, path, id, s, cx);
                let body = div()
                    .h(px((rows * CODE_ROW + 36.).clamp(100., 260.) * s))
                    .rounded(px(10.5 * s))
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.card))
                    .overflow_hidden()
                    .child(body);
                selectable(field(name).child(body), &code.source).into_any_element()
            }
            Part::Group(parts) => {
                let parts: Vec<_> = parts
                    .iter()
                    .enumerate()
                    .map(|(at, part)| {
                        self.context_part(part, &format!("{id}-{at}"), s, width, window, cx)
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px(10.5 * s))
                    .children(parts)
                    .into_any_element()
            }
            Part::Link(name, url) => {
                let url = url.clone();
                div()
                    .id("open-pull-request")
                    .debug_selector(|| "open-pull-request".into())
                    .role(gpui::Role::Link)
                    .aria_label(name.clone())
                    .rounded(px(10.5 * s))
                    .bg(rgb(p.subtle))
                    .p(px(14. * s))
                    .text_size(px(16. * s))
                    .line_height(px(23. * s))
                    .child(name.clone())
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.close_context(window, cx);
                        cx.open_url(&url);
                    }))
                    .into_any_element()
            }
            Part::Comment(comment) => {
                let row = SharedString::from("context");
                self.comment_card(comment, id, &row, false, (s, width), cx)
                    .into_any_element()
            }
        }
    }

    fn comment_range(&self, range: &str) -> String {
        let line = |text: &str| {
            let digits = text.trim_start_matches(['+', '-']).trim_start_matches('L');
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        };
        match range.split_once(" to ") {
            Some((start, end)) if line(start) && line(end) => self
                .local("{start} to {end}")
                .replace("{start}", start)
                .replace("{end}", end),
            _ => range.to_owned(),
        }
    }

    pub(super) fn comment_card(
        &mut self,
        comment: &Comment,
        id: &str,
        row: &SharedString,
        user: bool,
        (s, width): (f32, f32),
        cx: &Context<Self>,
    ) -> Div {
        let prefs = &self.settings.prefs.appearance;
        let (p, mono, light) = (prefs.palette(), prefs.mono(), prefs.is_light());
        let about = format!(
            "{} · {}",
            comment.section,
            self.comment_range(&comment.range)
        );
        let side = 10.5 * s;
        let head = div()
            .flex()
            .items_center()
            .gap(px(7. * s))
            .px(px(side))
            .py(px(7. * s))
            .child(
                div()
                    .flex_none()
                    .size(px(21. * s))
                    .rounded(px(7. * s))
                    .bg(rgb(p.subtle))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::feed("doc.text", 13. * s, p.muted)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13. * s))
                    .line_height(px(17. * s))
                    .child(
                        div()
                            .truncate()
                            .font_family(mono)
                            .child(comment.path.clone()),
                    )
                    .child(div().text_color(rgb(p.muted)).child(about)),
            );
        let ruled = || div().border_t_1().border_color(rgb(p.line));
        let words = (!comment.text.is_empty()).then(|| {
            let width = width - 2. * side - 2.;
            let body = transcript::message(&comment.blocks, self, row, user, width, cx);
            let size = self.settings.prefs.appearance.text_size();
            selectable(
                ruled().p(px(side)).text_size(px(size)).child(body),
                &comment.text,
            )
        });
        let diff = comment.diff.as_ref().map(|diff| match diff {
            Diff::Lines(code) => {
                let rows = code.lines.len() as f32;
                ruled()
                    .h(px((rows * CODE_ROW + 6.).clamp(48., 360.) * s))
                    .child(self.code_lines(code, &comment.path, id, s, cx))
            }
            Diff::Plain(language, text, syntax) => ruled().bg(rgb(p.code_bg)).child(
                div()
                    .id(SharedString::from(format!("context-plain-{id}")))
                    .flex()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .child(
                        div()
                            .flex_none()
                            .p(px(10. * s))
                            .whitespace_nowrap()
                            .font_family(mono)
                            .text_size(px(12. * s))
                            .line_height(px(CODE_ROW * s))
                            .child(syntax.highlight(language, text.clone(), light, cx)),
                    ),
            ),
        });
        div()
            .rounded(px(16. * s))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.card))
            .overflow_hidden()
            .child(head)
            .children(words)
            .children(diff)
    }

    /// Code with line numbers that stay in place when long lines scroll.
    fn code_lines(
        &self,
        code: &Code,
        path: &str,
        id: &str,
        s: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let prefs = &self.settings.prefs.appearance;
        let (p, mono, light) = (prefs.palette(), prefs.mono(), prefs.is_light());
        let row = CODE_ROW * s;
        let patch = code.lines.iter().any(|line| line.kind != Kind::Context);
        let edge = if patch { CHANGE_BAR } else { 0. };
        let left = (CODE_LEFT + edge) * s;
        let pick = |on_light, on_dark| if light { on_light } else { on_dark };
        let bar = |kind| match kind {
            Kind::Added => Some(0x00cab1),
            Kind::Deleted => Some(0xff2e3f),
            _ => None,
        };
        let lines = code.lines.iter().enumerate().map(|(at, line)| {
            let (back, number) = match line.kind {
                Kind::Hunk => (Some(p.subtle), p.muted),
                Kind::Context => (None, p.muted),
                Kind::Added => (Some(pick(0xe5f8f5, 0x0d2f28)), pick(0x199f43, 0x5ecc71)),
                Kind::Deleted => (Some(pick(0xffe6e7, 0x391415)), pick(0xd52c36, 0xff6762)),
            };
            div()
                .absolute()
                .top(px(at as f32 * row))
                .left_0()
                .w_full()
                .h(px(row))
                .when_some(back, |d, back| d.bg(rgb(back)))
                .children(line.number.map(|shown| {
                    div()
                        .w(px((38.5 + edge) * s))
                        .flex()
                        .justify_end()
                        .font_family(mono)
                        .text_size(px(11. * s))
                        .line_height(px(row))
                        .text_color(rgb(number))
                        .child(shown.to_string())
                }))
        });
        let bars: Vec<_> = code.lines.iter().map(|line| bar(line.kind)).collect();
        let bars = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let wide = px(CHANGE_BAR * s);
                for (at, color) in bars.iter().enumerate() {
                    let Some(color) = *color else {
                        continue;
                    };
                    let from = bounds.origin + point(px(0.), px(at as f32 * row));
                    let (tall, step) = if color == 0xff2e3f {
                        (1., 2.)
                    } else {
                        (row, row)
                    };
                    let mut y = 0.;
                    while y < row {
                        let place = Bounds::new(from + point(px(0.), px(y)), size(wide, px(tall)));
                        window.paint_quad(fill(place, rgb(color)));
                        y += step;
                    }
                }
            },
        )
        .absolute()
        .size_full();
        let marks: Vec<_> = code
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| !line.changed.is_empty())
            .filter_map(|(at, line)| {
                let text = SharedString::from(line.text.clone());
                Some((at, text, line.changed.clone(), bar(line.kind)?))
            })
            .collect();
        let font = gpui::font(mono);
        let marks = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                for (at, text, changed, color) in marks {
                    let run = gpui::TextRun {
                        len: text.len(),
                        font: font.clone(),
                        ..Default::default()
                    };
                    let system = window.text_system().clone();
                    let shaped = system.layout_line(&text, px(12. * s), &[run], None);
                    for range in changed {
                        let start = shaped.x_for_index(range.start);
                        let top = at as f32 * row + (row - 14.3 * s) / 2.;
                        let place = Bounds::new(
                            bounds.origin + point(px(3.5 * s) + start, px(top)),
                            size(shaped.x_for_index(range.end) - start, px(14.3 * s)),
                        );
                        let mark = fill(place, appearance::tint(color, 0.28));
                        window.paint_quad(mark.corner_radii(px(3. * s)));
                    }
                }
            },
        )
        .absolute()
        .size_full();
        let hunks = code
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.kind == Kind::Hunk)
            .map(|(at, line)| {
                div()
                    .absolute()
                    .top(px(at as f32 * row))
                    .left(px(3.5 * s))
                    .text_size(px(11. * s))
                    .font_weight(crate::MEDIUM)
                    .child(line.text.clone())
            });
        let text = div()
            .id("context-code-x")
            .absolute()
            .top_0()
            .left(px(left))
            .right_0()
            .h_full()
            .flex()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .px(px(3.5 * s))
                    .whitespace_nowrap()
                    .font_family(mono)
                    .text_size(px(12. * s))
                    .line_height(px(row))
                    .child(marks)
                    .child(code.syntax.highlight(path, code.source.clone(), light, cx))
                    .children(hunks),
            );
        div()
            .id(SharedString::from(format!("context-code-{id}")))
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&code.scroll)
            .child(
                div()
                    .relative()
                    .h(px(code.lines.len() as f32 * row))
                    .children(lines)
                    .child(bars)
                    .child(text),
            )
    }
}
