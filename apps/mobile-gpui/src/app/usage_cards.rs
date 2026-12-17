use super::usage_screen::{LINE, MUTED, PANEL, TEXT};
use crate::usage_data::{
    self as data, Merged, Metric, Provider, Segment, Tint, Window as Span, Zone, format_count,
    format_percent, format_tokens, format_usd,
};
use gpui::{
    Bounds, Corners, Div, FontWeight, SharedString, canvas, div, fill, point, prelude::*, px,
    relative, rgb, size,
};

const CHART_HEIGHT: f32 = 180.;
const TERTIARY: u32 = 0x818181;

pub(super) fn cards(
    data: &Merged,
    metric: Metric,
    span: &Span,
    zone: &Zone,
) -> impl IntoElement + use<> {
    let periods = if span.hourly {
        &data.hourly
    } else {
        &data.daily
    };
    let active = periods.iter().filter(|p| p.tokens > 0.).count();
    let tokens = metric == Metric::Tokens;
    column()
        .w_full()
        .flex_none()
        .gap(px(21.))
        .text_color(rgb(TEXT))
        .child(chart(data, metric, span, zone, periods))
        .when(!data.providers.is_empty(), |d| {
            d.child(providers(data, tokens))
        })
        .child(totals(data, active, span.hourly))
        .when(data.cost > 0., |d| d.child(cost(data)))
}

fn column() -> Div {
    div().flex().flex_col().min_w_0()
}

fn row() -> Div {
    div().flex().items_center().min_w_0()
}

fn card() -> Div {
    column().rounded(px(24.)).bg(rgb(PANEL))
}

fn section(id: &'static str, title: &'static str, content: Div) -> Div {
    column()
        .debug_selector(move || id.into())
        .gap(px(7.))
        .child(label(title).px(px(7.)).font_weight(FontWeight::MEDIUM))
        .child(content)
}

fn label(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(14.))
        .line_height(px(19.))
        .text_color(rgb(MUTED))
        .child(text.into())
}

fn detail(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(17.))
        .text_color(rgb(TERTIARY))
        .child(text.into())
}

fn color(provider: Provider) -> u32 {
    match provider.tint() {
        Tint::Contrast => 0xe6e6e6,
        Tint::ContrastSoft => 0xa1a1aa,
        Tint::Fixed(value) => value,
    }
}

fn dot(provider: Provider) -> Div {
    div()
        .size(px(9.))
        .flex_none()
        .rounded_full()
        .bg(rgb(color(provider)))
}

fn chart(
    data: &Merged,
    metric: Metric,
    span: &Span,
    zone: &Zone,
    totals: &[data::PeriodTotals],
) -> Div {
    let (title, value, caption) = if metric == Metric::Tokens {
        let unit = if data.sessions == 1. {
            "session"
        } else {
            "sessions"
        };
        (
            "Processed tokens",
            format_tokens(data.total_tokens),
            format!("Across {} {unit}", format_count(data.sessions)),
        )
    } else {
        (
            "Raw token cost",
            format!("{}*", format_usd(data.cost)),
            "* if billed at full API rate".to_owned(),
        )
    };
    let summary = card()
        .debug_selector(|| "usage-chart".into())
        .p(px(14.))
        .gap(px(14.))
        .child(
            column()
                .gap(px(2.))
                .child(label(title))
                .child(
                    div()
                        .text_size(px(if value.len() > 12 { 26. } else { 32. }))
                        .line_height(px(35.))
                        .font_weight(FontWeight::BOLD)
                        .child(value),
                )
                .child(label(caption)),
        );
    let periods = match (&span.since_time, &span.until_time) {
        (Some(start), Some(end)) if span.hourly => data::enumerate_hour_starts(start, end),
        _ => data::enumerate_days(&span.since_day, &span.until_day),
    };
    let columns = data::build_period_columns(&periods, totals, metric);
    let peak = columns.iter().map(|c| c.total).fold(0., f64::max);
    let axis = |key: &str| {
        if span.hourly {
            data::format_hour_short(key, zone)
        } else {
            data::format_day_short(key)
        }
    };
    let plot = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let pitch = bounds.size.width / columns.len() as f32;
            let width = pitch * 0.70;
            for (index, col) in columns.iter().enumerate() {
                let x = bounds.left() + pitch * index as f32 + (pitch - width) / 2.;
                let mut y = bounds.bottom();
                let top = col.bands.iter().rposition(|(_, amount)| *amount > 0.);
                for (i, &(provider, amount)) in col.bands.iter().enumerate() {
                    if amount > 0. {
                        let height = bounds.size.height * (amount / peak) as f32;
                        y -= height;
                        let bar = Bounds::new(point(x, y), size(width, height));
                        let mut quad = fill(bar, rgb(color(provider)));
                        if Some(i) == top {
                            let radius = px(2.).min(width / 2.).min(height);
                            quad = quad.corner_radii(Corners {
                                top_left: radius,
                                top_right: radius,
                                ..Default::default()
                            });
                        }
                        window.paint_quad(quad);
                    }
                }
            }
        },
    )
    .w_full()
    .h(px(CHART_HEIGHT));
    let summary = if peak > 0. {
        summary.child(plot)
    } else {
        let message = if data.total_tokens > 0. && metric == Metric::Cost {
            "No priced activity in this window."
        } else {
            "No activity in this window."
        };
        summary.child(
            row()
                .justify_center()
                .h(px(CHART_HEIGHT))
                .child(label(message)),
        )
    };
    summary.child(
        column()
            .gap(px(7.))
            .child(
                row()
                    .justify_between()
                    .children(periods.first().map(|key| detail(axis(key))))
                    .children(periods.last().map(|key| detail(axis(key)))),
            )
            .child(row().flex_wrap().gap_x(px(14.)).gap_y(px(4.)).children(
                data.providers.iter().map(|p| {
                    row()
                        .gap(px(5.))
                        .child(dot(p.provider).size(px(7.)))
                        .child(detail(p.provider.label()).text_color(rgb(MUTED)))
                }),
            )),
    )
}

