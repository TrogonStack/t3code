use super::*;
use crate::net::UsageReport;
use crate::provider_limits::{Change, Sources, quotas};
use crate::usage_data::{self as data, Metric, Window as Span, Zone};
use crate::usage_limits::{self as limits, Native};
use gpui::Div;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

mod account;
mod menu;
pub(super) use account::Selection;

pub(super) const BG: u32 = 0x0e0e0e;
pub(super) const PANEL: u32 = 0x1c1c1e;
pub(super) const TEXT: u32 = 0xf6f6f6;
pub(super) const MUTED: u32 = 0x99999f;
pub(super) const LINE: u32 = 0x313133;

const PULL_TO_REFRESH: gpui::Pixels = px(72.);

pub(super) struct State {
    // All follows newly connected environments. An explicit empty set selects none.
    selected: Option<BTreeSet<Owner>>,
    readings: BTreeMap<Owner, Reading>,
    generation: u64,
    metric: Metric,
    days: u32,
    zone: Zone,
    span: Option<Span>,
    pub(super) picker: bool,
    pull: Option<gpui::Pixels>,
    content: Option<Content>,
    account: account::Detail,
    pub(super) scroll: ListState,
}

#[derive(Default)]
struct Reading {
    pending: Option<(u64, bool)>,
    error: Option<String>,
    summary: Option<Rc<UsageReport>>,
    limits_generation: Option<u64>,
    limits: Option<Vec<Native>>,
    sources: Sources,
}

impl Reading {
    fn loading(&self) -> bool {
        self.pending.is_some()
            || (self.limits_generation.is_some() && self.limits.is_none() && self.error.is_none())
    }
}

enum Content {
    Summary(Rc<UsageReport>, Vec<usize>),
    Limits(Vec<LimitCard>),
}

#[derive(PartialEq)]
enum LimitCard {
    Quota(quotas::Source),
    Provider(limits::Pool),
    External(limits::Link),
    Notices(Vec<String>),
}

impl LimitCard {
    fn pool(&self) -> Option<&limits::Pool> {
        match self {
            Self::Provider(pool) => Some(pool),
            _ => None,
        }
    }

    fn same_card(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Quota(a), Self::Quota(b)) => a.key == b.key,
            (Self::Provider(a), Self::Provider(b)) => a.driver == b.driver,
            (Self::External(a), Self::External(b)) => a.driver == b.driver && a.url == b.url,
            (Self::Notices(_), Self::Notices(_)) => true,
            _ => false,
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            selected: None,
            readings: BTreeMap::new(),
            generation: 0,
            metric: Metric::Cost,
            days: 30,
            zone: Zone::Utc,
            span: None,
            picker: false,
            pull: None,
            content: None,
            account: account::Detail::default(),
            scroll: ListState::new(1, ListAlignment::Top, px(300.)),
        }
    }
}

impl State {
    fn includes(&self, owner: Owner) -> bool {
        self.selected
            .as_ref()
            .is_none_or(|ids| ids.contains(&owner))
    }

    fn pending(&self) -> bool {
        self.readings.values().any(Reading::loading)
    }

