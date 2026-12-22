use super::appearance::Palette;
use super::usage_screen::parts::{
    GAP, caption, card as panel, column, provider_color, row, small, text,
};
use super::*;
use crate::provider_limits::quotas;
use crate::usage::format_duration;
use crate::usage_data::Provider;
use crate::usage_limits::{self as limits, Member, Pool, PoolWindow};
use gpui::{Bounds, Div, canvas, fill, pattern_slash, point, size};

#[derive(Clone, Copy)]
pub(super) enum Display {
    Left,
    Used,
}

impl Display {
    pub(super) fn percent(self, remaining: i64) -> i64 {
        match self {
            Self::Left => remaining,
            Self::Used => 100 - remaining,
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Used => "used",
        }
    }

    pub(super) fn summary(self, app: &App, remaining: i64) -> String {
        match self {
            Self::Left => app
                .local("{remaining}% left")
                .replace("{remaining}", &remaining.to_string()),
            Self::Used => app
                .local("{used}% used")
                .replace("{used}", &self.percent(remaining).to_string()),
        }
    }
}

pub(super) fn web_link(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

impl App {
    pub(super) fn usage_display(&self) -> Display {
        if self.settings.prefs.usage_limits_show_used {
            Display::Used
        } else {
            Display::Left
        }
    }

    pub(super) fn quota_card(&self, source: &quotas::Source) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let mode = self.usage_display();
        let now = now_ms();
        panel(&p)
            .gap(px(GAP))
            .p(px(14.))
            .debug_selector(|| "usage-quota-card".into())
            .child(text(source.label.clone(), 16., 23.).font_weight(crate::MEDIUM))
            .children(source.accounts.iter().map(|account| {
                column()
                    .gap(px(3.5))
                    .child(text(account.label.clone(), 14., 19.).font_weight(crate::MEDIUM))
                    .children(account.windows.iter().map(|window| {
                        let mut value = mode.summary(self, window.remaining_percent());
                        if let Some(at) = window.resets_at {
                            value.push_str(" · ");
                            value.push_str(&reset_duration(self, at, now));
                        }
                        row()
                            .gap(px(GAP))
                            .items_start()
                            .child(small(window.label.clone(), p.muted).flex_1())
                            .child(
                                small(value, p.muted)
                                    .text_right()
                                    .max_w(gpui::relative(0.65)),
                            )
                    }))
            }))
    }

    pub(super) fn external_usage_card(&self, link: &limits::Link, index: usize) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let url = link.url.clone();
        let title = self.local("Manage usage");
        column()
            .w_full()
            .flex_none()
            .gap(px(GAP))
            .p(px(14.))
            .rounded(px(10.5))
            .border_1()
            .border_color(rgb(p.divider))
            .text_color(rgb(p.text))
            .child(text(link.label.clone(), 16., 23.).font_weight(crate::MEDIUM))
            .child(text(link.accounts.join(", "), 13., 17.).text_color(rgb(p.muted)))
            .children(link.message.clone().map(|text| small(text, p.muted)))
            .child(
                row()
                    .id(("usage-manage", index))
                    .min_h(px(38.5))
                    .debug_selector(|| "usage-manage".into())
                    .role(gpui::Role::Link)
                    .aria_label(format!("{title}, {}", link.label))
                    .active(|s| s.opacity(0.6))
                    .child(small(title, p.accent).font_weight(crate::MEDIUM))
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            )
    }
}

pub(super) fn branding<'a>(driver: &'a str, p: &Palette) -> (&'a str, &'a str, u32) {
    let provider = Provider::ORDER
        .into_iter()
        .find(|p| p.driver_kind() == driver || p.wire() == driver);
    let name = match provider {
        Some(Provider::Claude) => "Claude",
        Some(Provider::Cursor) => "Grok Build",
        Some(Provider::Grok) | None => driver,
        Some(provider) => provider.label(),
    };
    // Mobile's provider registry uses the fallback mark for legacy grok.
    // Keep its raw label and separate tint from the cursor (Grok Build) driver.
    let mark = match provider {
        Some(Provider::Grok) => "codex",
        Some(provider) => provider.driver_kind(),
        None => driver,
    };
    let color = provider_color(provider.unwrap_or(Provider::Codex), p);
    (name, mark, color)
}