fn token_count(value: f64) -> String {
    let unit = if value.round() == 1. {
        "token"
    } else {
        "tokens"
    };
    format!("{} {unit}", format_tokens(value))
}

fn providers(data: &Merged, tokens: bool) -> Div {
    let mut ordered: Vec<_> = data.providers.iter().collect();
    if tokens {
        ordered.sort_by(|a, b| b.tokens.total_cmp(&a.tokens));
    }
    let rows = ordered.into_iter().enumerate().map(|(index, p)| {
        let (share, value, caption) = if tokens {
            (
                p.token_share,
                format_tokens(p.tokens),
                format!("of tokens · {}", format_usd(p.cost)),
            )
        } else {
            (
                p.cost_share,
                format_usd(p.cost),
                format!("of cost · {}", token_count(p.tokens)),
            )
        };
        column()
            .p(px(14.))
            .gap(px(7.))
            .when(index > 0, |d| d.border_t_1().border_color(rgb(LINE)))
            .child(
                row()
                    .gap(px(7.))
                    .text_size(px(18.))
                    .line_height(px(23.))
                    .child(dot(p.provider))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(p.provider.label()),
                    )
                    .child(div().flex_none().child(value)),
            )
            .child(
                div().rounded_full().bg(rgb(0x111111)).h(px(3.5)).child(
                    div()
                        .h_full()
                        .rounded_full()
                        .w(relative(share.clamp(0., 1.) as f32))
                        .bg(rgb(color(p.provider))),
                ),
            )
            .child(label(format!("{} {caption}", format_percent(share, 1))))
    });
    section("usage-providers", "Providers", card().children(rows))
}