    fn unavailable(&self, env: &Environment) -> Option<&'static str> {
        if env.status != Status::Connected {
            Some("Waiting for connection…")
        } else if self.metric == Metric::Limits && !env.access.read {
            Some("This connection cannot read provider limits.")
        } else if self.metric != Metric::Limits && !env.access.diagnostics {
            Some("This connection needs diagnostics access to view costs and tokens.")
        } else {
            None
        }
    }

    fn request(&mut self, env: &Environment, commands: &Sender<(Owner, Command)>, refresh: bool) {
        let error = self.unavailable(env);
        let reading = self.readings.entry(env.id).or_default();
        if let Some(message) = error {
            *reading = Reading {
                error: Some(message.into()),
                ..Default::default()
            };
            return;
        }
        // Pull-to-refresh reuses the active subscription, including changes already
        // in transit. A new selection or connection gets a new generation.
        let generation = reading.limits_generation.unwrap_or_else(|| {
            self.generation += 1;
            self.generation
        });
        let epoch = env.access.epoch;
        let command = if self.metric == Metric::Limits {
            Command::Limits {
                generation,
                epoch,
                fresh: refresh,
            }
        } else {
            Command::Usage {
                generation,
                epoch,
                span: self.span.clone(),
                await_refresh: refresh,
            }
        };
        if commands.try_send((env.id, command)).is_ok() {
            reading.pending = Some((generation, refresh));
            reading.limits_generation = (self.metric == Metric::Limits).then_some(generation);
            reading.error = None;
        } else {
            reading.pending = None;
            reading.error = Some("Unable to reach this server.".into());
        }
    }

    fn cancel(&mut self, env: &Environment, commands: &Sender<(Owner, Command)>) {
        if let Some(generation) = self
            .readings
            .remove(&env.id)
            .and_then(|r| r.limits_generation.or(r.pending.map(|(id, _)| id)))
        {
            let _ = commands.try_send((
                env.id,
                Command::Usage {
                    generation,
                    epoch: env.access.epoch,
                    span: None,
                    await_refresh: false,
                },
            ));
        }
    }

    fn reply(&mut self, owner: Owner, generation: u64) -> Option<(&mut Reading, bool)> {
        let reading = self.readings.get_mut(&owner)?;
        let (expected, refresh) = reading.pending?;
        if expected != generation {
            return None;
        }
        reading.pending = None;
        Some((reading, refresh))
    }

    fn rebuild(&mut self, environments: &[Environment]) {
        let name = |id: Owner| {
            environments
                .iter()
                .find(|e| e.id == id)
                .map(thread_filters::name)
                .unwrap_or_default()
        };
        let mut top = self.scroll.logical_scroll_top();
        if self.metric == Metric::Limits {
            let mut providers = Vec::new();
            let mut sources = Vec::new();
            let mut notices = Vec::new();
            let mut loaded = false;
            for (&id, reading) in &self.readings {
                let native = reading.limits.as_deref().unwrap_or_default();
                loaded |= reading.limits.is_some()
                    || !reading.sources.accounts.is_empty()
                    || !reading.sources.quotas.is_empty()
                    || !reading.sources.notices.is_empty();
                notices.extend(
                    limits::collect_notices(native)
                        .into_iter()
                        .chain(reading.sources.notices.iter().cloned())
                        .map(|text| {
                            if self.readings.len() > 1 {
                                format!("{}: {text}", name(id))
                            } else {
                                text
                            }
                        }),
                );
                providers.extend_from_slice(native);
                sources.extend_from_slice(&reading.sources.accounts);
            }
            let accounts = limits::collect_accounts_with_sources(&providers, &sources);
            let quotas = quotas::collect(
                self.readings.len(),
                self.readings.iter().flat_map(|(&id, reading)| {
                    let environment = name(id);
                    reading
                        .sources
                        .quotas
                        .iter()
                        .map(move |quota| (environment, quota))
                }),
            );
            let links = limits::collect_external_links_by(&providers, |provider| {
                let Some((owner, id)) = account::instance(&provider.instance_id) else {
                    return provider.driver.clone();
                };
                let account = provider.display_name.as_deref().unwrap_or(id);
                format!("{account} on {}", name(owner))
            });
            let mut cards = quotas
                .into_iter()
                .map(LimitCard::Quota)
                .chain(
                    limits::collect_pools(&accounts, now_ms())
                        .into_iter()
                        .map(LimitCard::Provider),
                )
                .chain(
                    links
                        .into_iter()
                        .filter(|link| usage_limit_cards::web_link(&link.url))
                        .map(LimitCard::External),
                )
                .collect::<Vec<_>>();
            if !notices.is_empty() {
                cards.push(LimitCard::Notices(notices));
            }
            let previous = match &self.content {
                Some(Content::Limits(cards)) => cards.as_slice(),
                _ => &[],
            };
            if previous.len() == cards.len()
                && previous.iter().zip(&cards).all(|(a, b)| a.same_card(b))
            {
                self.scroll.remeasure_items(0..1);
                for (ix, (old, new)) in previous.iter().zip(&cards).enumerate() {
                    if old != new {
                        self.scroll.remeasure_items(ix + 1..ix + 2);
                    }
                }
            } else {
                // Provider and hub updates arrive independently. Keep the same
                // card at the same offset if another one appears above it.
                if let Some(index) = top.item_ix.checked_sub(1)
                    && let Some(anchor) = previous.get(index)
                    && let Some(next) = cards.iter().position(|c| c.same_card(anchor))
                {
                    top.item_ix = next + 1;
                }
                self.scroll.reset(1 + cards.len());
                if top.item_ix < self.scroll.item_count() {
                    self.scroll.scroll_to(top);
                }
            }
            self.content = loaded.then_some(Content::Limits(cards));
        } else {
            let mut reports = self
                .readings
                .iter()
                .filter_map(|(&id, r)| r.summary.as_ref().map(|report| (name(id), report)))
                .peekable();
            let report = reports.next().map(|first| {
                if reports.peek().is_none() {
                    return Rc::clone(first.1);
                }
                let inputs: Vec<_> = std::iter::once(first)
                    .chain(reports)
                    .map(|(name, report)| (name, report.as_ref()))
                    .collect();
                Rc::new(UsageReport::combine(&inputs))
            });
            let count = report
                .as_ref()
                .map_or(0, |report| report.merged.models.len());
            self.scroll.reset_with_uniform_height(1 + count, px(75.));
            if top.item_ix < self.scroll.item_count() {
                self.scroll.scroll_to(top);
            }
            self.content = report.map(|report| {
                let models = &report.merged.models;
                let mut by_tokens: Vec<_> = (0..models.len()).collect();
                by_tokens.sort_by(|&a, &b| models[b].tokens.total_cmp(&models[a].tokens));
                Content::Summary(report, by_tokens)
            });
        }
    }
}