pub(super) fn card(app: &App, pool: &Pool, cx: &Context<App>) -> Div {
    let now = now_ms();
    let p = app.settings.prefs.appearance.palette();
    let (name, mark, color) = branding(&pool.driver, &p);
    let mut windows = pool.display_windows();
    let hide_total = pool.driver == "cursor" && duplicate_total(&windows);
    if hide_total {
        windows.retain(|window| window.id != "totalPercentUsed");
    }
    let selector = format!("usage-limit-pool-{}", pool.driver);
    column()
        .debug_selector(move || selector)
        .text_color(rgb(p.text))
        .w_full()
        .flex_none()
        .gap(px(GAP))
        .child(
            row()
                .px(px(3.5))
                .gap(px(7.))
                .child(crate::icons::provider(mark, p.light))
                .child(text(name.to_owned(), 16., 23.).font_weight(crate::MEDIUM)),
        )
        .children(windows.iter().map(|window| {
            let single_total = hide_total
                || (pool.driver == "cursor"
                    && windows.len() == 1
                    && window.id == "totalPercentUsed");
            window_card(app, pool, window, (name, color), now, single_total, cx)
        }))
}

fn duplicate_total(windows: &[&PoolWindow]) -> bool {
    let [total, auto] = windows else { return false };
    total.id == "totalPercentUsed"
        && auto.id == "autoPercentUsed"
        && total.members.len() == auto.members.len()
        && total.members.iter().zip(&auto.members).all(|(a, b)| {
            a.account == b.account
                && a.window.used_percent == b.window.used_percent
                && a.window.resets_at == b.window.resets_at
        })
}

fn reset_duration(app: &App, at: i64, now: i64) -> String {
    match at - now {
        ..=0 => app.local("resets now"),
        1..=59_999 => app.local("Resets momentarily"),
        delta => format_duration(delta),
    }
}

fn reset_info(app: &App, resets_at: Option<i64>, credits: i64, now: i64) -> Div {
    let p = app.settings.prefs.appearance.palette();
    row()
        .flex_none()
        .gap(px(3.5))
        .when_some(resets_at, |d, at| {
            let duration = reset_duration(app, at, now);
            d.child(crate::icons::refresh(12., p.muted))
                .child(caption(duration, p.muted))
        })
        .when(credits > 0, |d| {
            d.when(resets_at.is_some(), |d| d.child(caption("·", p.tertiary)))
                .child(crate::icons::symbol(
                    "ticket",
                    13.,
                    false,
                    p.text,
                    include_bytes!("../../../mobile-nitro/src/ui/icons/android/ticket.svg"),
                ))
                .child(text(credits.to_string(), 13., 17.).font_weight(crate::MEDIUM))
        })
}

