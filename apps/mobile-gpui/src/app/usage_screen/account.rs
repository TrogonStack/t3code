use super::parts::{GAP, card, column, small, text};
use super::*;
use crate::icons::provider_sized;
use crate::usage::Kind;
use limits::{Account, Origin, PoolWindow};
use usage_limit_cards::branding;

mod reset;

// Pool order follows the next reset. Retain the account and pooled window identity,
// never a position in the bar, and resolve it against every live snapshot.
#[derive(PartialEq)]
pub(in crate::app) struct Selection {
    key: String,
    driver: String,
    login: Option<String>,
    workspace: Option<String>,
    window: String,
    kind: Kind,
}

struct Report<'a> {
    account: &'a Account,
    window: &'a crate::usage::Window,
    restores: Option<i64>,
}

impl Selection {
    pub(in crate::app) fn new(account: &Account, window: &PoolWindow) -> Self {
        Self {
            key: account.key.clone(),
            driver: account.driver.clone(),
            login: account
                .email
                .as_deref()
                .map(|email| email.trim().to_lowercase())
                .or_else(|| account.limits.fingerprint.clone()),
            // Source keys already include the workspace. Native instance IDs can be reused.
            workspace: match account.origins.first() {
                Some(Origin::Instance { workspace_id, .. }) => workspace_id.clone(),
                _ => None,
            },
            window: window.id.clone(),
            kind: window.kind,
        }
    }

    fn report<'a>(&self, state: &'a State) -> Option<Report<'a>> {
        let Content::Limits(cards) = state.content.as_ref()? else {
            return None;
        };
        let pool = cards
            .iter()
            .filter_map(LimitCard::pool)
            .find(|pool| pool.driver == self.driver)?;
        let window = pool
            .windows
            .iter()
            .find(|w| w.id == self.window && w.kind == self.kind)?;
        let (index, member) = window.members.iter().enumerate().find(|(_, member)| {
            let account = &pool.accounts[member.account];
            account.key == self.key && Self::new(account, window) == *self
        })?;
        Some(Report {
            account: &pool.accounts[member.account],
            window: &member.window,
            restores: window
                .reset_of(index)
                .map(|r| r.restores_percent)
                .filter(|p| *p > 0),
        })
    }
}

#[derive(Default)]
pub(super) struct Detail {
    revealed: bool,
    reset: reset::State,
}

impl Detail {
    pub(super) fn disconnected(&mut self, owner: Owner) {
        self.revealed = false;
        self.reset.disconnected(owner);
    }
}

fn group(p: &appearance::Palette) -> Div {
    card(p).gap(px(GAP)).p(px(14.))
}

pub(super) fn instance(id: &str) -> Option<(Owner, &str)> {
    let (owner, id) = id.split_once(':')?;
    Some((owner.parse().ok()?, id))
}

impl App {
    pub(in crate::app) fn open_usage_account(
        &mut self,
        selection: Rc<Selection>,
        cx: &mut Context<Self>,
    ) {
        if self.screen != Screen::Usage
            || self.usage.picker
            || selection.report(&self.usage).is_none()
        {
            return;
        }
        self.usage.pull = None;
        self.usage.account = Detail::default();
        self.show_screen(Screen::UsageAccount(selection), cx);
        cx.notify();
    }

    pub(in crate::app) fn leave_usage_account(&mut self) {
        self.usage.account = Detail::default();
        self.screen = Screen::Usage;
    }