impl App {
    pub(super) fn open_usage(&mut self) {
        self.load_usage(false);
    }

    pub(super) fn close_usage(&mut self) {
        for env in &self.environments {
            self.usage.cancel(env, &self.commands);
        }
        self.usage.picker = false;
        self.usage.pull = None;
        self.usage.content = None;
        self.usage.scroll.reset(1);
    }

    pub(super) fn usage_connection_changed(&mut self, owner: Owner) {
        self.usage.account.disconnected(owner);
        if !matches!(self.screen, Screen::Usage | Screen::UsageAccount(_))
            || !self.usage.includes(owner)
        {
            return;
        }
        self.usage.readings.remove(&owner);
        if let Some(env) = self.environments.iter().find(|env| env.id == owner) {
            self.usage.request(env, &self.commands, false);
        }
        self.usage.rebuild(&self.environments);
    }

    pub(super) fn forget_usage_environment(&mut self, owner: Owner) {
        self.usage.account.disconnected(owner);
        self.usage.readings.remove(&owner);
        if let Some(ids) = &mut self.usage.selected {
            ids.remove(&owner);
            if ids.len() == self.environments.len() {
                self.usage.selected = None;
            }
        }
        if matches!(self.screen, Screen::Usage | Screen::UsageAccount(_)) {
            self.usage.rebuild(&self.environments);
        }
    }

    fn load_usage(&mut self, refresh: bool) {
        let state = &mut self.usage;
        state.pull = None;
        if !refresh {
            state.readings.clear();
            state.content = None;
            state.scroll.reset(1);
        }
        state.zone = iana_time_zone::get_timezone()
            .map(Zone::Local)
            .unwrap_or(Zone::Utc);
        state.span = Some(data::make_window(
            state.days,
            now_ms(),
            state.days == 1,
            &state.zone,
        ));
        for env in &self.environments {
            if state.includes(env.id) {
                state.request(env, &self.commands, refresh);
            }
        }
        state.scroll.remeasure_items(0..1);
    }

