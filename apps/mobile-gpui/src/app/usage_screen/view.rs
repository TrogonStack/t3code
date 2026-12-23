use super::parts::{caption, centered, column, row, small, text};
use super::*;
use crate::app::conversation::{SPOKES, paint_spokes};
use gpui::{Pixels, canvas};

pub(in crate::app) const CHATGPT_USAGE: &str = "https://chatgpt.com/#settings/Usage";
const MALFORMED: &str = " malformed or inconsistent usage record";
const HEADER: Pixels = px(54.);
const DOCK: Pixels = px(80.);
/// How far the content stays down while a pull to refresh runs.
const HOLD: f32 = 60.;
const FADE: Duration = Duration::from_millis(150);

/// A value on its way to a target.
#[derive(Clone, Copy, Default)]
pub(in crate::app) struct Ease {
    from: f32,
    to: f32,
    start: Option<Instant>,
    length: Duration,
}

impl Ease {
    pub(in crate::app) fn still(value: f32) -> Self {
        Self {
            to: value,
            ..Self::default()
        }
    }

    pub(in crate::app) fn value(&self, now: Instant) -> f32 {
        let Some(start) = self.start else {
            return self.to;
        };
        let elapsed = now.saturating_duration_since(start).as_secs_f32();
        let t = (elapsed / self.length.as_secs_f32()).min(1.);
        self.from + (self.to - self.from) * (1. - (1. - t).powi(2))
    }

    pub(in crate::app) fn aim(&mut self, to: f32, delay: Duration, length: Duration, now: Instant) {
        if self.to != to {
            *self = Self {
                from: self.value(now),
                to,
                start: Some(now + delay),
                length,
            };
        }
    }

    pub(in crate::app) fn moving(&self, now: Instant) -> bool {
        self.start.is_some_and(|start| now < start + self.length)
    }
}

pub(super) struct Motion {
    shade: Ease,
    label: Ease,
    hold: Ease,
    fade: Ease,
    // What this frame shows, for the rows of the list.
    opacity: f32,
    dim: f32,
    label_opacity: f32,
    asking: bool,
    top: Pixels,
    bottom: Pixels,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            shade: Ease::still(1.),
            label: Ease::still(0.),
            hold: Ease::still(0.),
            fade: Ease::still(1.),
            opacity: 1.,
            dim: 1.,
            label_opacity: 0.,
            asking: false,
            top: HEADER,
            bottom: px(0.),
        }
    }
}

impl Motion {
    pub(super) fn switch_view(&mut self, now: Instant) {
        self.fade = Ease {
            from: 0.,
            to: 1.,
            start: Some(now),
            length: Duration::from_millis(160),
        };
    }

    fn settle(&mut self) {
        for ease in [
            &mut self.shade,
            &mut self.label,
            &mut self.hold,
            &mut self.fade,
        ] {
            ease.start = None;
        }
    }

    fn moving(&self, now: Instant) -> bool {
        [&self.shade, &self.label, &self.hold, &self.fade]
            .iter()
            .any(|ease| ease.moving(now))
    }
}

