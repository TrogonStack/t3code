use super::*;
use crate::net::{CLIENT_BEHIND, SERVER_BEHIND, UsageRead, UsageReport};
use crate::provider_limits::{Change, Sources, quotas};
use crate::usage_data::{self as data, Metric, Window as Span, Zone};
use crate::usage_limits::{self as limits, Native};
use gpui::Div;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

mod access;
mod account;
mod menu;
pub(super) mod parts;
mod progress;
pub(super) mod view;
pub(super) use account::Selection;
pub(super) use view::{Ease, pull_spokes, refresh_color, refresh_fade};

const PULL_TO_REFRESH: gpui::Pixels = px(72.);
const RECENT: Duration = Duration::from_secs(120);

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
    access: access::State,
    account: account::Detail,
    motion: view::Motion,
    pub(super) scroll: ListState,
}

#[derive(Clone, Copy)]
struct Pending {
    generation: u64,
    read: UsageRead,
    wait: bool,
}

struct Saved {
    span: Span,
    report: Option<Rc<UsageReport>>,
    settled_at: Option<Instant>,
}

#[derive(Default)]
struct Reading {
    pending: Option<Pending>,
    error: Option<String>,
    summaries: BTreeMap<u32, Saved>,
    limits_generation: Option<u64>,
    // The flag tells a pull to refresh from an automatic one.
    limits_pending: Option<bool>,
    limits_failed: bool,
    limits: Option<Vec<Native>>,
    sources: Sources,
}

impl Reading {
    fn saved(&self, days: u32, span: Option<&Span>) -> Option<&Saved> {
        let span = span?;
        // A 24 hour window moves every minute. Its last totals stay until the next reply.
        self.summaries
            .get(&days)
            .filter(|saved| saved.span == *span || (span.hourly && saved.span.hourly))
    }