    pub(super) fn receive_usage(
        &mut self,
        owner: Owner,
        generation: u64,
        result: Result<Box<UsageReport>, String>,
    ) {
        let state = &mut self.usage;
        if state.metric == Metric::Limits {
            return;
        }
        let Some((reading, refresh)) = state.reply(owner, generation) else {
            return;
        };
        match result {
            Err(message) => reading.error = Some(message),
            Ok(report) => {
                let retry = report.refreshing && !refresh;
                reading.summary = Some(Rc::from(report));
                if retry && let Some(env) = self.environments.iter().find(|e| e.id == owner) {
                    state.request(env, &self.commands, true);
                }
            }
        }
        state.rebuild(&self.environments);
    }

    pub(super) fn receive_limits(
        &mut self,
        owner: Owner,
        generation: u64,
        result: Result<Change, String>,
    ) {
        if self.usage.metric != Metric::Limits {
            return;
        }
        let Some(reading) = self
            .usage
            .readings
            .get_mut(&owner)
            .filter(|r| r.limits_generation == Some(generation))
        else {
            return;
        };
        match result {
            Err(message) => {
                reading.pending = None;
                reading.error = Some(message);
            }
            Ok(Change::Refreshed) => {
                reading.pending = None;
                self.usage.scroll.remeasure_items(0..1);
                return;
            }
            Ok(Change::Providers(providers)) => {
                if reading.limits.as_ref() == Some(&providers) {
                    return;
                }
                reading.limits = Some(providers);
            }
            Ok(Change::Sources(sources)) => {
                if reading.sources == sources {
                    return;
                }
                reading.sources = sources;
            }
        }
        self.usage.rebuild(&self.environments);
    }

    fn pull_usage(&mut self, event: &gpui::ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        use gpui::TouchPhase;
        if event.source != gpui::ScrollSource::Touch
            || self.usage.picker
            || self.screen != Screen::Usage
        {
            return;
        }
        let delta = event.delta.pixel_delta(px(20.)).y;
        let state = &mut self.usage;
        // Only a pull that began at the top can refresh. Momentum emits more
        // Moved events after Ended, so it cannot start a second pull.
        let distance = match event.touch_phase {
            TouchPhase::Started
                if !state.pending()
                    && self
                        .environments
                        .iter()
                        .any(|env| state.includes(env.id) && state.unavailable(env).is_none()) =>
            {
                delta
            }
            _ => {
                let Some(previous) = state.pull.take() else {
                    return;
                };
                previous + delta
            }
        };
        if distance > px(0.) && state.scroll.logical_scroll_top() == gpui::ListOffset::default() {
            match event.touch_phase {
                TouchPhase::Started | TouchPhase::Moved => state.pull = Some(distance),
                TouchPhase::Ended if distance >= PULL_TO_REFRESH => self.load_usage(true),
                _ => {}
            }
        }
        cx.notify();
    }

