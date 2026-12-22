use super::App;
use super::appearance::Palette;
use super::usage_screen::parts::{
    GAP, caption, card, centered, column, provider_color, provider_label, row, section, small, text,
};
use crate::usage_data::{
    self as data, Merged, Metric, Provider, Segment, Window as Span, Zone, format_count,
    format_percent, format_tokens, format_usd,
};
use gpui::{
    Bounds, Corners, Div, FontWeight, canvas, div, fill, point, prelude::*, px, relative, rgb, size,
};

const CHART_HEIGHT: f32 = 180.;

pub(super) fn cards(
    app: &App,
    data: &Merged,
    metric: Metric,
    span: &Span,
    zone: &Zone,
) -> impl IntoElement + use<> {
    let p = app.settings.prefs.appearance.palette();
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
        .text_color(rgb(p.text))
        .child(chart(app, &p, data, metric, span, zone, periods))
        .when(!data.providers.is_empty(), |d| {
            d.child(providers(app, &p, data, tokens))
        })
        .child(totals(app, &p, data, active, span.hourly))
        .when(data.cost > 0., |d| d.child(cost(app, &p, data)))
}

fn dot(provider: Provider, p: &Palette) -> Div {
    div()
        .size(px(8.75))
        .flex_none()
        .rounded_full()
        .bg(rgb(provider_color(provider, p)))
}