fn window_card(
    app: &App,
    pool: &Pool,
    window: &PoolWindow,
    (provider, color): (&str, u32),
    now: i64,
    single_total: bool,
    cx: &Context<App>,
) -> Div {
    let p = app.settings.prefs.appearance.palette();
    let mode = app.usage_display();
    let suffix = app.local(mode.suffix());
    let details = if pool.driver == "cursor" && !single_total {
        limits::cursor_window_details(&window.id)
    } else {
        None
    };
    let label = details.map_or(window.label.as_str(), |(title, _)| title);
    let percent = mode.percent(window.remaining_percent.clamp(0, 100));
    let next = window
        .resets
        .iter()
        .find(|reset| reset.at > now && reset.restores_percent > 0);
    let mut bar = row().gap(px(11. / 3.)).h(px(24.5)).flex_none();
    let mut legend = column().flex_none();
    for (index, slot) in window.columns.iter().enumerate() {
        let Some(slot) = slot else {
            bar = bar.child(div().flex_1().min_w_0());
            continue;
        };
        let member = &window.members[*slot];
        let account = &pool.accounts[member.account];
        let accent = account
            .accent_color
            .as_deref()
            .and_then(|hex| hex.trim().strip_prefix('#'))
            .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .unwrap_or(color);
        let number = (index + 1).to_string();
        let displayed = mode.percent(member.window.remaining_percent());
        let name = account
            .display_name
            .clone()
            .or_else(|| account.email.as_deref().map(limits::account_initials))
            .unwrap_or_else(|| provider.to_owned());
        let described = segment_label(
            app,
            index + 1,
            &format!("{name}, {}", window.label),
            displayed,
            member.window.pace_remaining_percent(now),
        );
        let selection = std::rc::Rc::new(usage_screen::Selection::new(account, window));
        let target = |element: Div, part: &'static str| {
            let id = format!(
                "usage-account-{part}-{}-{}-{}-{index}",
                pool.driver,
                window.kind.wire(),
                window.id
            );
            let selection = selection.clone();
            element
                .id(id.clone())
                .debug_selector(move || id)
                .role(gpui::Role::Button)
                .aria_label(described.clone())
                .aria_description(app.local("Show account details"))
                .active(|style| style.opacity(0.6))
                .on_click(
                    cx.listener(move |app, _, _, cx| app.open_usage_account(selection.clone(), cx)),
                )
        };
        bar = bar.child(target(
            segment(member, &number, accent, now, mode, p),
            "segment",
        ));
        let credits = account
            .limits
            .reset_credits
            .as_ref()
            .map_or(0, |c| c.available);
        legend = legend.child(target(
            row()
                .min_h(px(44.))
                .flex_none()
                .gap(px(7.))
                .child(
                    row()
                        .size(px(17.5))
                        .flex_none()
                        .justify_center()
                        .rounded(px(5.25))
                        .bg(rgb(p.subtle_strong).blend(rgb(accent).opacity(0.35)))
                        .child(text(number, 13., 17.).font_weight(crate::MEDIUM)),
                )
                .child(
                    text(name.clone(), 14., 19.)
                        .font_weight(crate::MEDIUM)
                        .min_w_0()
                        .flex_1()
                        .truncate(),
                )
                .child(
                    text(format!("{displayed}%"), 14., 19.)
                        .font_weight(crate::MEDIUM)
                        .flex_none(),
                )
                .child(reset_info(app, member.window.resets_at, credits, now)),
            "row",
        ));
    }
    panel(&p)
        .debug_selector(|| "usage-limit-card".into())
        .p(px(14.))
        .gap(px(GAP))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(GAP))
                .child(
                    column()
                        .flex_1()
                        .gap(px(3.5))
                        .when(!single_total && !label.is_empty(), |d| {
                            d.child(text(label.to_owned(), 14., 19.).font_weight(crate::MEDIUM))
                        })
                        .child(
                            div()
                                .flex()
                                .items_end()
                                .gap(px(4.))
                                .child(
                                    text(format!("{percent}%"), 30., 36.)
                                        .font_weight(FontWeight::BOLD),
                                )
                                .child(small(suffix, p.muted).pb(px(3.))),
                        ),
                )
                .children(
                    window
                        .pace
                        .map(|pace| caption(app.local(pace.label()), p.tertiary)),
                ),
        )
        .children(details.map(|(_, desc)| caption(app.local(desc), p.muted)))
        .children(next.map(|reset| {
            let delta = reset.at - now;
            let label = if delta < 60_000 {
                app.local("↻ +{percent}% Resets momentarily")
            } else {
                app.local("↻ +{percent}% in {duration}")
                    .replace("{duration}", &format_duration(delta))
            }
            .replace("{percent}", &reset.restores_percent.to_string());
            row()
                .gap(px(2.5))
                .child(crate::icons::refresh(12., p.muted))
                .child(caption(label.trim_start_matches("↻ ").to_owned(), p.muted))
        }))
        .child(bar)
        .child(legend)
}