    pub(super) fn usage_screen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = &self.usage;
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(52.))
            .px(px(20.))
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.local("Usage")),
            )
            .when(!self.environments.is_empty(), |d| {
                d.child(self.usage_filter_button(cx))
            });
        let body = list(
            state.scroll.clone(),
            cx.processor(|this, index, _, cx| this.usage_item(index, cx).into_any_element()),
        )
        .w_full()
        .min_h_0()
        .flex_1()
        .pb(px(TAB_BAR_HEIGHT + 32.));
        div()
            .size_full()
            .bg(rgb(if state.metric == Metric::Limits {
                usage_limit_cards::BACKGROUND
            } else {
                BG
            }))
            .text_color(rgb(TEXT))
            .flex()
            .flex_col()
            .relative()
            .child(header)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .on_scroll(cx.listener(Self::pull_usage))
                    .when_some(
                        state.pull.filter(|distance| *distance >= px(32.)),
                        |d, distance| {
                            d.child(
                                div()
                                    .absolute()
                                    .top(px(10.))
                                    .w_full()
                                    .flex()
                                    .justify_center()
                                    .text_color(rgb(if distance >= PULL_TO_REFRESH {
                                        TEXT
                                    } else {
                                        MUTED
                                    }))
                                    .child(crate::icons::Icon::Refresh.render().size(px(20.))),
                            )
                        },
                    )
                    .child(
                        body.relative()
                            .top((state.pull.unwrap_or_default() * 0.55).min(px(50.))),
                    ),
            )
    }

    fn usage_item(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let state = &self.usage;
        if index > 0 {
            let row = index - 1;
            let content = match &state.content {
                Some(Content::Summary(report, by_tokens)) => {
                    let tokens = state.metric == Metric::Tokens;
                    let models = &report.merged.models;
                    let model = &models[if tokens { by_tokens[row] } else { row }];
                    usage_cards::model_row(model, tokens, row, models.len())
                }
                Some(Content::Limits(cards)) => {
                    div().w_full().pt(px(21.)).child(match &cards[row] {
                        LimitCard::Provider(pool) => usage_limit_cards::card(self, pool, cx),
                        LimitCard::Quota(source) => self.quota_card(source),
                        LimitCard::External(link) => self.external_usage_card(link, row),
                        LimitCard::Notices(notices) => div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(notices.iter().map(|s| notice(s))),
                    })
                }
                None => unreachable!("only the controls are present without a report"),
            };
            return div().w_full().min_w_0().px(px(17.5)).child(content);
        }
        // List items measure to their contents. Keep the controls at the viewport
        // width even when the only other child is a short loading message.
        let mut body = div()
            .w_full()
            .min_w_0()
            .px(px(17.5))
            .pt(px(14.))
            .flex()
            .flex_col()
            .gap(px(21.));
        body = body.child(
            segments(METRIC_HEIGHT).children(
                [
                    ("usage-cost-tab", "Cost", Metric::Cost),
                    ("usage-tokens-tab", "Tokens", Metric::Tokens),
                    ("usage-limits-tab", "Limits", Metric::Limits),
                ]
                .into_iter()
                .map(|(id, title, metric)| {
                    pill(
                        id.into(),
                        &self.local(title),
                        state.metric == metric,
                        METRIC_HEIGHT,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let old = this.usage.metric;
                        this.usage.metric = metric;
                        if old != metric {
                            this.usage.scroll.remeasure();
                        }
                        if old != metric && (old == Metric::Limits || metric == Metric::Limits) {
                            this.close_usage();
                            this.load_usage(false);
                        }
                        cx.notify();
                    }))
                }),
            ),
        );
        if state.metric != Metric::Limits {
            body = body.child(
                segments(PERIOD_HEIGHT).children(
                    [(1, "24h"), (7, "7d"), (30, "30d"), (90, "90d")]
                        .into_iter()
                        .map(|(days, title)| {
                            pill(
                                format!("usage-days-{days}"),
                                &self.local(title),
                                days == state.days,
                                PERIOD_HEIGHT,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if this.usage.days != days {
                                        this.usage.days = days;
                                        this.load_usage(false);
                                        cx.notify();
                                    }
                                },
                            ))
                        }),
                ),
            );
        }
        if state.pending() {
            body = body.child(notice(&self.local(if state.metric == Metric::Limits {
                "Checking provider limits…"
            } else if state.content.is_some() {
                "Updating usage…"
            } else {
                "Scanning provider transcripts…"
            })));
        }
        if state.readings.is_empty() {
            body = body.child(notice(&self.local(if self.environments.is_empty() {
                "Connect an environment to see usage."
            } else if state.metric == Metric::Limits {
                "Select an environment to see limits."
            } else {
                "Select an environment to see usage."
            })));
        }
        for env in &self.environments {
            if let Some(message) = state.readings.get(&env.id).and_then(|r| r.error.as_deref()) {
                let mut text = self.local(message);
                if state.readings.len() > 1 {
                    text = format!("{}: {text}", thread_filters::name(env));
                }
                body = body.child(notice(&text).debug_selector(|| "usage-message".into()));
            }
        }
        match &state.content {
            Some(Content::Summary(report, _)) => {
                body = body.children(report.notices.iter().map(|text| notice(text)));
                if let Some(span) = &state.span {
                    body = body.child(usage_cards::cards(
                        &report.merged,
                        state.metric,
                        span,
                        &state.zone,
                    ));
                }
            }
            Some(Content::Limits(cards))
                if cards.is_empty()
                    && !state.pending()
                    && state
                        .readings
                        .values()
                        .all(|reading| reading.error.is_none()) =>
            {
                body = body.child(notice(&self.local(
                    "No provider on the selected environments reports subscription limits.",
                )));
            }
            Some(Content::Limits(_)) | None => {}
        }
        body
    }
}