fn chart(
    app: &App,
    p: &Palette,
    data: &Merged,
    metric: Metric,
    span: &Span,
    zone: &Zone,
    totals: &[data::PeriodTotals],
) -> Div {
    let (title, value, caption_text) = if metric == Metric::Tokens {
        (
            app.local("Processed tokens"),
            format_tokens(data.total_tokens),
            app.local_count("Across {sessions} sessions", data.sessions as i64)
                .replace("{sessions}", &format_count(data.sessions)),
        )
    } else {
        (
            app.local("Raw token cost"),
            format!("{}*", format_usd(data.cost)),
            app.local("* if billed at full API rate"),
        )
    };
    let summary = card(p)
        .debug_selector(|| "usage-chart".into())
        .p(px(14.))
        .gap(px(14.))
        .child(
            column()
                .gap(px(1.75))
                .child(small(title, p.muted))
                .child(text(value, 31.5, 35.).font_weight(FontWeight::BOLD))
                .child(small(caption_text, p.muted)),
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
    let colors = Provider::ORDER.map(|provider| provider_color(provider, p));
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
                    if amount > 0. && peak > 0. {
                        let height = bounds.size.height * (amount / peak) as f32;
                        y -= height;
                        let bar = Bounds::new(point(x, y), size(width, height));
                        let mut quad = fill(bar, rgb(colors[provider.slot()]));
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
    let summary = if data.total_tokens > 0. {
        summary.child(plot)
    } else {
        summary.child(
            row()
                .h(px(CHART_HEIGHT))
                .child(centered(app.local("No activity in this window."), p)),
        )
    };
    summary.child(
        column()
            .gap(px(7.))
            .child(
                row()
                    .justify_between()
                    .children(periods.first().map(|key| caption(axis(key), p.tertiary)))
                    .children(periods.last().map(|key| caption(axis(key), p.tertiary))),
            )
            .child(row().flex_wrap().gap_x(px(14.)).gap_y(px(3.5)).children(
                data.providers.iter().map(|entry| {
                    row()
                        .gap(px(5.25))
                        .child(dot(entry.provider, p).size(px(7.)))
                        .child(caption(provider_label(entry.provider), p.muted))
                }),
            )),
    )
}

fn of_cost(app: &App, share: f64, tokens: f64) -> String {
    app.local_count("{share} of cost · {tokens} tokens", tokens.round() as i64)
        .replace("{share}", &format_percent(share, 1))
        .replace("{tokens}", &format_tokens(tokens))
}

fn of_tokens(app: &App, share: f64, cost: f64) -> String {
    app.local("{share} of tokens · {cost}")
        .replace("{share}", &format_percent(share, 1))
        .replace("{cost}", &format_usd(cost))
}

fn providers(app: &App, p: &Palette, data: &Merged, tokens: bool) -> Div {
    let mut ordered: Vec<_> = data.providers.iter().collect();
    if tokens {
        ordered.sort_by(|a, b| b.tokens.total_cmp(&a.tokens));
    } else {
        ordered.sort_by(|a, b| b.cost.total_cmp(&a.cost));
    }
    let rows = ordered.into_iter().enumerate().map(|(index, entry)| {
        let (share, value, note) = if tokens {
            (
                entry.token_share,
                format_tokens(entry.tokens),
                of_tokens(app, entry.token_share, entry.cost),
            )
        } else {
            (
                entry.cost_share,
                format_usd(entry.cost),
                of_cost(app, entry.cost_share, entry.tokens),
            )
        };
        column()
            .p(px(14.))
            .gap(px(7.))
            .when(index > 0, |d| {
                d.border_t_1().border_color(rgb(p.divider_card))
            })
            .child(
                row()
                    .gap(px(7.))
                    .text_size(px(18.))
                    .line_height(px(23.))
                    .child(dot(entry.provider, p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .pt(px(2.))
                            .child(provider_label(entry.provider)),
                    )
                    .child(div().flex_none().child(value)),
            )
            .child(
                div().rounded_full().bg(rgb(p.subtle)).h(px(3.5)).child(
                    div()
                        .h_full()
                        .rounded_full()
                        .w(relative(share.clamp(0., 1.) as f32))
                        .bg(rgb(provider_color(entry.provider, p))),
                ),
            )
            .child(small(note, p.muted))
    });
    section(
        p,
        "usage-providers",
        app.local("Providers"),
        card(p).children(rows),
    )
}

fn totals(app: &App, p: &Palette, data: &Merged, active: usize, hourly: bool) -> Div {
    let average = if active == 0 {
        0.
    } else {
        data.total_tokens / active as f64
    };
    let per_active = if hourly {
        app.local("{tokens} per active hour")
    } else {
        app.local("{tokens} per active day")
    };
    let savings = if data.cost > 0. {
        app.local("{ratio}x the raw cost")
            .replace("{ratio}", &format!("{:.1}", data.cache_savings / data.cost))
    } else {
        app.local("vs full input rates")
    };
    let t = data.tokens;
    let cached = t.cached / (t.cached + t.uncached).max(1.);
    let cell = |title: String, value: String, note: String| {
        column()
            .flex_1()
            .p(px(14.))
            .gap(px(1.75))
            .child(small(title, p.muted))
            .child(text(value, 21., 28.).font_weight(crate::MEDIUM))
            .child(caption(note, p.tertiary))
    };
    let pair = |a: Div, b: Div| div().flex().child(a).child(b);
    section(
        p,
        "usage-totals",
        app.local("Totals"),
        card(p)
            .child(pair(
                cell(
                    app.local("Processed tokens"),
                    format_tokens(data.total_tokens),
                    per_active.replace("{tokens}", &format_tokens(average)),
                ),
                cell(
                    app.local("Cache savings"),
                    format_usd(data.cache_savings),
                    savings,
                ),
            ))
            .child(pair(
                cell(
                    app.local("Cached input"),
                    format_tokens(t.cached),
                    app.local("{share} of observed input")
                        .replace("{share}", &format_percent(cached, 1)),
                ),
                cell(
                    app.local("Uncached input"),
                    format_tokens(t.uncached),
                    app.local_count("{tokens} tokens written to cache", t.cache_creation as i64)
                        .replace("{tokens}", &format_tokens(t.cache_creation)),
                ),
            ))
            .child(pair(
                cell(
                    app.local("Output"),
                    format_tokens(t.output),
                    app.local("incl. {tokens} reasoning")
                        .replace("{tokens}", &format_tokens(t.reasoning)),
                ),
                cell(
                    app.local("Unpriced"),
                    format_percent(data.unpriced_share, 1),
                    app.local("of records, excluded from cost"),
                ),
            )),
    )
}

fn cost(app: &App, p: &Palette, data: &Merged) -> Div {
    let speed = data.speed_cost;
    let (types, speeds) = if p.light {
        (
            [0x848484, 0xc0c0c0, 0x6d6d6d, 0x3c3c43, 0xa3a3a3],
            [0xb8b8b8, 0x797979, 0x3c3c43],
        )
    } else {
        (
            [0x737373, 0x282828, 0x949494, 0xe6e6e6, 0x494949],
            [0x313131, 0x838383, 0xe6e6e6],
        )
    };
    section(
        p,
        "usage-cost",
        app.local("Cost"),
        card(p)
            .child(mix(
                app,
                p,
                "By type",
                data::cost_type_segments(&data.category_cost),
                types,
                None,
            ))
            .when(speed.fast + speed.ultrafast > 0., |d| {
                let premium = app
                    .local("{cost} premium")
                    .replace("{cost}", &format_usd(speed.premium));
                d.child(
                    mix(
                        app,
                        p,
                        "By speed",
                        data::speed_cost_segments(&speed),
                        speeds,
                        Some(premium),
                    )
                    .border_t_1()
                    .border_color(rgb(p.divider_card)),
                )
            }),
    )
}

fn mix<const N: usize>(
    app: &App,
    p: &Palette,
    title: &'static str,
    segments: [Segment; N],
    colors: [u32; N],
    aside: Option<String>,
) -> Div {
    let visible = segments
        .into_iter()
        .zip(colors)
        .filter(|(s, _)| s.value > 0.);
    let total: f64 = visible.clone().map(|(s, _)| s.value).sum();
    if total <= 0. {
        return div();
    }
    column()
        .p(px(14.))
        .gap(px(GAP))
        .child(
            row()
                .justify_between()
                .child(small(app.local(title), p.muted))
                .children(aside.map(|aside| small(aside, p.muted))),
        )
        .child(
            row()
                .h(px(7.))
                .gap(px(1.75))
                .children(visible.clone().map(|(s, color)| {
                    div()
                        .h_full()
                        .w(relative((s.value / total) as f32))
                        .min_w(px(1.))
                        .rounded(px(3.5))
                        .bg(rgb(color))
                })),
        )
        .child(
            row()
                .flex_wrap()
                .gap_x(px(14.))
                .gap_y(px(5.25))
                .children(visible.map(|(s, color)| {
                    row()
                        .gap(px(5.25))
                        .child(div().size(px(7.)).rounded(px(3.5)).bg(rgb(color)))
                        .child(small(app.local(s.label), p.muted))
                        .child(small(format_usd(s.value), p.text))
                })),
        )
}

pub(super) fn model_row(
    app: &App,
    model: &data::ModelTotals,
    tokens: bool,
    index: usize,
    count: usize,
) -> Div {
    let p = &app.settings.prefs.appearance.palette();
    let (value, note) = match (tokens, model.cost_unknown()) {
        (true, unknown) => (
            format_tokens(model.tokens),
            if unknown {
                app.local("{share} of tokens · no known rates")
                    .replace("{share}", &format_percent(model.token_share, 1))
            } else {
                of_tokens(app, model.token_share, model.cost)
            },
        ),
        (false, true) => (
            app.local("Unpriced"),
            app.local_count(
                "no known rates · {tokens} tokens",
                model.tokens.round() as i64,
            )
            .replace("{tokens}", &format_tokens(model.tokens)),
        ),
        (false, false) => (
            format_usd(model.cost),
            of_cost(app, model.cost_share, model.tokens),
        ),
    };
    let item = row()
        .debug_selector(move || format!("usage-model-{index}"))
        .bg(rgb(p.panel))
        .text_color(rgb(p.text))
        .when(index == 0, |d| d.rounded_t(px(24.)))
        .when(index + 1 == count, |d| d.rounded_b(px(24.)))
        .p(px(14.))
        .gap(px(GAP))
        .when(index > 0, |d| {
            d.border_t_1().border_color(rgb(p.divider_card))
        })
        .child(dot(model.provider, p))
        .child(
            column()
                .flex_1()
                .gap(px(1.75))
                .child(text(model.model.clone(), 16., 23.).truncate())
                .child(small(note, p.muted)),
        )
        .child(text(value, 16., 23.).flex_none());
    if index == 0 {
        section(p, "usage-models", app.local("By model"), item).pt(px(21.))
    } else {
        item
    }
}
