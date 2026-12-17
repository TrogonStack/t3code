use super::*;
use crate::usage::format_duration;
use crate::usage_data::{Provider, Tint};
use crate::usage_limits::{self as limits, Member, Pool, PoolWindow};
use gpui::{Bounds, Div, canvas, fill, pattern_slash, point, size};

pub(super) const BACKGROUND: u32 = 0x0a0a0a;
const PANEL: u32 = 0x1a1b1b;
const TEXT: u32 = 0xf5f5f5;
const MUTED: u32 = 0x838383;
const SUBTLE: u32 = 0x111111;
const TERTIARY: u32 = 0x818181;

pub(super) fn branding(driver: &str) -> (&str, &str, u32) {
    let provider = Provider::ORDER
        .into_iter()
        .find(|p| p.driver_kind() == driver || p.wire() == driver);
    let name = match provider {
        Some(Provider::Claude) => "Claude",
        Some(Provider::Cursor) => "Grok Build",
        Some(Provider::Grok) | None => driver,
        Some(p) => p.label(),
    };
    // Mobile's provider registry uses the fallback mark for legacy grok.
    // Keep its raw label and separate tint from the cursor (Grok Build) driver.
    let mark = match provider {
        Some(Provider::Grok) => "codex",
        Some(p) => p.driver_kind(),
        None => driver,
    };
    let color = match provider.map(Provider::tint) {
        Some(Tint::Fixed(value)) => value,
        Some(Tint::ContrastSoft) => 0xa1a1aa,
        _ => 0xe6e6e6,
    };
    (name, mark, color)
}

pub(super) fn card(pool: &Pool, cx: &Context<App>) -> Div {
    let now = now_ms();
    let (name, mark, color) = branding(&pool.driver);
    let mut windows = pool.display_windows();
    let hide_total = pool.driver == "cursor" && duplicate_total(&windows);
    if hide_total {
        windows.retain(|window| window.id != "totalPercentUsed");
    }
    let selector = format!("usage-limit-pool-{}", pool.driver);
    column()
        .debug_selector(move || selector)
        .text_color(rgb(TEXT))
        .w_full()
        .flex_none()
        .gap(px(10.5))
        .child(
            row()
                .px(px(3.5))
                .gap(px(7.))
                .child(crate::icons::provider(mark, false))
                .child(text(name.to_owned(), 16., 23.).font_weight(FontWeight::MEDIUM)),
        )
        .children(windows.iter().map(|window| {
            let single_total = hide_total
                || (pool.driver == "cursor"
                    && windows.len() == 1
                    && window.id == "totalPercentUsed");
            window_card(pool, window, name, color, now, single_total, cx)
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

fn column() -> Div {
    div().flex().flex_col().min_w_0()
}

fn row() -> Div {
    div().flex().items_center().min_w_0()
}

fn text(value: impl Into<SharedString>, font: f32, line: f32) -> Div {
    div()
        .text_size(px(font))
        .line_height(px(line))
        .child(value.into())
}

fn detail(value: impl Into<SharedString>) -> Div {
    text(value, 13., 17.).text_color(rgb(MUTED))
}

fn reset_info(resets_at: Option<i64>, credits: i64, now: i64) -> Div {
    row()
        .flex_none()
        .gap(px(3.5))
        .when_some(resets_at, |d, at| {
            let duration = match at - now {
                ..=0 => "resets now".to_owned(),
                1..=59_999 => "Resets momentarily".to_owned(),
                delta => format_duration(delta),
            };
            d.child(crate::icons::symbol(
                "arrow.clockwise",
                12.,
                false,
                MUTED,
                include_bytes!("../../../mobile-nitro/src/ui/icons/android/refresh.svg"),
            ))
            .child(detail(duration))
        })
        .when(credits > 0, |d| {
            d.when(resets_at.is_some(), |d| {
                d.child(detail("·").text_color(rgb(TERTIARY)))
            })
            .child(crate::icons::symbol(
                "ticket",
                13.,
                false,
                TEXT,
                include_bytes!("../../../mobile-nitro/src/ui/icons/android/ticket.svg"),
            ))
            .child(text(credits.to_string(), 13., 17.).font_weight(FontWeight::MEDIUM))
        })
}

fn window_card(
    pool: &Pool,
    window: &PoolWindow,
    provider: &str,
    color: u32,
    now: i64,
    single_total: bool,
    cx: &Context<App>,
) -> Div {
    let details = if pool.driver == "cursor" && !single_total {
        limits::cursor_window_details(&window.id)
    } else {
        None
    };
    let label = details.map_or(window.label.as_str(), |(title, _)| title);
    let left = window.remaining_percent.clamp(0, 100);
    let next = window
        .resets
        .iter()
        .find(|reset| reset.at > now && reset.restores_percent > 0);
    let mut bar = row().gap(px(3.5)).h(px(24.5)).flex_none();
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
        let name = account
            .display_name
            .clone()
            .or_else(|| account.email.as_deref().map(limits::account_initials))
            .unwrap_or_else(|| provider.to_owned());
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
                .aria_label(format!(
                    "Segment {}, {name}, {}, {}% left",
                    index + 1,
                    window.label,
                    member.window.remaining_percent()
                ))
                .aria_description("Show account details")
                .active(|style| style.opacity(0.6))
                .on_click(
                    cx.listener(move |app, _, _, cx| app.open_usage_account(selection.clone(), cx)),
                )
        };
        bar = bar.child(target(segment(member, &number, accent, now), "segment"));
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
                        .rounded(px(6.))
                        .bg(rgb(SUBTLE).blend(rgb(accent).opacity(0.35)))
                        .child(text(number, 13., 17.).font_weight(FontWeight::MEDIUM)),
                )
                .child(
                    text(name.clone(), 14., 19.)
                        .font_weight(FontWeight::MEDIUM)
                        .min_w_0()
                        .flex_1()
                        .truncate(),
                )
                .child(
                    text(format!("{}%", member.window.remaining_percent()), 14., 19.)
                        .font_weight(FontWeight::MEDIUM)
                        .flex_none(),
                )
                .child(reset_info(member.window.resets_at, credits, now)),
            "row",
        ));
    }
    column()
        .debug_selector(|| "usage-limit-card".into())
        .flex_none()
        .rounded(px(24.))
        .bg(rgb(PANEL))
        .p(px(14.))
        .gap(px(10.5))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(10.5))
                .child(
                    column()
                        .flex_1()
                        .gap(px(3.5))
                        .when(!single_total && !label.is_empty(), |d| {
                            d.child(
                                text(label.to_owned(), 14., 19.).font_weight(FontWeight::MEDIUM),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(px(4.))
                                .child(
                                    text(format!("{left}%"), 30., 36.)
                                        .font_weight(FontWeight::BOLD),
                                )
                                .child(text("left", 14., 19.).text_color(rgb(MUTED))),
                        ),
                )
                .children(
                    window
                        .pace
                        .map(|pace| detail(pace.label()).text_color(rgb(TERTIARY))),
                ),
        )
        .children(details.map(|(_, desc)| detail(desc)))
        .children(next.map(|reset| {
            let delta = reset.at - now;
            let duration = if delta < 60_000 {
                "Resets momentarily".to_owned()
            } else {
                format!("in {}", format_duration(delta))
            };
            detail(format!("↻ +{}% {duration}", reset.restores_percent))
        }))
        .child(bar)
        .child(legend)
}