    fn account_origin(&self, account: &Account) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let mut signed_in = BTreeSet::new();
        let mut source = None;
        for origin in &account.origins {
            match origin {
                Origin::Instance { id, .. } => {
                    if let Some((owner, _)) = instance(id) {
                        signed_in.insert(owner);
                    }
                }
                Origin::Source { owner, label, .. } if source.is_none() => {
                    source = Some((*owner, label))
                }
                _ => {}
            }
        }
        let card = group(&p)
            .gap(px(7.))
            .debug_selector(|| "usage-account-origin".into());
        if signed_in.is_empty()
            && let Some((owner, source)) = source
        {
            let name = self
                .environments
                .iter()
                .find(|env| env.id == owner)
                .map(thread_filters::name);
            let caption = match name {
                Some(name) if self.usage_environments().count() > 1 => format!("{name} · {source}"),
                _ => source.clone(),
            };
            return card
                .child(small(self.local("Source"), p.text).font_weight(crate::MEDIUM))
                .child(small(caption, p.muted));
        }
        card.child(small(self.local("Signed in"), p.text).font_weight(crate::MEDIUM))
            .children(
                self.environments
                    .iter()
                    .filter(|e| signed_in.contains(&e.id))
                    .map(|e| small(thread_filters::name(e).to_owned(), p.muted)),
            )
    }

    fn account_body(&self, report: Report<'_>, cx: &Context<Self>) -> Div {
        let Report {
            account,
            window,
            restores,
        } = report;
        let p = self.settings.prefs.appearance.palette();
        let (name, mark, _) = branding(&account.driver, &p);
        let shown = self.usage.account.revealed;
        let identity = column()
            .gap(px(7.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(provider_sized(mark, p.light, 24.))
                    .child(
                        text(
                            account
                                .display_name
                                .clone()
                                .unwrap_or_else(|| name.to_owned()),
                            21.,
                            28.,
                        )
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::BOLD),
                    ),
            )
            .when_some(account.email.as_ref(), |d, email| {
                d.child(
                    div()
                        .id("usage-account-email")
                        .debug_selector(|| "usage-account-email".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local(if shown {
                            "Hide account email"
                        } else {
                            "Reveal account email"
                        }))
                        .min_h(px(44.))
                        .flex()
                        .items_center()
                        .child(small(
                            if shown {
                                email.clone()
                            } else {
                                "••••••@••••••".to_owned()
                            },
                            p.muted,
                        ))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.usage.account.revealed = !app.usage.account.revealed;
                            cx.notify();
                        })),
                )
            })
            .children(account.plan.clone().map(|plan| small(plan, p.muted)));

        let mode = self.usage_display();
        let allowance = group(&p)
            .debug_selector(|| "usage-account-allowance".into())
            .child(small(window.label.clone(), p.text).font_weight(crate::MEDIUM))
            .child(
                div()
                    .text_size(px(30.))
                    .line_height(px(36.))
                    .font_weight(FontWeight::BOLD)
                    .child(mode.summary(self, window.remaining_percent())),
            )
            .children(window.resets_at.map(|at| {
                let time = data::format_date_time_medium(at, &self.usage.zone);
                let time = match time.rsplit_once(", ") {
                    Some((date, clock)) => format!("{date} at {clock}"),
                    None => time,
                };
                small(
                    self.local("Resets {time}").replace("{time}", &time),
                    p.muted,
                )
            }))
            .children(window.pace_remaining_percent(now_ms()).map(|pace| {
                let label = match mode {
                    usage_limit_cards::Display::Left => self
                        .local("Even pace: {evenPace}% left by now")
                        .replace("{evenPace}", &pace.to_string()),
                    usage_limit_cards::Display::Used => self
                        .local("Even pace: {elapsed}% used by now")
                        .replace("{elapsed}", &mode.percent(pace).to_string()),
                };
                small(label, p.muted)
            }))
            .children(restores.map(|share| {
                small(
                    self.local("Restores {percent}% of the pool")
                        .replace("{percent}", &share.to_string()),
                    p.muted,
                )
            }));
        column()
            .gap(px(17.5))
            .child(identity)
            .child(allowance)
            .child(self.account_origin(account))
            .children(
                self.account_credits(account, cx)
                    .or_else(|| self.reset_status()),
            )
    }

    pub(in crate::app) fn usage_account_screen(
        &self,
        selection: &Selection,
        glass: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let safe = motion::safe_area(window, cx);
        let header = div()
            .flex()
            .items_center()
            .flex_none()
            .px(px(20.))
            .gap_2()
            .h(px(44.))
            .mb(px(32. / 3.))
            .mt(safe.top)
            .child(self.glass_back_button("usage-account-back", "Back", glass, cx))
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .text_size(px(18.))
                    .font_weight(crate::HEAVY)
                    .text_color(rgb(p.label()))
                    .child(self.local("Account")),
            )
            .child(div().w(px(44.)));
        let body = match selection.report(&self.usage) {
            Some(report) => self.account_body(report, cx),
            None => column()
                .gap(px(17.5))
                .child(
                    div()
                        .text_color(rgb(p.muted))
                        .child(self.local(
                            "This account is no longer reporting limits on the selected environments.",
                        ))
                    .debug_selector(|| "usage-account-unavailable".into()),
                )
                .children(self.reset_status()),
        };
        column()
            .size_full()
            .bg(rgb(p.bg))
            .text_color(rgb(p.text))
            .text_size(px(16.))
            .line_height(px(23.))
            .debug_selector(|| "usage-account-detail".into())
            .child(header)
            .child(
                div()
                    .id("usage-account-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .px(px(17.5))
                    .pt(px(17.5))
                    .pb(safe.bottom + px(21.))
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use crate::net::ResetCreditInput;
    use crate::provider_limits::decode_change;
    use serde_json::json;

    #[gpui::test]
    fn usage_account_follows_the_selected_login_and_confirms_only_the_live_credit(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(375.), px(812.)));
            let mut app = App::new(commands, window, cx);
            for id in [1, 2] {
                app.environments
                    .push(Environment::new(id, format!("https://{id}.test")));
                app.apply(
                    id,
                    Update::Connected(Access {
                        epoch: id + 10,
                        read: true,
                        providers_manage: true,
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
        let mut generations = BTreeMap::new();
        for _ in 0..2 {
            let (owner, Command::Limits { generation, .. }) = calls.try_recv().unwrap() else {
                panic!("expected a limits subscription")
            };
            generations.insert(owner, generation);
        }
        let update = |cx: &mut gpui::VisualTestContext, owner, value| {
            view.update(cx, |app, cx| {
                app.apply(
                    owner,
                    Update::Limits(
                        generations[&owner],
                        Ok(decode_change(owner, &value).unwrap()),
                    ),
                    cx,
                );
            });
            draw(cx);
        };
        let weekly = json!({"kind":"weekly","id":"weekly","label":"Weekly","usedPercent":30});
        let native = |other: &str| {
            json!({"type":"snapshot","config":{"providers":[
                {"driver":"codex","instanceId":"work:primary","status":"ready","enabled":true,"installed":true,
                 "auth":{"email":"sample@example.test","label":"Pro"},"displayName":"Work",
                 "usageLimits":{"checkedAt":"2026-04-01T12:00:00Z","windows":[weekly],
                     "resetCredits":{"availableCount":1,"options":[
                         {"creditId":"session","label":"Session","description":"Session only","availableCount":0},
                         {"creditId":"weekly","label":"Weekly","description":"Weekly window","availableCount":1}
                     ]}}},
                {"driver":"codex","instanceId":"other","status":"ready","enabled":true,"installed":true,
                 "displayName":other, "usageLimits":{"windows":[weekly]}}
            ]}})
        };
        let source = |id: &str| {
            json!({"type":"usageLimitSourcesUpdated","payload":{"sources":[{
                "id":"hub","label":"Team","accounts":[{"id":"one","driver":"codex","email":"sample@example.test",
                "usageLimits":{"checkedAt":"2026-04-01T11:00:00Z","windows":[weekly],
                    "resetCredits":{"availableCount":2,"nextCreditId":id}}}]
            }]}})
        };
        update(cx, 1, native("Z"));
        update(cx, 2, source("before"));
        tap(cx, "usage-account-segment-codex-weekly-weekly-0");
        for id in [
            "usage-account-allowance",
            "usage-account-origin",
            "usage-reset-credits",
        ] {
            let bounds = cx.debug_bounds(id).unwrap();
            assert!(
                bounds.left() >= px(17.)
                    && bounds.right() <= px(358.)
                    && bounds.size.width >= px(330.),
                "{id} {bounds:?}"
            );
        }
        assert!(!view.read_with(cx, |app, _| app.usage.account.revealed));
        tap(cx, "usage-account-email");
        update(cx, 1, native("A"));
        assert!(view.read_with(cx, |app, _| app.usage.account.revealed));
        tap(cx, "usage-reset-0");
        assert!(cx.platform().has_pending_prompt() && calls.is_empty());
        cx.platform().simulate_prompt_answer("Cancel");
        draw(cx);
        assert!(calls.is_empty());
        tap(cx, "usage-reset-0");
        update(cx, 2, source("after"));
        cx.platform().simulate_prompt_answer("Use credit");
        draw(cx);
        assert!(calls.is_empty());
        assert!(cx.debug_bounds("usage-reset-status").is_some());
        tap(cx, "usage-reset-0");
        cx.platform().simulate_prompt_answer("Use credit");
        draw(cx);
        let (
            2,
            Command::ResetCredit {
                epoch: 12,
                request,
                input:
                    ResetCreditInput::Source {
                        source_id,
                        account_id,
                        credit_id,
                    },
            },
        ) = calls.try_recv().unwrap()
        else {
            panic!("must route through the hub")
        };
        assert_eq!(
            (source_id.as_str(), account_id.as_str(), credit_id.as_str()),
            ("hub", "one", "after")
        );
        tap(cx, "usage-reset-0");
        assert!(!cx.platform().has_pending_prompt() && calls.is_empty());
        view.update(cx, |app, cx| {
            app.apply(
                2,
                Update::ResetCredit {
                    request,
                    result: Ok("Applied".into()),
                },
                cx,
            )
        });
        draw(cx);
        assert!(cx.debug_bounds("usage-reset-status").is_some());
        tap(cx, "usage-account-back");
        tap(cx, "usage-account-row-codex-weekly-weekly-1");
        assert!(!view.read_with(cx, |app, _| app.usage.account.revealed));
        assert!(cx.debug_bounds("usage-reset-status").is_none());
        tap(cx, "usage-reset-0");
        view.update(cx, |app, cx| {
            app.apply(2, Update::Failed("Disconnected".into()), cx)
        });
        cx.platform().simulate_prompt_answer("Use credit");
        draw(cx);
        assert!(
            calls.is_empty(),
            "a hub confirmation must not fall back to a local instance"
        );
        assert!(cx.debug_bounds("usage-reset-0").is_none());
        tap(cx, "usage-reset-1");
        assert!(
            cx.platform()
                .pending_prompt()
                .unwrap()
                .1
                .contains("Weekly window")
        );
        cx.platform().simulate_prompt_answer("Use credit");
        draw(cx);
        assert!(
            matches!(calls.try_recv(), Ok((1, Command::ResetCredit { epoch: 11,
            input: ResetCreditInput::Instance { instance_id, credit_id: Some(id) }, ..
        })) if instance_id == "work:primary" && id == "weekly")
        );
        view.update(cx, |app, cx| {
            app.apply(
                1,
                Update::Connected(Access {
                    epoch: 14,
                    read: true,
                    ..Default::default()
                }),
                cx,
            )
        });
        let (1, Command::Limits { generation, .. }) = calls.try_recv().unwrap() else {
            panic!("must resubscribe")
        };
        view.update(cx, |app, cx| {
            app.apply(
                1,
                Update::Limits(generation, Ok(decode_change(1, &native("A")).unwrap())),
                cx,
            )
        });
        draw(cx);
        assert!(cx.debug_bounds("usage-reset-denied").is_some());
        tap(cx, "usage-reset-1");
        assert!(!cx.platform().has_pending_prompt() && calls.is_empty());

        // The same instance can switch workspaces without changing its email.
        let mut switched = native("A");
        switched["config"]["providers"][0]["auth"]["workspaceId"] = json!("second");
        view.update(cx, |app, cx| {
            app.apply(
                1,
                Update::Limits(generation, Ok(decode_change(1, &switched).unwrap())),
                cx,
            );
        });
        draw(cx);
        assert!(cx.debug_bounds("usage-account-unavailable").is_some());
    }
}