    fn report(&self, days: u32, span: Option<&Span>) -> Option<&Rc<UsageReport>> {
        self.saved(days, span)?.report.as_ref()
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
            metric: Metric::Limits,
            days: 30,
            zone: Zone::Utc,
            span: None,
            picker: false,
            pull: None,
            content: None,
            access: access::State::default(),
            account: account::Detail::default(),
            motion: view::Motion::default(),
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

    fn reading(&self, owner: Owner) -> Option<&Reading> {
        self.readings.get(&owner)
    }

    fn report(&self, owner: Owner) -> Option<&Rc<UsageReport>> {
        self.reading(owner)?.report(self.days, self.span.as_ref())
    }

    fn natives(&self, env: &Environment) -> Vec<Native> {
        if let Some(live) = self.reading(env.id).and_then(|r| r.limits.clone()) {
            return live;
        }
        let mut natives = env
            .info
            .as_ref()
            .map(|info| info.limits.clone())
            .unwrap_or_default();
        for native in &mut natives {
            native.instance_id = format!("{}:{}", env.id, native.instance_id);
        }
        natives
    }

    fn refreshing(&self) -> bool {
        self.readings.values().any(|reading| {
            reading.limits_pending == Some(true)
                || reading
                    .pending
                    .is_some_and(|pending| pending.read == UsageRead::Fresh)
        })
    }

    fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    fn request(&mut self, env: &Environment, commands: &Sender<(Owner, Command)>, refresh: bool) {
        self.readings.entry(env.id).or_default();
        if env.status != Status::Connected {
            return;
        }
        if self.metric == Metric::Limits && env.access.read {
            self.watch_limits(env, commands, refresh);
        }
        if !env.access.diagnostics || (refresh && self.metric == Metric::Limits) {
            return;
        }
        let reading = &self.readings[&env.id];
        let saved = reading.saved(self.days, self.span.as_ref());
        if !refresh
            && (reading.pending.is_some()
                || saved
                    .and_then(|saved| saved.settled_at)
                    .is_some_and(|at| at.elapsed() < RECENT))
        {
            return;
        }
        let read = if refresh {
            UsageRead::Fresh
        } else if saved.is_none_or(|saved| saved.report.is_none()) {
            UsageRead::Provisional
        } else {
            UsageRead::Recent
        };
        self.ask(env, commands, read, false);
    }

    fn watch_limits(
        &mut self,
        env: &Environment,
        commands: &Sender<(Owner, Command)>,
        fresh: bool,
    ) {
        // Pull-to-refresh reuses the active subscription, including changes already
        // in transit. A new selection or connection gets a new generation.
        let generation = self.readings[&env.id]
            .limits_generation
            .unwrap_or_else(|| self.next_generation());
        let command = Command::Limits {
            generation,
            epoch: env.access.epoch,
            fresh,
        };
        let sent = commands.try_send((env.id, command)).is_ok();
        let reading = self.readings.entry(env.id).or_default();
        if sent {
            reading.limits_generation = Some(generation);
            reading.limits_pending = Some(fresh);
        } else {
            reading.limits_failed = true;
        }
    }

    fn ask(
        &mut self,
        env: &Environment,
        commands: &Sender<(Owner, Command)>,
        read: UsageRead,
        wait: bool,
    ) {
        let generation = self.next_generation();
        let command = Command::Usage {
            generation,
            epoch: env.access.epoch,
            span: self.span.clone(),
            read,
            await_refresh: wait,
        };
        let sent = commands.try_send((env.id, command)).is_ok();
        let reading = self.readings.entry(env.id).or_default();
        reading.pending = sent.then_some(Pending {
            generation,
            read,
            wait,
        });
        reading.error = (!sent).then(|| "Unable to reach this server.".into());
    }

    fn cancel(&mut self, env: &Environment, commands: &Sender<(Owner, Command)>) {
        let Some(reading) = self.readings.get_mut(&env.id) else {
            return;
        };
        let pending = reading.pending.take().map(|pending| pending.generation);
        let limits = reading.limits_generation.take();
        reading.limits_pending = None;
        // One command ends both the totals and the limits of this environment.
        if let Some(generation) = pending.or(limits) {
            let _ = commands.try_send((
                env.id,
                Command::Usage {
                    generation,
                    epoch: env.access.epoch,
                    span: None,
                    read: UsageRead::Recent,
                    await_refresh: false,
                },
            ));
        }
    }

    // Shows what an earlier launch saved for this window until the server answers.
    fn restore(&mut self, env: &Environment) {
        let Some(span) = &self.span else { return };
        let reading = self.readings.entry(env.id).or_default();
        if reading.saved(self.days, Some(span)).is_none() {
            reading.summaries.insert(
                self.days,
                Saved {
                    span: span.clone(),
                    report: crate::saved_usage::load(&env.base, span).map(Rc::new),
                    settled_at: None,
                },
            );
        }
    }

    fn show_limits(&mut self, cards: Vec<LimitCard>) {
        let mut top = self.scroll.logical_scroll_top();
        let (listed, previous) = match &self.content {
            Some(Content::Limits(cards)) => (true, cards.as_slice()),
            _ => (false, [].as_slice()),
        };
        if listed
            && previous.len() == cards.len()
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
        self.content = Some(Content::Limits(cards));
    }

    fn show_summary(&mut self, report: Option<Rc<UsageReport>>) {
        let top = self.scroll.logical_scroll_top();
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

impl App {
    fn usage_environments(&self) -> impl Iterator<Item = &Environment> {
        self.environments
            .iter()
            .filter(|env| self.usage.includes(env.id))
    }

    fn rebuild_usage(&mut self) {
        if self.usage.metric == Metric::Limits {
            let cards = self.limit_cards();
            self.usage.show_limits(cards);
        } else {
            let report = self.usage_totals();
            self.usage.show_summary(report);
        }
    }

    fn usage_totals(&self) -> Option<Rc<UsageReport>> {
        let reports: Vec<_> = self
            .usage_environments()
            .filter_map(|env| Some((thread_filters::name(env), self.usage.report(env.id)?)))
            .collect();
        match reports.as_slice() {
            [] => None,
            [(_, report)] => Some(Rc::clone(report)),
            _ => {
                let inputs: Vec<_> = reports
                    .iter()
                    .map(|(name, report)| (*name, report.as_ref()))
                    .collect();
                Some(Rc::new(UsageReport::combine(&inputs)))
            }
        }
    }

    fn limit_cards(&self) -> Vec<LimitCard> {
        let environments: Vec<_> = self.usage_environments().collect();
        let several = environments.len() > 1;
        let mut providers = Vec::new();
        let mut sources = Vec::new();
        let mut notices = Vec::new();
        let mut failed = Vec::new();
        for env in &environments {
            let name = thread_filters::name(env);
            let native = self.usage.natives(env);
            let mut messages = limits::collect_notices(&native);
            if env.status == Status::Connected && !env.access.read {
                messages.push(self.local("This connection cannot read provider limits."));
            }
            if let Some(reading) = self.usage.reading(env.id) {
                messages.extend(reading.sources.notices.iter().cloned());
                sources.extend_from_slice(&reading.sources.accounts);
                if reading.limits_failed {
                    failed.push(name);
                }
            }
            notices.extend(messages.into_iter().map(|text| {
                if several {
                    format!("{name}: {text}")
                } else {
                    text
                }
            }));
            providers.extend(native);
        }
        if !failed.is_empty() {
            notices.push(
                self.local("{labels} could not refresh limits. Showing the last known values.")
                    .replace("{labels}", &failed.join(", ")),
            );
        }
        let quotas = quotas::collect(
            environments.len(),
            environments.iter().flat_map(|env| {
                let name = thread_filters::name(env);
                self.usage
                    .reading(env.id)
                    .into_iter()
                    .flat_map(|reading| &reading.sources.quotas)
                    .map(move |quota| (name, quota))
            }),
        );
        let accounts = limits::collect_accounts_with_sources(&providers, &sources);
        quotas
            .into_iter()
            .map(LimitCard::Quota)
            .chain(
                limits::collect_pools(&accounts, now_ms())
                    .into_iter()
                    .map(LimitCard::Provider),
            )
            .chain(
                self.usage_links(&providers)
                    .into_iter()
                    .filter(|link| usage_limit_cards::web_link(&link.url))
                    .map(LimitCard::External),
            )
            .chain((!notices.is_empty()).then_some(LimitCard::Notices(notices)))
            .collect()
    }

    fn usage_links(&self, providers: &[Native]) -> Vec<limits::Link> {
        limits::collect_external_links_by(providers, |provider| {
            let Some((owner, id)) = account::instance(&provider.instance_id) else {
                return provider.driver.clone();
            };
            let account = provider.display_name.as_deref().unwrap_or(id);
            let name = self
                .environments
                .iter()
                .find(|env| env.id == owner)
                .map(thread_filters::name)
                .unwrap_or_default();
            format!("{account} on {name}")
        })
    }

    pub(super) fn open_usage(&mut self) {
        self.load_usage(false);
    }

    fn cancel_usage(&mut self) {
        for env in &self.environments {
            self.usage.cancel(env, &self.commands);
        }
    }

    pub(super) fn close_usage(&mut self) {
        self.cancel_usage();
        let state = &mut self.usage;
        for reading in state.readings.values_mut() {
            reading.limits_failed = false;
        }
        state.picker = false;
        state.pull = None;
        state.content = None;
        state.motion = view::Motion::default();
        state.scroll.reset(1);
    }

    pub(super) fn usage_connection_changed(&mut self, owner: Owner) {
        self.usage.account.disconnected(owner);
        if let Some(reading) = self.usage.readings.get_mut(&owner) {
            reading.pending = None;
            reading.limits_pending = None;
            reading.limits_generation = None;
            reading.error = None;
        }
        if !matches!(self.screen, Screen::Usage | Screen::UsageAccount(_))
            || !self.usage.includes(owner)
        {
            return;
        }
        if let Some(env) = self.environments.iter().find(|env| env.id == owner) {
            self.usage.restore(env);
            self.usage.request(env, &self.commands, false);
        }
        self.rebuild_usage();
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
            self.rebuild_usage();
        }
    }

    fn load_usage(&mut self, refresh: bool) {
        let state = &mut self.usage;
        state.pull = None;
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
                state.restore(env);
                state.request(env, &self.commands, refresh);
            }
        }
        self.rebuild_usage();
    }