fn notice(message: &str) -> Div {
    div()
        .flex_none()
        .text_color(rgb(MUTED))
        .text_size(px(14.))
        .line_height(px(20.))
        .child(message.to_owned())
}

const METRIC_HEIGHT: f32 = 36.;
const PERIOD_HEIGHT: f32 = 32.;

fn segments(height: f32) -> Div {
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .h(px(44.))
        .my(px((height - 44.) / 2.))
        .px(px(2.))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px((44. - height) / 2.))
                .h(px(height))
                .bg(rgb(0x2d2d30))
                .rounded_full(),
        )
}

fn pill(id: String, title: &str, selected: bool, height: f32) -> gpui::Stateful<Div> {
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .role(gpui::Role::Tab)
        .aria_selected(selected)
        .flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .items_center()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w_full()
                .h(px(height - 4.))
                .rounded_full()
                .text_size(px(13.))
                .text_color(rgb(0xc4c4c9))
                .when(selected, |d| {
                    d.bg(rgb(0x4b4b4e))
                        .text_color(rgb(TEXT))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .child(title.to_owned()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use crate::provider_limits::decode_change;
    use serde_json::json;

    #[gpui::test]
    fn usage_quota_and_dashboard_cards_follow_selected_servers(cx: &mut gpui::TestAppContext) {
        let (commands, calls) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(320.), px(720.)));
            let mut app = App::new(commands, window, cx);
            for id in [1, 2] {
                app.environments
                    .push(Environment::new(id, format!("https://{id}.test")));
                app.apply(
                    id,
                    Update::Connected(Access {
                        epoch: id,
                        read: true,
                        ..Default::default()
                    }),
                    cx,
                );
            }
            app.screen = Screen::List;
            app.usage.metric = Metric::Limits;
            app
        });
        draw(cx);
        tap(cx, "usage");
        let dashboard = "https://provider.test/dashboard#usage";
        let provider = |url: &str, status: &str| {
            json!({
                "instanceId":"team","driver":"opencode","status":"ready","enabled":true,"installed":true,
                "auth":{"status":status},"usageLimits":{"windows":[],
                    "externalUsage":{"label":"Team","url":url},
                    "unavailable":{"reason":"unsupported","message":"Check the dashboard."}}
            })
        };
        let snapshot = json!({"type":"snapshot","config":{"providers":[
            provider(dashboard, "authenticated"),
            provider("file:///example", "authenticated"),
            provider("https://other.test", "unauthenticated")
        ]}});
        view.update(cx, |app, cx| {
            for _ in 0..2 {
                let (owner, Command::Limits { generation, .. }) = calls.try_recv().unwrap() else {
                    panic!("expected a limits subscription")
                };
                let source = json!({"type":"usageLimitSourcesUpdated","payload":{"sources":[{
                    "kind":"http","id":"quota","label":"Shared","endpoint":"https://quota.test/team",
                    "checkedAt":format!("2026-01-0{owner}T00:00:00Z"),"accounts":[],
                    "quotaAccounts":[{"id":"one","label":"Custom","windows":[{
                        "id":"week","kind":"weekly","label":"Weekly allowance for a shared account",
                        "usedPercent":owner*25,"resetsAt":"2030-01-01T00:00:00Z"
                    }]}]
                }]}});
                for value in [&source, &snapshot] {
                    app.apply(owner, Update::Limits(generation, Ok(decode_change(owner, value).unwrap())), cx);
                }
                app.apply(owner, Update::Limits(generation, Ok(Change::Refreshed)), cx);
            }
            let Some(Content::Limits(cards)) = &app.usage.content else { panic!() };
            let [LimitCard::Quota(quota),LimitCard::External(link)] = cards.as_slice() else {panic!("expected one quota source and one dashboard")};
            assert_eq!(quota.accounts[0].windows[0].remaining_percent(),50);
            assert_eq!(link.accounts, ["team on 1.test","team on 2.test"]);
        });
        draw(cx);
        let quota = cx.debug_bounds("usage-quota-card").unwrap();
        let link = cx.debug_bounds("usage-manage").unwrap();
        assert!(quota.bottom() <= link.top() && quota.right() < px(320.));
        assert!(
            link.size.height >= px(44.) && link.bottom() < cx.debug_bounds("usage").unwrap().top()
        );
        tap(cx, "usage-manage");
        assert_eq!(cx.opened_url().as_deref(), Some(dashboard));
        tap(cx, "usage-server");
        tap(cx, "usage-server-2");
        view.update(cx, |app, _| {
            let Some(Content::Limits(cards)) = &app.usage.content else {
                panic!()
            };
            let [LimitCard::Quota(quota), LimitCard::External(link)] = cards.as_slice() else {
                panic!()
            };
            let left = quota.accounts[0].windows[0].remaining_percent();
            assert_eq!(link.accounts, ["team on 1.test"]);
            assert_eq!(app.usage_display().summary(app, left), "75% left");
            app.settings.prefs.usage_limits_show_used = true;
            assert_eq!(app.usage_display().summary(app, left), "25% used");
            app.settings.prefs = serde_json::from_value(json!({
                "language": "es", "usage_limits_show_used": true
            }))
            .unwrap();
            assert_eq!(app.usage_display().summary(app, left), "25% usado");
        });
    }

    #[gpui::test]
    fn usage_limits_keep_all_source_pools_after_refresh_and_scroll_to_the_last_account(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, calls) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(375.), px(812.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.apply(
                1,
                Update::Connected(Access {
                    epoch: 1,
                    read: true,
                    ..Default::default()
                }),
                cx,
            );
            app.screen = Screen::List;
            app
        });
        draw(cx);
        tap(cx, "usage");
        tap(cx, "usage-limits-tab");
        let (1, Command::Limits { generation, .. }) = calls.try_recv().unwrap() else {
            panic!("expected a limits request");
        };
        let weekly = json!({"kind":"weekly","id":"seven_day","label":"Weekly","usedPercent":30});
        let windows = (0..6)
            .map(|i| {
                json!({
                    "id":format!("gemini-{i}"),"label":"Weekly","kind":"weekly","usedPercent":50
                })
            })
            .collect::<Vec<_>>();
        let snapshot = json!({"type":"snapshot","config":{"providers":[{
            "driver":"antigravity","instanceId":"a","status":"ready","enabled":true,"installed":true,
            "usageLimits":{"windows":windows}
        }]}});
        let mut accounts = vec![];
        for (driver, count) in [("claudeAgent", 2), ("codex", 6), ("grok", 2)] {
            for i in 0..count {
                let mut windows = vec![weekly.clone()];
                if driver == "claudeAgent" {
                    windows
                        .push(json!({"kind":"other","id":"fable","label":"Fable","usedPercent":0}));
                    if i == 0 {
                        windows.push(json!({"kind":"session","id":"five_hour","label":"Session","usedPercent":2}));
                    }
                }
                accounts.push(json!({"id":format!("{driver}-{i}"),"driver":driver,"usageLimits":{"windows":windows}}));
            }
        }
        let sources = json!({"type":"usageLimitSourcesUpdated","payload":{"sources":[{"id":"hub","accounts":accounts}]}});
        view.update(cx, |app, cx| {
            for event in [&snapshot, &sources] {
                app.apply(
                    1,
                    Update::Limits(generation, Ok(decode_change(1, event).unwrap())),
                    cx,
                );
            }
            app.apply(1, Update::Limits(generation, Ok(Change::Refreshed)), cx);
            let mut next = snapshot.clone();
            next["config"]["providers"][0]["usageLimits"]["windows"][0]["usedPercent"] = json!(22);
            app.apply(
                1,
                Update::Limits(generation, Ok(decode_change(1, &next).unwrap())),
                cx,
            );
            let Some(Content::Limits(cards)) = &app.usage.content else {
                panic!("limits unavailable")
            };
            let pools = cards.iter().filter_map(LimitCard::pool).collect::<Vec<_>>();
            assert_eq!(
                pools
                    .iter()
                    .map(|p| (p.driver.as_str(), p.accounts.len(), p.windows.len()))
                    .collect::<Vec<_>>(),
                [
                    ("antigravity", 1, 6),
                    ("claudeAgent", 2, 3),
                    ("codex", 6, 1),
                    ("grok", 2, 1)
                ]
            );
            assert_eq!(pools[1].windows[0].members.len(), 1);
            assert_eq!(pools[2].windows[0].remaining_percent, 70);
            assert!(!app.usage.pending());
        });
        draw(cx);
        for (i, selector) in [
            "usage-limit-pool-antigravity",
            "usage-limit-pool-claudeAgent",
            "usage-limit-pool-codex",
        ]
        .iter()
        .enumerate()
        {
            view.update(cx, |app, cx| {
                app.usage.scroll.scroll_to(gpui::ListOffset {
                    item_ix: i + 1,
                    ..Default::default()
                });
                cx.notify();
            });
            draw(cx);
            let bounds = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("missing {selector}"));
            assert!(
                bounds.right() <= px(375.) && bounds.size.height > px(300.),
                "{selector} {bounds:?}"
            );
            if *selector == "usage-limit-pool-claudeAgent" {
                let hidden = json!({"type":"providerStatuses","payload":{"providers":[]}});
                for event in [&hidden, &snapshot] {
                    view.update(cx, |app, cx| {
                        app.apply(
                            1,
                            Update::Limits(generation, Ok(decode_change(1, event).unwrap())),
                            cx,
                        );
                    });
                    draw(cx);
                    assert_eq!(cx.debug_bounds(selector).unwrap().top(), bounds.top());
                }
            }
        }
        view.update(cx, |app, cx| {
            app.usage.scroll.scroll_to_end();
            cx.notify();
        });
        draw(cx);
        let last = cx.debug_bounds("usage-limit-pool-grok").unwrap();
        let dock = cx.debug_bounds("usage").unwrap();
        assert!(
            last.bottom() <= dock.top() && last.top() > px(0.),
            "{last:?} {dock:?}"
        );
        // Hit the middle of the last account row through the actual list.
        cx.simulate_click(
            gpui::point(last.center().x, last.bottom() - px(36.)),
            gpui::Modifiers::default(),
        );
        draw(cx);
        crate::app::tests::advance_motion(cx, 300);
        assert!(
            cx.debug_bounds("usage-account-detail").is_some(),
            "tapping an account should open its detail page"
        );
        view.update(cx, |app, cx| {
            app.apply(
                1,
                Update::Limits(generation, Ok(Change::Sources(Sources::default()))),
                cx,
            );
            assert_eq!(app.usage.scroll.item_count(), 2);
        });
        draw(cx);
        assert!(cx.debug_bounds("usage-account-unavailable").is_some());
        tap(cx, "usage-account-back");
        tap(cx, "threads-tab");
        assert!(matches!(
            calls.try_recv(),
            Ok((1, Command::Usage { span: None, .. }))
        ));
    }
}
