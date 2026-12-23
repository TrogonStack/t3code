use super::*;
use crate::app::queue_sheet::{SLIDE, ease, sheet_bar, sheet_button, stop_fling, touches};
use gpui::{
    Bounds, Div, FocusHandle, Pixels, Point, ScrollDelta, ScrollEvent, ScrollHandle, ScrollSource,
    Stateful, TouchPhase, canvas, fill, point, size,
};
use std::cell::Cell;

const HEADER: f32 = 73.3;
const BUTTON: f32 = 45.;
const PULL_TO_CLOSE: f32 = 100.;
const PULL_TO_REFRESH: f32 = 72.;

#[derive(Clone, PartialEq)]
pub(super) enum Page {
    Models,
    /// The choices of one option, by its id.
    Choice(String),
    Runtime,
}

/// Words the prompt gets when the picked model is saved, valid while it still reads as `source`.
pub(super) struct Prompt {
    pub(super) source: String,
    pub(super) text: String,
}

pub(in crate::app) struct Sheet {
    pub(super) target: Target,
    pub(super) page: Page,
    pub(super) search: Entity<TextInput>,
    pub(super) groups: Rc<Vec<Group>>,
    pub(super) stars: HashSet<(String, String)>,
    pub(super) lines: Rc<Vec<list::Line>>,
    /// Sections someone opened or closed, against how they start.
    pub(super) toggled: HashSet<String>,
    pub(super) favorites_only: bool,
    pub(super) legacy: bool,
    pub(super) manage_hidden: bool,
    pub(super) provider: Option<String>,
    pub(super) pending: Option<Model>,
    pub(super) prompt: Option<Prompt>,
    pub(super) refreshing: bool,
    pub(super) scroll: ScrollHandle,
    page_scroll: ScrollHandle,
    header: Rc<Cell<Bounds<Pixels>>>,
    /// What had the keyboard before the sheet covered it.
    focus: Option<FocusHandle>,
    slide: Option<(Instant, f32)>,
    closing: bool,
    pull: f32,
    touch: Option<Touch>,
}

struct Touch {
    from: Point<Pixels>,
    total: Point<Pixels>,
    claim: Option<Claim>,
}

#[derive(Clone, Copy, PartialEq)]
enum Claim {
    Close,
    Refresh,
    Scroll,
}

impl Sheet {
    fn hidden(&self, now: Instant) -> f32 {
        let target = if self.closing { 1. } else { 0. };
        match self.slide {
            Some((since, from)) => from + (target - from) * ease(since, now, SLIDE),
            None => target,
        }
    }

    fn slide(&mut self, closing: bool, now: Instant, height: f32) {
        let from = (self.hidden(now) + self.pull / height.max(1.)).min(1.);
        self.pull = 0.;
        self.closing = closing;
        self.slide = Some((now, from));
    }

    pub(super) fn filtered(&self) -> bool {
        self.favorites_only || self.provider.is_some() || self.legacy
    }
}

fn height(window: &Window, cx: &gpui::App) -> f32 {
    f32::from(window.viewport_size().height - motion::safe_area(window, cx).top)
}

impl App {
    pub(super) fn settings_sheet(
        &self,
        target: Target,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Sheet {
        let prompt = self.local("Find a model");
        let search = cx.new(|cx| TextInput::new(&prompt, "", cx).search());
        cx.subscribe(&search, |app, _, _: &Edited, cx| app.narrow(cx))
            .detach();
        let now = cx.background_executor().now();
        Sheet {
            target,
            page: Page::Models,
            search,
            groups: Default::default(),
            stars: Default::default(),
            lines: Default::default(),
            toggled: Default::default(),
            favorites_only: false,
            legacy: false,
            manage_hidden: false,
            provider: None,
            pending: None,
            prompt: None,
            refreshing: false,
            scroll: ScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            header: Default::default(),
            focus: window.focused(cx),
            slide: (!motion::reduce_motion(cx)).then_some((now, 1.)),
            closing: false,
            pull: 0.,
            touch: None,
        }
    }

    pub(super) fn close_thread_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let height = height(window, cx);
        self.popup = None;
        let Some(sheet) = &mut self.thread_settings.sheet else {
            return;
        };
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        if let Some(focus) = sheet.focus.take() {
            window.focus(&focus, cx);
        }
        if motion::reduce_motion(cx) {
            self.thread_settings.sheet = None;
        } else if !sheet.closing {
            sheet.slide(true, now, height);
        }
        cx.notify();
    }