fn segment_label(
    app: &App,
    index: usize,
    account: &str,
    percent: i64,
    time_left: Option<i64>,
) -> String {
    let label = match (app.usage_display(), time_left.is_some()) {
        (Display::Left, true) => {
            "Segment {index}, {account}, {remaining}% left, {timeLeft}% of the window left"
        }
        (Display::Left, false) => "Segment {index}, {account}, {remaining}% left",
        (Display::Used, true) => {
            "Segment {index}, {account}, {used}% used, {timeLeft}% of the window left"
        }
        (Display::Used, false) => "Segment {index}, {account}, {used}% used",
    };
    app.local(label)
        .replace("{index}", &index.to_string())
        .replace("{account}", account)
        .replace("{remaining}", &percent.to_string())
        .replace("{used}", &percent.to_string())
        .replace("{timeLeft}", &time_left.unwrap_or_default().to_string())
}

fn corners(start: gpui::Pixels, end: gpui::Pixels) -> gpui::Corners<gpui::Pixels> {
    gpui::Corners {
        top_left: start,
        bottom_left: start,
        top_right: end,
        bottom_right: end,
    }
}

fn segment(member: &Member, number: &str, color: u32, now: i64, mode: Display, p: Palette) -> Div {
    let remaining = member.window.remaining_percent();
    let filled = mode.percent(remaining) as f32 / 100.;
    let refill = if member.window.resets_at.is_some() {
        (member.refill_percent as f32).clamp(0., (100 - remaining) as f32) / 100.
    } else {
        0.
    };
    let refill_end = match mode {
        Display::Left => 1.,
        Display::Used => filled,
    };
    let pace = member
        .window
        .pace_remaining_percent(now)
        .map(|p| mode.percent(p));
    let track = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width = bounds.size.width;
            let height = bounds.size.height;
            window.paint_quad(fill(bounds, rgb(p.subtle)).corner_radii(px(5.25)));
            if filled > 0. {
                let area = Bounds::new(bounds.origin, size(width * filled, height));
                let end = if filled >= 1. { px(5.25) } else { px(0.) };
                window.paint_quad(
                    fill(area, rgb(color).opacity(0.35)).corner_radii(corners(px(5.25), end)),
                );
            }
            if refill > 0. {
                let stripe = std::f32::consts::SQRT_2 * window.scale_factor();
                let hatch = pattern_slash(rgb(color).opacity(0.22), stripe, stripe * 4.);
                let area = Bounds::new(
                    point(bounds.left() + width * (refill_end - refill), bounds.top()),
                    size(width * refill, height),
                );
                let start = if refill_end - refill <= 0. {
                    px(5.25)
                } else {
                    px(0.)
                };
                let end = if refill_end >= 1. { px(5.25) } else { px(0.) };
                window.paint_quad(fill(area, hatch).corner_radii(corners(start, end)));
            }
            if let Some(percent) = pace.filter(|_| width >= px(6.)) {
                let at =
                    bounds.left() + (width * (percent as f32 / 100.)).clamp(px(3.), width - px(3.));
                let gap = Bounds::new(point(at - px(3.), bounds.top()), size(px(6.), height));
                let tick = Bounds::new(
                    point(at - px(1.), bounds.top() + px(2.)),
                    size(px(2.), height - px(4.)),
                );
                window.paint_quad(fill(gap, rgb(p.panel)));
                window.paint_quad(fill(tick, rgb(p.text)).corner_radii(px(1.)));
            }
        },
    );
    row()
        .flex_1()
        .relative()
        .h_full()
        .overflow_hidden()
        .rounded(px(5.25))
        .justify_center()
        .child(track.absolute().top_0().left_0().size_full())
        .child(text(number.to_owned(), 13., 17.).font_weight(crate::MEDIUM))
}
