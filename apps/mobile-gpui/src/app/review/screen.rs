//! The page: its header, the bands above the changes, and what stands in their place.
use super::gestures::WAIT;
use super::patch::Parsed;
use super::*;
use crate::app::conversation::{HEADER, under_header};
use crate::app::header_actions::{Capsule, Slot};
use crate::app::queue_sheet::touches;
use crate::icons;
use gpui::{AnyElement, Div, Stateful, list};

const BAR: f32 = 42.;
const MOST_RAW: usize = 100_000;

/// Why the page can not ask for a comparison.
pub(in crate::app) struct Offline {
    title: String,
    detail: String,
    connecting: bool,
}

pub(super) enum Tone {
    Secondary,
    Contrast,
}

fn text(size: f32, line: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(line))
        .text_color(rgb(color))
}

fn band(p: appearance::Palette) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .px(px(14.))
        .py(px(10.5))
        .border_b_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.card))
}

fn status(title: String, detail: String, p: appearance::Palette) -> Div {
    band(p)
        .py(px(17.5))
        .child(
            text(14., 19., p.text)
                .font_weight(FontWeight::BOLD)
                .child(title),
        )
        .child(text(13., 19.5, p.muted).child(detail))
}

fn button(id: &'static str, label: String, tone: Tone, p: appearance::Palette) -> Stateful<Div> {
    let (fill, ink) = match (tone, p.light) {
        (Tone::Contrast, _) => (p.text, p.bg),
        (Tone::Secondary, true) => (0xfafafa, 0x27272a),
        (Tone::Secondary, false) => (0x111111, 0xf5f5f5),
    };
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .min_h(px(44.))
        .px(px(21.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(rgb(fill))
        .text_size(px(16.))
        .line_height(px(23.))
        .text_color(rgb(ink))
        .font_weight(FontWeight::MEDIUM)
        .active(|d| d.opacity(0.7))
        .child(label)
}

impl App {
    pub(super) fn review_is_on_top(&self) -> bool {
        self.face() == Screen::Review
            && !self.covers_thread()
            && self.popup.is_none()
            && self.transition.is_none()
    }

    /// Whether a band stands above the changes and pushes them under the header.
    pub(super) fn has_review_banner(&self) -> bool {
        let slot = self.review_slot();
        let cut = |slot: &load::Slot| {
            matches!(
                slot.shown,
                Parsed::Files {
                    notice: Some(_),
                    ..
                }
            )
        };
        slot.is_some_and(|slot| slot.error.is_some() || cut(slot))
            || !self.review_unlisted().is_empty()
    }

    fn review_offline(&self) -> Option<Offline> {
        let (owner, _) = self.reviewed_thread()?;
        let env = self.environments.iter().find(|env| env.id == owner)?;
        if self.review_slot().is_some_and(|slot| slot.source.is_some()) {
            return None;
        }
        self.offline(
            env,
            "The review will load as soon as the environment is ready.",
            "Reconnect the environment to load the review.",
        )
    }

    /// Why a page of the thread cannot load now: `waits` while it connects, `lost` after that.
    pub(in crate::app) fn offline(
        &self,
        env: &Environment,
        waits: &str,
        lost: &str,
    ) -> Option<Offline> {
        let known = !env.rows.is_empty();
        let (title, detail) = match &env.status {
            Status::Connected => return None,
            Status::Connecting if known => ("Reconnecting to {environment}...", waits),
            Status::Connecting => ("Connecting to {environment}...", waits),
            Status::Failed(error) if !error.is_empty() => {
                ("{environment} is unavailable", error.as_str())
            }
            Status::Failed(_) => ("{environment} is unavailable", lost),
            Status::Idle => ("{environment} is disconnected", lost),
        };
        Some(Offline {
            title: self
                .local(title)
                .replace("{environment}", &draft::machine_name(env)),
            detail: self.local(detail),
            connecting: matches!(env.status, Status::Connecting),
        })
    }

    pub(in crate::app) fn offline_view(&self, offline: Offline, cx: &Context<Self>) -> Div {
        let p = self.review_look().p;
        let sign = if offline.connecting {
            self.spinner(20., p.muted, cx)
        } else {
            icons::feed("bolt.horizontal.circle", 24., p.muted)
        };
        div()
            .debug_selector(|| "thread-offline".into())
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(28.))
            .child(
                div()
                    .max_w(px(320.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.5))
                    .text_center()
                    .child(sign)
                    .child(
                        text(18., 23., p.text)
                            .font_weight(FontWeight::BOLD)
                            .child(offline.title),
                    )
                    .child(text(14., 19., p.muted).child(offline.detail))
                    .child(
                        button("thread-retry", self.local("Retry now"), Tone::Secondary, p)
                            .mt(px(3.5))
                            .on_click(cx.listener(|app, _, _, cx| app.reconnect_thread(cx))),
                    ),
            )
    }

    /// What the user has to know before the changes, in the order of importance.
    fn review_bands(&self) -> Vec<Div> {
        let p = self.review_look().p;
        let Some(slot) = self.review_slot() else {
            return vec![];
        };
        let mut bands = vec![];
        if let Some(error) = &slot.error {
            bands.push(
                band(p)
                    .debug_selector(|| "review-error".into())
                    .child(
                        text(14., 19., p.text)
                            .font_weight(FontWeight::BOLD)
                            .child(self.local("Review unavailable")),
                    )
                    .child(text(13., 19.5, p.muted).child(self.local(error))),
            );
        }
        if let Parsed::Files {
            notice: Some(notice),
            ..
        } = &slot.shown
        {
            bands.push(
                band(p)
                    .debug_selector(|| "review-partial".into())
                    .bg(rgb(p.warning_bg))
                    .border_color(rgb(p.warning_border))
                    .child(
                        text(13., 17., p.warning)
                            .font_weight(FontWeight::BOLD)
                            .child(self.local("Partial diff").to_uppercase()),
                    )
                    .child(text(13., 17., p.warning).child(self.local(notice))),
            );
        }
        let unlisted = self.review_unlisted();
        if !unlisted.is_empty() {
            let note = self
                .local("This turn's changes in {names} cannot be listed.")
                .replace("{names}", &unlisted.join(", "));
            bands.push(
                band(p)
                    .debug_selector(|| "review-unlisted".into())
                    .child(text(13., 17., p.muted).child(note)),
            );
        }
        bands
    }

    /// What the page shows when it has no changes to list.
    fn review_instead(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let look = self.review_look();
        let p = look.p;
        let waits = self
            .thread_detail()
            .is_none_or(|detail| !detail.loaded && detail.turns.is_empty());
        let loading = || {
            band(p)
                .debug_selector(|| "review-loading".into())
                .items_center()
                .gap(px(10.5))
                .py(px(21.))
                .child(self.spinner(20., p.muted, cx))
                .child(text(13., 17., p.muted).child(self.local(sections::LOADING)))
                .into_any_element()
        };
        let Some(key) = self.review_key() else {
            if waits {
                return Some(loading());
            }
            return Some(
                status(
                    self.local("No review diffs"),
                    self.local(
                        "This thread has no ready turn diffs and the worktree diff is empty.",
                    ),
                    p,
                )
                .debug_selector(|| "review-none".into())
                .into_any_element(),
            );
        };
        let Some(slot) = self.review_slot() else {
            return Some(loading());
        };
        if slot.source.is_none() {
            return slot.error.is_none().then(loading);
        }
        match &slot.shown {
            Parsed::Files { .. } => (self.review.view.hidden > 0).then(|| {
                div()
                    .debug_selector(|| "review-only-tests".into())
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .p(px(28.))
                    .child(
                        text(21., 28., p.text)
                            .font_weight(FontWeight::BOLD)
                            .child(self.local("Only test files changed")),
                    )
                    .child(
                        text(16., 23., p.muted)
                            .mt(px(7.))
                            .child(self.local("Test files are hidden from this review.")),
                    )
                    .child(
                        button(
                            "review-show-tests",
                            self.local("Show test files"),
                            Tone::Contrast,
                            p,
                        )
                        .mt(px(17.5))
                        .on_click(cx.listener(|app, _, _, cx| app.toggle_review_tests(cx))),
                    )
                    .into_any_element()
            }),
            Parsed::Empty => {
                let detail = self.review_section_detail(key);
                Some(
                    status(
                        self.local("No changes"),
                        detail.unwrap_or_else(|| self.local("This diff is empty.")),
                        p,
                    )
                    .debug_selector(|| "review-empty".into())
                    .into_any_element(),
                )
            }
            Parsed::Raw { text: raw, reason } => {
                let cut = raw.floor_char_boundary(MOST_RAW.min(raw.len()));
                Some(
                    band(p)
                        .debug_selector(|| "review-raw".into())
                        .gap(px(10.5))
                        .py(px(14.))
                        .child(text(13., 17., p.muted).child(self.local(reason)))
                        .child(
                            div().id("review-raw-text").overflow_x_scroll().child(
                                text(13., 21., p.text)
                                    .font_family(look.mono)
                                    .whitespace_nowrap()
                                    .child(raw[..cut].to_owned()),
                            ),
                        )
                        .into_any_element(),
                )
            }
        }
    }

    fn review_subtitle(&self) -> String {
        let view = &self.review.view;
        let mut parts = vec![];
        parts.extend(self.review_group().map(|group| group.name));
        if let Some((added, deleted)) = view.totals {
            parts.push(format!("+{}", self.local_number(added)));
            parts.push(format!("−{}", self.local_number(deleted)));
        }
        if view.pending > 0 {
            parts.push(self.local_count("{count} comments", view.pending as i64));
        }
        parts.join(" · ")
    }

    fn review_capsule(&self, offline: bool, glass: bool, cx: &Context<Self>) -> Option<Capsule> {
        let mut slots = vec![];
        let cached = |slot: &load::Slot| slot.source.is_some();
        if !offline || self.review.slots.values().any(cached) {
            slots.push(Slot::Diff);
        }
        if self.shows_git_controls() {
            slots.push(Slot::Git);
        }
        self.capsule(slots, glass, cx)
    }

    fn review_selection_bar(&self, below: f32, cx: &Context<Self>) -> Option<Div> {
        let title = self.selection_title()?;
        let p = self.review_look().p;
        let target = self.selected_target();
        let sign = match target {
            Some(_) => "text.bubble",
            None => "line.3.horizontal.decrease.circle",
        };
        let pill = |id: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .h(px(BAR))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rgb(p.accent))
        };
        Some(
            div()
                .absolute()
                .left(px(18.))
                .right(px(18.))
                .bottom(px(below.max(10.) + 18.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    pill("review-comment")
                        .occlude()
                        .flex_1()
                        .min_w_0()
                        .gap(px(7.))
                        .px(px(17.5))
                        .child(icons::feed(sign, 16., p.on_primary))
                        .child(
                            text(16., 23., p.on_primary)
                                .truncate()
                                .font_weight(FontWeight::BOLD)
                                .child(title),
                        )
                        .when_some(target, |d, target| {
                            d.role(gpui::Role::Button)
                                .active(|d| d.opacity(0.8))
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.open_comment(target.clone(), window, cx)
                                }))
                        }),
                )
                .child(
                    pill("review-clear")
                        .occlude()
                        .w(px(BAR))
                        .flex_none()
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Clear selection"))
                        .active(|d| d.opacity(0.8))
                        .child(icons::feed("xmark", 16., p.on_primary))
                        .on_click(cx.listener(|app, _, _, cx| app.clear_review_selection(cx))),
                ),
        )
    }

    fn review_changes(&self, pull: f32, cx: &mut Context<Self>) -> Div {
        let p = self.review_look().p;
        let view = &self.review.view;
        let head = self.held_review_head(cx);
        let row = cx.processor(|app: &mut Self, index, _, cx| app.review_row(index, cx));
        div()
            .debug_selector(|| "review-changes".into())
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(p.code_bg))
            .child(
                div()
                    .absolute()
                    .top(px(pull))
                    .left_0()
                    .size_full()
                    .child(list(view.list.clone(), row).size_full()),
            )
            .when(pull > 0., |d| {
                d.child(self.review_pull(view.inset, pull, cx))
            })
            .children(head.filter(|_| pull <= 0.))
    }

    fn review_pull(&self, inset: f32, pull: f32, cx: &Context<Self>) -> Div {
        div()
            .absolute()
            .top(px(inset + (pull - 20.) / 2.))
            .left_0()
            .w_full()
            .flex()
            .justify_center()
            .opacity((pull / WAIT).clamp(0., 1.))
            .child(self.spinner(20., self.review_look().p.muted, cx))
    }

    pub(in crate::app) fn review_screen(
        &mut self,
        glass: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let safe = motion::safe_area(window, cx);
        let bar = safe.top + px(HEADER);
        let (top, below) = (f32::from(bar), f32::from(safe.bottom));
        let offline = self.review_offline();
        let listed = !self.review.view.blocks.is_empty();
        let bands = self.review_bands();
        let inset = if bands.is_empty() { top } else { 0. };
        let view = &mut self.review.view;
        if (view.inset, view.below) != (inset, below + 8.) {
            (view.inset, view.below) = (inset, below + 8.);
            view.list.remeasure();
        }
        self.watch_review(window, cx);
        let pull = self.advance_pull(window, cx);
        let capsule = self.review_capsule(offline.is_some(), glass, cx);
        let p = self.review_look().p;
        let view = &self.review.view;
        let covered = offline.is_none()
            && if listed {
                bands.is_empty() && under_header(&view.list, 0.)
            } else {
                view.fallback.offset().y < px(0.)
            };
        let content = if let Some(offline) = offline {
            div()
                .size_full()
                .pt(bar)
                .child(self.offline_view(offline, cx))
                .into_any_element()
        } else if listed && bands.is_empty() {
            self.review_changes(pull, cx).into_any_element()
        } else if listed {
            div()
                .size_full()
                .pt(bar)
                .flex()
                .flex_col()
                .children(bands)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(self.review_changes(pull, cx)),
                )
                .into_any_element()
        } else {
            let instead = self.review_instead(cx);
            div()
                .relative()
                .size_full()
                .child(
                    div()
                        .id("review-fallback")
                        .track_scroll(&self.review.view.fallback)
                        .absolute()
                        .top(px(pull))
                        .left_0()
                        .size_full()
                        .overflow_y_scroll()
                        .pt(bar)
                        .pb(px(below + 8.))
                        .children(bands)
                        .children(instead),
                )
                .when(pull > 0., |d| d.child(self.review_pull(top, pull, cx)))
                .into_any_element()
        };
        let title = match self.review_key() {
            Some(key) => self.review_section_title(key),
            None => self.local("Review changes"),
        };
        let selection = self.review_selection_bar(below, cx);
        div()
            .debug_selector(|| "review".into())
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(p.bg))
            .child(touches(cx, Self::review_touch))
            .child(content)
            .child(self.bar(
                ("Back to chat", title),
                (self.review_subtitle(), false),
                (bar, covered),
                capsule,
                glass,
                cx,
            ))
            .children(selection)
    }
}