    fn advance_thread_settings(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if let Some(sheet) = &mut self.thread_settings.sheet
            && let Some((since, _)) = sheet.slide
            && now.saturating_duration_since(since) >= SLIDE
        {
            sheet.slide = None;
            if sheet.closing {
                self.thread_settings.sheet = None;
            }
        }
        cx.notify();
    }

    fn settings_touch(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ScrollDelta::Pixels(delta) = event.delta else {
            return;
        };
        if event.source != ScrollSource::Touch || self.popup.is_some() {
            return;
        }
        let now = cx.background_executor().now();
        let height = height(window, cx);
        let Some(sheet) = &mut self.thread_settings.sheet else {
            return;
        };
        if event.touch_phase == TouchPhase::Started {
            sheet.touch = (!sheet.closing).then_some(Touch {
                from: event.position,
                total: delta,
                claim: None,
            });
            return;
        }
        let Some(touch) = &mut sheet.touch else {
            return;
        };
        touch.total += delta;
        let total = touch.total;
        if touch.claim.is_none() && total != Point::default() {
            let down = total.y > px(0.) && total.y.abs() >= total.x.abs();
            let at_top = down && sheet.scroll.offset().y >= px(0.);
            touch.claim = Some(if sheet.header.get().contains(&touch.from) {
                Claim::Close
            } else if at_top && sheet.page == Page::Models && !sheet.refreshing {
                Claim::Refresh
            } else {
                Claim::Scroll
            });
        }
        let claim = touch.claim;
        let ended = matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled);
        let released = event.touch_phase == TouchPhase::Ended;
        if ended {
            sheet.touch = None;
        }
        match claim {
            Some(Claim::Close) => {
                sheet.pull = f32::from(total.y).max(0.);
                if ended && released && sheet.pull > PULL_TO_CLOSE {
                    self.close_thread_settings(window, cx);
                } else if ended {
                    sheet.slide(false, now, height);
                }
            }
            Some(Claim::Refresh) => {
                if released && f32::from(total.y) >= PULL_TO_REFRESH {
                    self.refresh_models(cx);
                }
            }
            _ => {
                window.dismiss_virtual_keyboard();
                return;
            }
        }
        if ended {
            stop_fling(event.position, window, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// How far a pull to refresh holds the list down.
    fn refresh_gap(&self) -> f32 {
        let Some(sheet) = &self.thread_settings.sheet else {
            return 0.;
        };
        let pulled = sheet
            .touch
            .as_ref()
            .filter(|touch| touch.claim == Some(Claim::Refresh))
            .map_or(0., |touch| f32::from(touch.total.y).max(0.) / 2.);
        if sheet.refreshing {
            pulled.max(44.)
        } else {
            pulled
        }
    }

    pub(super) fn show_settings_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if let Some(sheet) = &mut self.thread_settings.sheet {
            sheet.page = page;
            sheet.page_scroll = ScrollHandle::new();
            cx.notify();
        }
    }

    pub(in crate::app) fn thread_settings_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let alert = self.settings_alert(cx);
        let sheet = self.settings_panel(window, cx);
        if alert.is_none() && sheet.is_none() {
            return None;
        }
        Some(div().absolute().inset_0().children(sheet).children(alert))
    }