impl App {
    pub(in crate::app) fn usage_screen(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let safe = motion::safe_area(window, cx);
        let now = cx.background_executor().now();
        let totals = matches!(self.usage.content, Some(Content::Summary(..)));
        let dimmed = totals && self.usage_dimmed();
        let updating = totals && self.usage_updating_label().is_some();
        let asking = !self.usage_prompts().is_empty();
        let refreshing = self.usage.refreshing();
        let pull = self.usage.pull.map(f32::from);
        let at_top = self.usage.scroll.logical_scroll_top() == gpui::ListOffset::default();

        let motion = &mut self.usage.motion;
        let none = Duration::ZERO;
        let (dim, dim_delay) = if dimmed { (0.5, FADE) } else { (1., none) };
        motion.shade.aim(dim, dim_delay, FADE, now);
        if updating {
            motion.label.aim(1., FADE, FADE, now);
        } else {
            motion.label = Ease::still(0.);
        }
        match pull {
            Some(distance) => motion.hold = Ease::still((distance * 0.55).min(HOLD)),
            None => {
                let to = if refreshing { HOLD } else { 0. };
                motion.hold.aim(to, none, Duration::from_millis(200), now);
            }
        }
        if motion::reduce_motion(cx) {
            motion.settle();
        }
        if motion.moving(now) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        motion.opacity = motion.fade.value(now);
        motion.dim = motion.shade.value(now);
        motion.label_opacity = motion.label.value(now);
        motion.asking = asking;
        motion.top = safe.top + HEADER;
        motion.bottom = safe.bottom;
        let hold = motion.hold.value(now);
        let top = motion.top;

        let state = &self.usage;
        let count = state.scroll.item_count();
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(p.bg))
            .on_scroll(cx.listener(Self::pull_usage))
            .child(
                div()
                    .relative()
                    .top(px(hold))
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(
                        list(
                            state.scroll.clone(),
                            cx.processor(move |this, index, _, cx| {
                                this.usage_item(index, index + 1 == count, cx)
                                    .into_any_element()
                            }),
                        )
                        .w_full()
                        .min_h_0()
                        .flex_1(),
                    ),
            )
            .when(hold > 0. && at_top, |d| {
                d.child(
                    row()
                        .debug_selector(|| "usage-refresh".into())
                        .absolute()
                        .top(top)
                        .left_0()
                        .w_full()
                        .h(px(hold + 14.))
                        .overflow_hidden()
                        .items_end()
                        .justify_center()
                        .pb(px(28.))
                        .child(if refreshing {
                            self.spinner_fading(30., refresh_color(p.light), cx, refresh_fade)
                        } else {
                            pull_spokes(hold / (72. * 0.55), refresh_color(p.light))
                        }),
                )
            })
            .child(self.usage_header(safe.top, cx))
    }

    fn usage_header(&self, safe_top: Pixels, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let title = self.local("Usage");
        let offset = self.usage.scroll.logical_scroll_top();
        let covered = offset.item_ix > 0 || offset.offset_in_item > px(14.);
        let bar = div()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(safe_top + HEADER)
            .debug_selector(|| "usage-header".into());
        #[cfg(all(target_os = "ios", not(test)))]
        let native = self.shows_native_usage_header();
        #[cfg(not(all(target_os = "ios", not(test))))]
        let native = false;
        #[cfg(all(target_os = "ios", not(test)))]
        let bar = if native {
            bar.child(native_controls::usage_header(
                title.clone(),
                safe_top,
                p.light,
                covered,
            ))
        } else {
            bar
        };
        bar.when(!native, |d| {
            d.bg(rgb(p.bg)).when(covered, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .w_full()
                        .h(px(0.5))
                        .bg(rgb(p.line)),
                )
            })
        })
        .child(
            row()
                .mt(safe_top)
                .h(px(44.))
                .px(px(20.))
                .justify_between()
                .child(
                    text(if native { String::new() } else { title }, 17., 22.)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(p.text)),
                )
                .child(self.usage_filter_button(cx)),
        )
    }

    fn usage_item(&self, index: usize, last: bool, cx: &Context<Self>) -> Div {
        let motion = &self.usage.motion;
        let item = match (index.checked_sub(1), &self.usage.content) {
            (None, _) => self.usage_top(cx),
            (Some(_), _) if motion.asking => div(),
            (Some(row), Some(Content::Summary(report, by_tokens))) => {
                let models = &report.merged.models;
                let tokens = self.usage.metric == Metric::Tokens;
                let index = if tokens { by_tokens[row] } else { row };
                usage_cards::model_row(self, &models[index], tokens, row, models.len())
                    .opacity(motion.dim * motion.opacity)
            }
            (Some(row), Some(Content::Limits(cards))) => {
                let card = match &cards[row] {
                    LimitCard::Quota(source) => self.quota_card(source),
                    LimitCard::Provider(pool) => usage_limit_cards::card(self, pool, cx),
                    LimitCard::External(link) => self.external_usage_card(link, row),
                    LimitCard::Notices(lines) => self.limit_notices(lines),
                };
                div().pt(px(21.)).child(card).opacity(motion.opacity)
            }
            (Some(_), None) => div(),
        };
        div()
            .w_full()
            .px(px(17.6))
            .when(last, |d| d.pb(motion.bottom + DOCK))
            .child(item)
    }

    fn usage_top(&self, cx: &Context<Self>) -> Div {
        let state = &self.usage;
        let motion = &state.motion;
        let content = column()
            .pt(motion.top + px(14.))
            .gap(px(21.))
            .child(self.usage_metrics(cx));
        if let Some(card) = self.usage_access_card(cx) {
            return content.child(card);
        }
        let p = self.settings.prefs.appearance.palette();
        let fade = |d: Div| d.opacity(motion.opacity);
        if state.metric == Metric::Limits {
            return content.children(self.limits_message().map(|message| {
                fade(centered(message, &p).py(px(42.))).debug_selector(|| "limits-message".into())
            }));
        }
        content
            .child(fade(self.usage_windows(cx)))
            .children(self.chatgpt_usage().map(fade))
            .children(self.usage_totals_view(cx).into_iter().map(fade))
    }

    fn limits_message(&self) -> Option<String> {
        if self.environments.is_empty() {
            return Some(self.local("Connect an environment to see usage."));
        }
        if self.usage_environments().next().is_none() {
            return Some(self.local("Select an environment to see limits."));
        }
        let waiting = self.usage_environments().any(|env| {
            let unanswered = self
                .usage
                .reading(env.id)
                .is_none_or(|reading| reading.limits.is_none() && !reading.limits_failed);
            matches!(env.status, Status::Connecting | Status::Connected)
                && env.info.is_none()
                && unanswered
        });
        let empty = matches!(&self.usage.content, Some(Content::Limits(cards)) if cards.is_empty());
        (empty && !waiting).then(|| {
            self.local("No provider on the selected environments reports subscription limits.")
        })
    }

    fn usage_totals_view(&self, cx: &Context<Self>) -> Vec<Div> {
        let state = &self.usage;
        let p = self.settings.prefs.appearance.palette();
        let message = |label: &str| {
            vec![
                centered(self.local(label), &p)
                    .py(px(56.))
                    .debug_selector(|| "usage-message".into()),
            ]
        };
        if self.environments.is_empty() {
            return message("Connect an environment to see usage.");
        }
        if self.usage_environments().next().is_none() {
            return message("Select an environment to see usage.");
        }
        let (Some(Content::Summary(report, _)), Some(span)) = (&state.content, &state.span) else {
            if self.usage_scanning() {
                return message("Scanning provider transcripts…");
            }
            let several = self.usage_environments().count() > 1;
            let errors: Vec<_> = self
                .usage_environments()
                .filter_map(|env| {
                    let error = self.usage_error(env)?;
                    Some(if several {
                        format!("{}: {error}", thread_filters::name(env))
                    } else {
                        error
                    })
                })
                .collect();
            if errors.is_empty() {
                return message("Waiting for connection…");
            }
            return vec![
                column()
                    .debug_selector(|| "usage-message".into())
                    .py(px(56.))
                    .gap(px(7.))
                    .children(errors.into_iter().map(|error| centered(error, &p))),
            ];
        };
        let mut views = Vec::new();
        if !report.duplicates.is_empty() {
            views.push(small(
                self.local(
                    "Counted once across environments sharing a transcript directory: {sources}",
                )
                .replace("{sources}", &report.duplicates.join(", ")),
                p.muted,
            ));
        }
        if !report.messages.is_empty() {
            views.push(
                column()
                    .debug_selector(|| "usage-notices".into())
                    .gap(px(3.5))
                    .children(
                        report
                            .messages
                            .iter()
                            .map(|line| small(self.usage_message(line), p.muted)),
                    ),
            );
        }
        let updating = self.usage_updating_label().map(|label| {
            row()
                .debug_selector(|| "usage-updating".into())
                .absolute()
                .top(px(14.))
                .right(px(14.))
                .h(px(17.5))
                .max_w(gpui::relative(0.55))
                .gap(px(5.25))
                .opacity(state.motion.label_opacity)
                .child(self.spinner(20., p.sky(), cx))
                .child(small(label, p.sky()).min_w_0().truncate())
        });
        views.push(
            div()
                .relative()
                .child(div().opacity(state.motion.dim).child(usage_cards::cards(
                    self,
                    &report.merged,
                    state.metric,
                    span,
                    &state.zone,
                )))
                .children(updating),
        );
        views
    }

    /// The server words this one line in English with its count, so it is matched to translate it.
    fn usage_message(&self, line: &str) -> String {
        let counted = line.split_once(MALFORMED).and_then(|(head, _)| {
            let (prefix, count) = head.rsplit_once(' ').unwrap_or(("", head));
            Some((prefix, count.replace(',', "").parse().ok()?))
        });
        let Some((prefix, count)) = counted else {
            return self.local(line);
        };
        let text = self.local_count(
            "{count} malformed or inconsistent usage records were skipped; usage may be incomplete.",
            count,
        );
        if prefix.is_empty() {
            text
        } else {
            format!("{prefix} {text}")
        }
    }

    fn chatgpt_usage(&self) -> Option<Div> {
        let natives: Vec<_> = self
            .usage_environments()
            .flat_map(|env| self.usage.natives(env))
            .collect();
        let link = self
            .usage_links(&natives)
            .into_iter()
            .find(|link| link.url == CHATGPT_USAGE)?;
        let p = self.settings.prefs.appearance.palette();
        let manage = self.local("Manage usage");
        Some(
            column()
                .debug_selector(|| "usage-chatgpt".into())
                .gap(px(3.5))
                .child(
                    row()
                        .justify_between()
                        .gap(px(10.5))
                        .child(
                            row()
                                .gap(px(7.))
                                .child(crate::icons::provider_sized("codex", p.light, 16.))
                                .child(small(self.local("ChatGPT shared usage"), p.text)),
                        )
                        .child(
                            row()
                                .id("usage-chatgpt-manage")
                                .role(gpui::Role::Link)
                                .aria_label(manage.clone())
                                .min_h(px(38.5))
                                .active(|style| style.opacity(0.6))
                                .child(small(manage, p.accent).font_weight(crate::MEDIUM))
                                .on_click(|_, _, cx| cx.open_url(CHATGPT_USAGE)),
                        ),
                )
                .child(caption(
                    self.local("{accounts}. Open ChatGPT with the account you connected.")
                        .replace("{accounts}", &link.accounts.join(", ")),
                    p.muted,
                )),
        )
    }

    fn limit_notices(&self, lines: &[String]) -> Div {
        let p = self.settings.prefs.appearance.palette();
        div()
            .debug_selector(|| "limits-notices".into())
            .flex()
            .items_start()
            .gap(px(7.))
            .rounded(px(10.5))
            .border_1()
            .border_color(rgb(p.warning_border))
            .bg(rgb(p.warning_bg))
            .px(px(12.25))
            .py(px(10.5))
            .child(div().flex_none().pt(px(1.5)).child(crate::icons::symbol(
                "exclamationmark.triangle",
                16.,
                false,
                p.warning,
                include_bytes!("../../../../mobile-nitro/src/ui/icons/android/alert-triangle.svg"),
            )))
            .child(
                column().flex_1().gap(px(1.75)).children(
                    lines
                        .iter()
                        .map(|line| small(line.clone(), p.warning).font_weight(crate::MEDIUM)),
                ),
            )
    }

    fn segments(&self, height: f32) -> Div {
        let p = self.settings.prefs.appearance.palette();
        row()
            .relative()
            .h(px(44.))
            .my(px((height - 44.) / 2.))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px((44. - height) / 2.))
                    .w_full()
                    .h(px(height))
                    .rounded_full()
                    .bg(rgb(p.track_fill())),
            )
    }

    fn segment_tab(
        &self,
        id: &'static str,
        title: String,
        name: String,
        selected: bool,
        height: f32,
    ) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        row()
            .id(id)
            .debug_selector(move || id.into())
            .role(gpui::Role::Tab)
            .aria_label(name)
            .aria_selected(selected)
            .relative()
            .flex_1()
            .h_full()
            .px(px(2.))
            .child(
                row()
                    .w_full()
                    .h(px(height - 4.))
                    .justify_center()
                    .rounded_full()
                    .text_size(px(13.))
                    .line_height(px(17.))
                    .text_color(rgb(p.track_muted))
                    .when(selected, |d| {
                        d.bg(rgb(p.selected))
                            .text_color(rgb(p.selected_text))
                            .font_weight(crate::MEDIUM)
                    })
                    .child(title),
            )
    }

    fn usage_metrics(&self, cx: &Context<Self>) -> Div {
        self.segments(36.).children(
            [
                ("usage-cost-tab", Metric::Cost, "Cost"),
                ("usage-tokens-tab", Metric::Tokens, "Tokens"),
                ("usage-limits-tab", Metric::Limits, "Limits"),
            ]
            .map(|(id, metric, title)| {
                let title = self.local(title);
                self.segment_tab(id, title.clone(), title, self.usage.metric == metric, 36.)
                    .on_click(cx.listener(move |this, _, _, cx| this.show_usage_metric(metric, cx)))
            }),
        )
    }

    fn usage_windows(&self, cx: &Context<Self>) -> Div {
        self.segments(32.).children(
            [
                ("usage-days-1", 1, "24h", "Past 24 hours"),
                ("usage-days-7", 7, "7d", "Past 7 days"),
                ("usage-days-30", 30, "30d", "Past 30 days"),
                ("usage-days-90", 90, "90d", "Past 90 days"),
            ]
            .map(|(id, days, title, name)| {
                let selected = self.usage.days == days;
                self.segment_tab(id, self.local(title), self.local(name), selected, 32.)
                    .on_click(cx.listener(move |this, _, _, cx| this.show_usage_days(days, cx)))
            }),
        )
    }
}

// UIRefreshControl draws its spokes in the secondary label color.
pub(in crate::app) fn refresh_color(light: bool) -> u32 {
    if light { 0x3c3c43 } else { 0xebebf5 }
}

pub(in crate::app) fn refresh_fade(age: i64) -> f32 {
    0.36 - age as f32 * 0.035
}

pub(in crate::app) fn pull_spokes(progress: f32, color: u32) -> Div {
    let shown = (progress * SPOKES as f32) as i64;
    div().size(px(30.)).flex_none().child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                paint_spokes(bounds, color, window, |spoke| {
                    if spoke < shown { refresh_fade(0) } else { 0. }
                });
            },
        )
        .size_full(),
    )
}