fn totals(data: &Merged, active: usize, hourly: bool) -> Div {
    let average = if active == 0 {
        0.
    } else {
        data.total_tokens / active as f64
    };
    let unit = if hourly { "hour" } else { "day" };
    let savings = if data.cost > 0. {
        format!("{:.1}x the raw cost", data.cache_savings / data.cost)
    } else {
        "vs full input rates".to_owned()
    };
    let t = data.tokens;
    let cached = t.cached / (t.cached + t.uncached).max(1.);
    let cell = |title, value: String, note: String| {
        column()
            .flex_1()
            .p(px(14.))
            .gap(px(2.))
            .child(label(title))
            .child(
                div()
                    .text_size(px(if value.len() > 13 { 17. } else { 21. }))
                    .line_height(px(28.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(value),
            )
            .child(detail(note))
    };
    let pair = |a: Div, b: Div| div().flex().child(a).child(b);
    section(
        "usage-totals",
        "Totals",
        card()
            .child(pair(
                cell(
                    "Processed tokens",
                    format_tokens(data.total_tokens),
                    format!("{} per active {unit}", format_tokens(average)),
                ),
                cell("Cache savings", format_usd(data.cache_savings), savings),
            ))
            .child(pair(
                cell(
                    "Cached input",
                    format_tokens(t.cached),
                    format!("{} of observed input", format_percent(cached, 1)),
                ),
                cell(
                    "Uncached input",
                    format_tokens(t.uncached),
                    format!("{} written to cache", token_count(t.cache_creation)),
                ),
            ))
            .child(pair(
                cell(
                    "Output",
                    format_tokens(t.output),
                    format!("incl. {} reasoning", format_tokens(t.reasoning)),
                ),
                cell(
                    "Unpriced",
                    format_percent(data.unpriced_share, 1),
                    "of records, excluded from cost".into(),
                ),
            )),
    )
}

fn cost(data: &Merged) -> Div {
    let speed = data.speed_cost;
    section(
        "usage-cost",
        "Cost",
        card()
            .child(mix(
                "By type",
                data::cost_type_segments(&data.category_cost),
                [0x737373, 0x282828, 0x949494, 0xe6e6e6, 0x494949],
                None,
            ))
            .when(speed.fast + speed.ultrafast > 0., |d| {
                let premium = format!("{} premium", format_usd(speed.premium));
                d.child(
                    mix(
                        "By speed",
                        data::speed_cost_segments(&speed),
                        [0x313131, 0x838383, 0xe6e6e6],
                        Some(premium),
                    )
                    .border_t_1()
                    .border_color(rgb(LINE)),
                )
            }),
    )
}

fn mix<const N: usize>(
    title: &'static str,
    segments: [Segment; N],
    colors: [u32; N],
    note: Option<String>,
) -> Div {
    let visible = segments
        .into_iter()
        .zip(colors)
        .filter(|(s, _)| s.value > 0.);
    let total: f64 = visible.clone().map(|(s, _)| s.value).sum();
    column()
        .p(px(14.))
        .gap(px(10.5))
        .child(
            row()
                .justify_between()
                .child(label(title))
                .children(note.map(label)),
        )
        .child(
            row()
                .h(px(7.))
                .gap(px(2.))
                .children(visible.clone().map(|(s, color)| {
                    div()
                        .h_full()
                        .w(relative((s.value / total) as f32))
                        .min_w(px(1.))
                        .rounded_sm()
                        .bg(rgb(color))
                })),
        )
        .child(
            row()
                .flex_wrap()
                .gap_x(px(14.))
                .gap_y(px(5.))
                .children(visible.map(|(s, color)| {
                    row()
                        .gap(px(5.))
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .child(div().size(px(7.)).rounded_sm().bg(rgb(color)))
                        .child(label(s.label))
                        .child(format_usd(s.value))
                })),
        )
}

pub(super) fn model_row(
    model: &data::ModelTotals,
    tokens: bool,
    index: usize,
    count: usize,
) -> Div {
    let (value, caption) = if tokens {
        let cost = if model.cost_unknown() {
            "no known rates".to_owned()
        } else {
            format_usd(model.cost)
        };
        (
            format_tokens(model.tokens),
            format!(
                "{} of tokens · {cost}",
                format_percent(model.token_share, 1)
            ),
        )
    } else if model.cost_unknown() {
        (
            "Unpriced".to_owned(),
            format!("no known rates · {}", token_count(model.tokens)),
        )
    } else {
        (
            format_usd(model.cost),
            format!(
                "{} of cost · {}",
                format_percent(model.cost_share, 1),
                token_count(model.tokens)
            ),
        )
    };
    let item = row()
        .debug_selector(move || format!("usage-model-{index}"))
        .bg(rgb(PANEL))
        .when(index == 0, |d| d.rounded_t(px(24.)))
        .when(index + 1 == count, |d| d.rounded_b(px(24.)))
        .p(px(14.))
        .gap(px(10.5))
        .text_size(px(16.))
        .line_height(px(23.))
        .when(index > 0, |d| d.border_t_1().border_color(rgb(LINE)))
        .child(dot(model.provider))
        .child(
            column()
                .flex_1()
                .gap(px(2.))
                .child(div().truncate().child(model.model.clone()))
                .child(label(caption)),
        )
        .child(div().flex_none().child(value));
    if index == 0 {
        section("usage-models", "By model", item).pt(px(21.))
    } else {
        item
    }
}
