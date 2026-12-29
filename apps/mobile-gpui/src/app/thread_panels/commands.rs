//! The commands a message can hold in place of text for the agent, and what they show above the
//! composer.
use super::*;
use crate::{
    app::usage_limit_cards::{Display, branding, web_link},
    usage::{Limits, Pace, Window as Quota, format_duration},
    usage_limits::{Native, limits_notice},
};
use gpui::{Bounds, fill, point, size};

type Thread = (Owner, String);

/// What a command leaves behind stays with its thread while others are open.
#[derive(Default)]
pub(super) struct State {
    feedback: HashMap<Thread, Vec<Submission>>,
    submitted: u64,
    pub(super) side_chats: side_chat::State,
}

struct Submission {
    id: u64,
    progress: Progress,
}

enum Progress {
    Uploading,
    Sent(String),
    Failed(String),
}

/// What the limits were asked for. They are out of date once any of it changes.
#[derive(PartialEq)]
struct Asked {
    instance: String,
    run: Option<String>,
    request: Option<String>,
}

pub(super) struct Shown {
    asked: Asked,
    now: i64,
    revealed: HashSet<String>,
}

fn usable(native: &Native) -> bool {
    native.enabled && native.installed && native.available && native.limits.is_some()
}

/// The reason in `/feedback reason`, or `None` when the text is not that command.
fn feedback_reason(text: &str) -> Option<Option<&str>> {
    const NAME: &str = "/feedback";
    let text = text.trim();
    let name = text.get(..NAME.len())?;
    let rest = &text[NAME.len()..];
    let ends = rest.is_empty() || rest.starts_with(char::is_whitespace);
    (name.eq_ignore_ascii_case(NAME) && ends)
        .then(|| Some(rest.trim()).filter(|reason| !reason.is_empty()))
}

/// One entry for each login of a driver, whose freshest usable report wins.
fn accounts<'a>(natives: &'a [Native], driver: &str) -> Vec<(&'a Native, &'a Limits)> {
    let mut found: Vec<(String, &Native, &Limits)> = Vec::new();
    for native in natives.iter().filter(|n| n.driver == driver && usable(n)) {
        let Some(limits) = &native.limits else {
            continue;
        };
        let email = native
            .email
            .as_deref()
            .map(|email| email.trim().to_lowercase());
        let login = email
            .filter(|email| !email.is_empty())
            .or_else(|| limits.fingerprint.clone())
            .unwrap_or_else(|| native.instance_id.clone());
        let rank = |limits: &Limits| (limits_notice(limits).is_none(), limits.checked_at);
        match found.iter_mut().find(|(known, ..)| *known == login) {
            Some(known) if rank(limits) > rank(known.2) => *known = (login, native, limits),
            Some(_) => {}
            None => found.push((login, native, limits)),
        }
    }
    found
        .into_iter()
        .map(|(_, native, limits)| (native, limits))
        .collect()
}

fn dismiss(id: SharedString, label: String, p: Palette) -> Stateful<Div> {
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex_none()
        .p(px(3.5))
        .child(crate::icons::feed("xmark", 14., p.muted))
}

fn bar(quota: &Quota, color: u32, now: i64, mode: Display, p: Palette) -> Div {
    let remaining = quota.remaining_percent();
    let color = match remaining {
        ..=10 => 0xfb2c36,
        11..=30 => 0xfe9a00,
        _ => color,
    };
    let filled = mode.percent(remaining) as f32 / 100.;
    let pace = quota
        .pace_remaining_percent(now)
        .map(|left| mode.percent(left));
    let track = gpui::canvas(
        |_, _, _| (),
        move |row, _, window, _| {
            let width = row.size.width;
            let round = px(2.625);
            let bar = Bounds::new(point(row.left(), row.top() + round), size(width, px(5.25)));
            window.paint_quad(fill(bar, rgb(p.subtle)).corner_radii(round));
            if filled > 0. {
                let part = Bounds::new(bar.origin, size(width * filled, bar.size.height));
                window.paint_quad(fill(part, rgb(color)).corner_radii(round));
            }
            if let Some(percent) = pace.filter(|_| width >= px(6.)) {
                let at = (width * (percent as f32 / 100.)).clamp(px(3.), width - px(3.));
                let at = row.left() + at;
                let gap = Bounds::new(point(at - px(3.), bar.top()), size(px(6.), px(5.25)));
                let tick = Bounds::new(
                    point(at - px(1.), row.top() + px(1.)),
                    size(px(1.75), row.size.height - px(2.)),
                );
                window.paint_quad(fill(gap, rgb(p.card)));
                window.paint_quad(fill(tick, rgb(p.text)).corner_radii(px(0.875)));
            }
        },
    );
    div().h(px(10.5)).w_full().child(track.size_full())
}