    #[cfg(all(test, target_os = "macos", feature = "headless-screenshots"))]
    pub(super) fn usage_generation(&self, owner: Owner) -> u64 {
        let reading = &self.usage.readings[&owner];
        reading.pending.expect("a usage read").generation
    }

    pub(super) fn receive_usage(
        &mut self,
        owner: Owner,
        generation: u64,
        result: Result<Box<UsageReport>, String>,
    ) {
        let state = &mut self.usage;
        let Some(env) = self.environments.iter().find(|env| env.id == owner) else {
            return;
        };
        let Some(reading) = state.readings.get_mut(&owner) else {
            return;
        };
        let Some(pending) = reading.pending.filter(|p| p.generation == generation) else {
            return;
        };
        reading.pending = None;
        // The server answers with what it has first, then reads the logs that changed,
        // and is only asked to wait for them when some are still being read.
        let next = match result {
            Ok(report) => {
                let settled = report.updating.is_empty();
                if let Some(span) = state.span.clone() {
                    reading.summaries.insert(
                        state.days,
                        Saved {
                            span,
                            settled_at: settled.then(Instant::now),
                            report: Some(Rc::from(report)),
                        },
                    );
                }
                match pending.read {
                    _ if settled || pending.wait => None,
                    UsageRead::Provisional => Some((UsageRead::Recent, false)),
                    read => Some((read, true)),
                }
            }
            Err(message) if message == SERVER_BEHIND || message == CLIENT_BEHIND => {
                reading.summaries.remove(&state.days);
                reading.error = Some(message);
                None
            }
            Err(_) if pending.read == UsageRead::Provisional => Some((UsageRead::Recent, false)),
            Err(_) if pending.wait => None,
            Err(message) => {
                reading.error = Some(message);
                None
            }
        };
        if let Some((read, wait)) = next {
            state.ask(env, &self.commands, read, wait);
        }
        self.rebuild_usage();
    }