    fn settings_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let host = self.settings_host()?;
        let now = cx.background_executor().now();
        let sheet = self.thread_settings.sheet.as_ref()?;
        if sheet.target != host.target {
            return None;
        }
        if sheet.slide.is_some() {
            cx.on_next_frame(window, Self::advance_thread_settings);
        }
        let height = height(window, cx);
        let hidden = (sheet.hidden(now) + sheet.pull / height.max(1.)).clamp(0., 1.);
        let (header, page) = (sheet.header.clone(), sheet.page.clone());
        let scroll = match page {
            Page::Models => sheet.scroll.clone(),
            _ => sheet.page_scroll.clone(),
        };
        let offset = scroll.clone();
        let p = self.settings.prefs.appearance.palette();
        let line = rgb(p.line);
        let dim = if p.light { 0.2 } else { 0.5 } * (1. - hidden);
        let title = match &page {
            Page::Models => "Thread settings",
            Page::Choice(_) => "Option",
            Page::Runtime => "Runtime",
        };
        let bar = sheet_bar(p, 1., self.local(title).into())
            .mt(px(1.))
            .h(px(HEADER))
            .child(
                canvas(
                    move |bounds, _, _| header.set(bounds),
                    move |bounds, (), window, _| {
                        if offset.offset().y < px(0.) {
                            let top = point(bounds.left(), bounds.bottom() - px(1.));
                            let edge = Bounds::new(top, size(bounds.size.width, px(1.)));
                            window.paint_quad(fill(edge, line));
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .children(self.settings_buttons(&page, cx));
        let gap = if page == Page::Models {
            self.refresh_gap()
        } else {
            0.
        };
        let body = match &page {
            Page::Models => self.models_page(&host, window, cx),
            Page::Choice(id) => self.choice_page(&host, id, cx),
            Page::Runtime => self.runtime_page(&host, cx),
        };
        let toolbar = (page == Page::Models)
            .then(|| self.settings_toolbar(window, cx))
            .flatten();
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .child(touches(cx, Self::settings_touch))
                .child(
                    div()
                        .id("settings-backdrop")
                        .debug_selector(|| "settings-backdrop".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Cancel thread settings"))
                        .absolute()
                        .inset_0()
                        .bg(gpui::black().opacity(dim))
                        .on_click(
                            cx.listener(|app, _, window, cx| app.close_thread_settings(window, cx)),
                        ),
                )
                .child(
                    div()
                        .debug_selector(|| "settings-sheet".into())
                        .absolute()
                        .left_0()
                        .w_full()
                        .bottom(px(-hidden * height))
                        .h(px(height))
                        .occlude()
                        .overflow_hidden()
                        .rounded_t(px(38.))
                        .bg(rgb(p.bg))
                        .text_color(rgb(p.text))
                        .flex()
                        .flex_col()
                        .child(bar)
                        .when(gap > 0., |panel| {
                            panel.child(
                                div()
                                    .flex_none()
                                    .h(px(gap))
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(self.spinner(20., p.muted, cx)),
                            )
                        })
                        .child(
                            div()
                                .id("settings-body")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .restrict_scroll_to_axis()
                                .track_scroll(&scroll)
                                .child(body),
                        )
                        .children(toolbar),
                ),
        )
    }

    fn settings_buttons(&self, page: &Page, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        let p = self.settings.prefs.appearance.palette();
        let top = px(42. - BUTTON / 2.);
        let side = px(19.3);
        if *page != Page::Models {
            return vec![
                round_button("settings-back", self.local("Back"), p)
                    .top(top)
                    .left(side)
                    .child(icons::feed("chevron.left", 20., p.text))
                    .on_click(
                        cx.listener(|app, _, _, cx| app.show_settings_page(Page::Models, cx)),
                    ),
            ];
        }
        let staged = self
            .thread_settings
            .sheet
            .as_ref()
            .is_some_and(|sheet| sheet.pending.is_some());
        let save = self.local(if staged { "Save" } else { "Done" });
        let (fill, mark) = if p.light {
            (0x262626, 0xffffff)
        } else {
            (0xf5f5f5, 0x111111)
        };
        vec![
            sheet_button(
                "settings-cancel",
                p,
                self.local("Cancel thread settings"),
                BUTTON,
            )
            .top(top)
            .left(side)
            .on_click(cx.listener(|app, _, window, cx| app.close_thread_settings(window, cx))),
            round_button("settings-save", save, p)
                .top(top)
                .right(side)
                .bg(rgb(fill))
                .border_color(rgb(fill))
                .child(icons::check(20., mark))
                .on_click(cx.listener(|app, _, window, cx| app.save_thread_settings(window, cx))),
        ]
    }

    fn save_thread_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.settings_host() else {
            return;
        };
        let Some(sheet) = &self.thread_settings.sheet else {
            return;
        };
        let Some(pick) = sheet.pending.clone() else {
            self.close_thread_settings(window, cx);
            return;
        };
        let offered = sheet
            .groups
            .iter()
            .flat_map(|group| &group.entries)
            .any(|entry| entry.pick.same(&pick) && !entry.unavailable && !entry.hidden);
        if !offered {
            self.thread_settings.alert = Some(Alert {
                title: self.local("Model unavailable"),
                message: self
                    .local("Set up this provider on web or desktop, or select another model."),
            });
            cx.notify();
            return;
        }
        let modes = self.runtime_choices(&host, Some(&pick));
        let runtime = compatible(&modes, &host.runtime);
        let prompt = self.staged_prompt(cx).map(str::to_owned);
        crate::phone::selection_tick();
        self.close_thread_settings(window, cx);
        self.apply_model(pick, cx);
        if let Some(prompt) = prompt {
            self.write_prompt(&prompt, window, cx);
        }
        if runtime != host.runtime {
            self.apply_runtime(&runtime, cx);
        }
    }

    pub(super) fn composer_field(&self) -> Entity<TextInput> {
        match &self.queue.edit {
            Some(draft) => draft.field.clone(),
            None => self.input.clone(),
        }
    }

    pub(super) fn write_prompt(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer_field()
            .update(cx, |field, cx| field.set_text(text, window, cx));
    }

    /// The rewritten prompt that waits for Save, unless the prompt changed since.
    pub(super) fn staged_prompt(&self, cx: &gpui::App) -> Option<&str> {
        let sheet = self.thread_settings.sheet.as_ref()?;
        let prompt = sheet.prompt.as_ref()?;
        (prompt.source == self.composer_field().read(cx).text()).then_some(prompt.text.as_str())
    }

    fn settings_alert(&self, cx: &Context<Self>) -> Option<Div> {
        let alert = self.thread_settings.alert.as_ref()?;
        let p = self.settings.prefs.appearance.palette();
        let (card, accent) = if p.light {
            (0xf2f2f2, 0x007aff)
        } else {
            (0x252527, 0x0a84ff)
        };
        let line = if p.light { 0xd0d0d2 } else { 0x3d3d40 };
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(gpui::black().opacity(if p.light { 0.2 } else { 0.48 }))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .debug_selector(|| "settings-alert".into())
                        .w(px(270.))
                        .rounded(px(14.))
                        .overflow_hidden()
                        .bg(rgb(card))
                        .text_color(rgb(p.text))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .px(px(16.))
                                .pt(px(19.))
                                .pb(px(17.))
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .text_center()
                                .child(
                                    div()
                                        .text_size(px(17.))
                                        .line_height(px(22.))
                                        .font_weight(crate::HEAVY)
                                        .child(alert.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .line_height(px(18.))
                                        .child(alert.message.clone()),
                                ),
                        )
                        .child(
                            div()
                                .id("settings-alert-ok")
                                .debug_selector(|| "settings-alert-ok".into())
                                .role(gpui::Role::Button)
                                .aria_label(self.local("OK"))
                                .h(px(44.))
                                .border_t_1()
                                .border_color(rgb(line))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(17.))
                                .font_weight(crate::HEAVY)
                                .text_color(rgb(accent))
                                .child(self.local("OK"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.thread_settings.alert = None;
                                    cx.notify();
                                })),
                        ),
                ),
        )
    }
}

pub(in crate::app) fn round_button(
    id: &'static str,
    label: String,
    p: appearance::Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .absolute()
        .size(px(BUTTON))
        .rounded_full()
        .bg(rgb(if p.light { 0xffffff } else { 0x2a2a2a }))
        .border_1()
        .border_color(rgb(if p.light { 0xe4e4e7 } else { 0x3c3c3d }))
        .flex()
        .items_center()
        .justify_center()
}