impl App {
    /// Handles the message as a command, if it is one this app knows.
    pub(in crate::app) fn run_command(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let text = self.input.read(cx).text();
        if !self.draft.attachments.is_empty() {
            return false;
        }
        let command = text.trim();
        if command.eq_ignore_ascii_case("/usage-limits") {
            let reported = self.limits_offered();
            if reported && self.show_usage_limits(window, cx) {
                self.clear_command(window, cx);
            }
            return reported;
        }
        if self.thread_driver() == Some("codex")
            && let Some(reason) = feedback_reason(&text)
        {
            self.send_feedback(reason.map(str::to_owned), window, cx);
            return true;
        }
        false
    }

    fn clear_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.clear(window, cx));
        cx.notify();
    }

    fn panel_limits(&self) -> &[Native] {
        let info = self.panel_env().and_then(|env| env.info.as_ref());
        info.map_or(&[], |info| &info.limits)
    }

    fn send_feedback(
        &mut self,
        reason: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.panel_target().filter(|_| self.panel_operates()) else {
            return;
        };
        if !self.panels.notices.started {
            let title = self
                .local("Start a {provider} thread first")
                .replace("{provider}", "Codex");
            let message = self.local("Send a message before you submit feedback.");
            self.alert_text(&title, &message, window, cx);
            return;
        }
        let mut payload = json!({"threadId": thread.1});
        if let Some(reason) = reason {
            payload["reason"] = json!(reason);
        }
        let rx = self.call_on(thread.0, Method::UploadFeedback, payload);
        let commands = &mut self.panels.commands;
        commands.submitted += 1;
        let id = commands.submitted;
        commands
            .feedback
            .entry(thread.clone())
            .or_default()
            .push(Submission {
                id,
                progress: Progress::Uploading,
            });
        self.clear_command(window, cx);
        cx.spawn(async move |this, cx| {
            let answer = match rx {
                Some(rx) => rx.recv().await.unwrap_or_else(|_| Err(Failure::default())),
                None => Err(Failure::default()),
            };
            let _ = this.update(cx, |app, cx| {
                let failed = app.local("An error occurred.");
                let progress = match &answer {
                    Ok(answer) => match answer["feedbackId"].as_str() {
                        Some(id) => Progress::Sent(id.to_owned()),
                        None => Progress::Failed(failed),
                    },
                    Err(error) => Progress::Failed(error.text().map_or(failed, str::to_owned)),
                };
                let submissions = app.panels.commands.feedback.get_mut(&thread);
                let mut submissions = submissions.into_iter().flatten();
                if let Some(submission) = submissions.find(|submission| submission.id == id) {
                    submission.progress = progress;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn asked_limits(&self) -> Asked {
        let approval = self.approvals().first().map(|approval| approval.id.clone());
        let question = || {
            let input = self.queue.state.as_ref()?.requests.inputs.first()?;
            Some(input.id.clone())
        };
        Asked {
            instance: self.panels.notices.row.provider.clone(),
            run: self.panels.notices.latest_run.clone(),
            request: approval.or_else(question),
        }
    }

    pub(in crate::app) fn drop_stale_limits(&mut self) {
        let shown = self.panels.shown_limits.as_ref();
        if shown.is_some_and(|shown| shown.asked != self.asked_limits()) {
            self.panels.shown_limits = None;
        }
    }

    pub(in crate::app) fn limits_offered(&self) -> bool {
        self.thread_driver().is_some_and(|driver| {
            self.panel_limits()
                .iter()
                .any(|native| native.driver == driver && usable(native))
        })
    }

    pub(in crate::app) fn hide_usage_limits(&mut self) {
        self.panels.shown_limits = None;
    }

    /// Shows what is left of the thread's provider, or says that it reports nothing.
    pub(in crate::app) fn show_usage_limits(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let driver = self.thread_driver().unwrap_or_default();
        if accounts(self.panel_limits(), driver).is_empty() {
            let title = self.local("Usage limits unavailable");
            let message = self.local("This provider does not currently report limits.");
            self.alert_text(&title, &message, window, cx);
            return false;
        }
        self.panels.shown_limits = Some(Shown {
            asked: self.asked_limits(),
            now: now_ms(),
            revealed: HashSet::new(),
        });
        cx.notify();
        true
    }

    pub(super) fn command_notices(&self, room: f32, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        let Some(thread) = self.panel_target() else {
            return Vec::new();
        };
        let submissions = self.panels.commands.feedback.get(&thread);
        let mut notices: Vec<_> = submissions
            .into_iter()
            .flatten()
            .map(|submission| self.feedback_notice(&thread, submission, cx))
            .collect();
        notices.extend(self.limits_panel(room, cx));
        notices
    }

    fn feedback_notice(
        &self,
        thread: &Thread,
        submission: &Submission,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let (title, note) = match &submission.progress {
            Progress::Uploading => (self.local("Sending feedback to OpenAI..."), None),
            Progress::Sent(id) => (
                self.local("Feedback sent to OpenAI"),
                Some(
                    self.local("Thread ID: {feedbackId}")
                        .replace("{feedbackId}", id),
                ),
            ),
            Progress::Failed(error) => (
                self.local("Could not send feedback to OpenAI"),
                Some(error.clone()),
            ),
        };
        let id = submission.id;
        let close = (!matches!(submission.progress, Progress::Uploading)).then(|| {
            let thread = thread.clone();
            dismiss(
                format!("dismiss-feedback-{id}").into(),
                self.local("Dismiss feedback notice"),
                p,
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                if let Some(submissions) = app.panels.commands.feedback.get_mut(&thread) {
                    submissions.retain(|submission| submission.id != id);
                }
                cx.notify();
            }))
        });
        let copy = match &submission.progress {
            Progress::Sent(sent) => {
                let sent = sent.clone();
                let name = format!("copy-feedback-{id}");
                Some(
                    pill(&name, self.local("Copy ID"), Tone::Text, true, p).on_click(cx.listener(
                        move |_, _, _, cx| {
                            cx.write_clipboard(
                                gpui::ClipboardKind::Standard,
                                gpui::ClipboardItem::new_string(sent.clone()),
                            );
                            crate::phone::selection_tick();
                        },
                    )),
                )
            }
            _ => None,
        };
        div()
            .id(SharedString::from(format!("feedback-{id}")))
            .debug_selector(move || format!("feedback-{id}"))
            .flex_none()
            .px(px(14.))
            .pb(px(10.5))
            .child(
                column(7.)
                    .p(px(14.))
                    .rounded(px(20.))
                    .bg(rgb(p.card))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.5))
                            .child(note_text(title, p.text).flex_1().min_w_0())
                            .children(close),
                    )
                    .children(note.map(|note| small(note, p.muted)))
                    .children(copy),
            )
    }

    fn limits_panel(&self, room: f32, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let shown = self.panels.shown_limits.as_ref()?;
        if self.asks_question() {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        let driver = self.thread_driver()?;
        let blocks = accounts(self.panel_limits(), driver)
            .into_iter()
            .enumerate()
            .map(|(index, account)| self.limits_account(index, account, shown, cx));
        Some(
            div()
                .id("usage-limits-panel")
                .debug_selector(|| "usage-limits-panel".into())
                .min_h(px(44.))
                .flex()
                .flex_col()
                .px(px(14.))
                .pb(px(10.5))
                .child(
                    div()
                        .id("usage-limits-accounts")
                        .min_h_0()
                        .max_h(px((room * 0.4).round().max(44.)))
                        .rounded(px(20.))
                        .bg(rgb(p.card))
                        .overflow_y_scroll()
                        .children(blocks),
                ),
        )
    }

    fn limits_account(
        &self,
        index: usize,
        (native, limits): (&Native, &Limits),
        shown: &Shown,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let (label, mark, color) = branding(&native.driver, &p);
        let color = native
            .accent_color
            .as_deref()
            .and_then(|hex| hex.trim().strip_prefix('#'))
            .filter(|hex| hex.len() == 6)
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .unwrap_or(color);
        let named = native.display_name.as_deref().map(str::trim);
        let name = named.filter(|name| !name.is_empty()).unwrap_or({
            if native.instance_id == native.driver {
                label
            } else {
                &native.instance_id
            }
        });
        let close = (index == 0).then(|| {
            dismiss(
                "dismiss-usage-limits".into(),
                self.local("Dismiss usage limits"),
                p,
            )
            .mr(px(-3.5))
            .on_click(cx.listener(|app, _, _, cx| {
                app.panels.shown_limits = None;
                cx.notify();
            }))
        });
        let header =
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(crate::icons::provider_sized(mark, p.light, 16.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_baseline()
                        .gap(px(7.))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(16.))
                                .line_height(px(23.))
                                .font_weight(crate::MEDIUM)
                                .text_color(rgb(p.text))
                                .child(label.to_owned()),
                        )
                        .children((name != label).then(|| self.limits_name(index, name, shown, cx)))
                        .children(native.plan.as_ref().map(|plan| {
                            note_text(format!("· {plan}"), p.muted).min_w_0().truncate()
                        })),
                )
                .children(close);
        let detail = match limits_notice(limits) {
            Some(notice) => note_text(self.local(&notice), p.muted),
            None => {
                let mut windows: Vec<_> = limits.windows.iter().collect();
                if native.driver != "cursor" {
                    windows.sort_by_key(|window| window.kind);
                }
                let rows = windows.into_iter();
                column(10.5).children(rows.map(|window| self.limits_row(window, color, shown.now)))
            }
        };
        let external = limits.external.as_ref().filter(|link| web_link(&link.url));
        let manage = external.map(|link| {
            let (id, url) = (format!("manage-usage-{index}"), link.url.clone());
            div()
                .id(id.clone())
                .debug_selector(|| id)
                .role(gpui::Role::Link)
                .min_h(px(38.5))
                .flex()
                .items_center()
                .child(note_text(self.local("Manage usage"), p.accent).font_weight(crate::MEDIUM))
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
        });
        column(10.5)
            .flex_none()
            .px(px(14.))
            .py(px(10.5))
            .when(index > 0, |d| {
                d.border_t_1().border_color(tint(p.line, 0.7))
            })
            .child(header)
            .child(detail)
            .children(manage)
    }

    /// The account's name next to its provider. An address stays covered until it is tapped.
    fn limits_name(
        &self,
        index: usize,
        name: &str,
        shown: &Shown,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let address = name.contains('@');
        let revealed = shown.revealed.contains(name);
        let text = if address && !revealed {
            "••••••@••••••"
        } else {
            name
        };
        let id = format!("usage-limits-name-{index}");
        let label = small(format!("· {text}"), p.tertiary)
            .min_w_0()
            .truncate()
            .id(id.clone());
        if !address {
            return label;
        }
        let name = name.to_owned();
        label
            .debug_selector(|| id)
            .role(gpui::Role::Button)
            .aria_label(self.local(if revealed {
                "Hide account label"
            } else {
                "Reveal account label"
            }))
            .on_click(cx.listener(move |app, _, _, cx| {
                if let Some(shown) = &mut app.panels.shown_limits
                    && !shown.revealed.remove(&name)
                {
                    shown.revealed.insert(name.clone());
                }
                cx.notify();
            }))
    }

    fn limits_row(&self, quota: &Quota, color: u32, now: i64) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let mode = self.usage_display();
        let pace = quota.pace(now).map(|pace| match pace {
            Pace::Ahead => self.local("ahead of pace"),
            Pace::On => self.local("on pace"),
            Pace::Under => self.local("under pace"),
        });
        let resets = quota.resets_at.map(|at| match at - now {
            ..=0 => self.local("resets now"),
            1..=59_999 => self.local("Resets momentarily"),
            left => self
                .local("resets in {duration}")
                .replace("{duration}", &format_duration(left)),
        });
        let below = (pace.is_some() || resets.is_some()).then(|| {
            div()
                .flex()
                .justify_between()
                .gap(px(10.5))
                .child(small(pace.unwrap_or_default(), p.tertiary))
                .child(
                    small(resets.unwrap_or_default(), p.tertiary)
                        .font_features(conversation::tabular()),
                )
        });
        column(3.5)
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(px(10.5))
                    .child(note_text(quota.label.clone(), p.text).min_w_0())
                    .child(
                        note_text(mode.summary(self, quota.remaining_percent()), p.text)
                            .flex_none()
                            .font_weight(crate::MEDIUM)
                            .font_features(conversation::tabular()),
                    ),
            )
            .child(bar(quota, color, now, mode, p))
            .children(below)
    }
}