fn segment(member: &Member, number: &str, color: u32, now: i64) -> Div {
    let left = member.window.remaining_percent() as f32 / 100.;
    let refill = if member.window.resets_at.is_some() {
        (member.refill_percent as f32 / 100.).clamp(0., 1. - left)
    } else {
        0.
    };
    let pace = member.window.pace_remaining_percent(now);
    let track = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width = bounds.size.width;
            let height = bounds.size.height;
            window.paint_quad(fill(bounds, rgb(SUBTLE)).corner_radii(px(6.)));
            if left > 0. {
                let area = Bounds::new(bounds.origin, size(width * left, height));
                window.paint_quad(fill(area, rgb(color).opacity(0.35)).corner_radii(px(4.)));
            }
            if refill > 0. {
                let stripe = std::f32::consts::SQRT_2 * window.scale_factor();
                let hatch = pattern_slash(rgb(color).opacity(0.22), stripe, stripe * 4.);
                let area = Bounds::new(
                    point(bounds.right() - width * refill, bounds.top()),
                    size(width * refill, height),
                );
                window.paint_quad(fill(area, hatch).corner_radii(px(4.)));
            }
            if let Some(percent) = pace.filter(|_| width >= px(6.)) {
                let at =
                    bounds.left() + (width * (percent as f32 / 100.)).clamp(px(3.), width - px(3.));
                let gap = Bounds::new(point(at - px(3.), bounds.top()), size(px(6.), height));
                let tick = Bounds::new(
                    point(at - px(1.), bounds.top() + px(2.)),
                    size(px(2.), height - px(4.)),
                );
                window.paint_quad(fill(gap, rgb(PANEL)));
                window.paint_quad(fill(tick, rgb(TEXT)).corner_radii(px(1.)));
            }
        },
    );
    row()
        .flex_1()
        .relative()
        .h_full()
        .overflow_hidden()
        .rounded(px(6.))
        .justify_center()
        .child(track.absolute().top_0().left_0().size_full())
        .child(text(number.to_owned(), 13., 17.).font_weight(FontWeight::MEDIUM))
}