    pub(super) fn receive_limits(
        &mut self,
        owner: Owner,
        generation: u64,
        result: Result<Change, String>,
    ) {
        let Some(reading) = self
            .usage
            .readings
            .get_mut(&owner)
            .filter(|r| r.limits_generation == Some(generation))
        else {
            return;
        };
        match result {
            Err(_) => {
                reading.limits_pending = None;
                reading.limits_failed = true;
            }
            Ok(Change::Refreshed) => {
                reading.limits_pending = None;
                reading.limits_failed = false;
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
        self.rebuild_usage();
    }

    fn pull_usage(&mut self, event: &gpui::ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        use gpui::TouchPhase;
        if event.source != gpui::ScrollSource::Touch
            || self.usage.picker
            || self.screen != Screen::Usage
        {
            return;
        }
        let delta = event
            .delta
            .pixel_delta(px(20.), self.usage.scroll.viewport_bounds().size)
            .y;
        let available = !self.usage.refreshing()
            && self.usage_environments().any(|env| {
                env.status == Status::Connected
                    && (self.usage.metric == Metric::Limits || env.access.diagnostics)
            });
        let state = &mut self.usage;
        // Only a pull that began at the top can refresh. Momentum emits more
        // Moved events after Ended, so it cannot start a second pull.
        let distance = match event.touch_phase {
            TouchPhase::Started if available => delta,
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

    fn show_usage_metric(&mut self, metric: Metric, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.usage.metric, metric);
        if old == metric {
            return;
        }
        if old == Metric::Limits || metric == Metric::Limits {
            self.usage
                .motion
                .switch_view(cx.background_executor().now());
            self.usage.scroll.scroll_to(Default::default());
            self.load_usage(false);
        } else {
            self.usage.scroll.remeasure();
        }
        cx.notify();
    }

    fn show_usage_days(&mut self, days: u32, cx: &mut Context<Self>) {
        if self.usage.days != days {
            self.usage.days = days;
            for reading in self.usage.readings.values_mut() {
                reading.pending = None;
                reading.error = None;
            }
            self.load_usage(false);
            cx.notify();
        }
    }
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
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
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
            link.size.height >= px(38.) && link.bottom() < cx.debug_bounds("usage").unwrap().top()
        );
        tap(cx, "usage-manage");
        assert_eq!(cx.platform().opened_url().as_deref(), Some(dashboard));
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
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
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
            assert!(!app.usage.refreshing());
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
