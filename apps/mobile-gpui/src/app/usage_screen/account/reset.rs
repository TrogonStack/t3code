use super::super::parts::caption;
use super::*;
use crate::net::ResetCreditInput;
use crate::usage::{ResetCredits, format_duration};

#[derive(Default)]
pub(super) struct State {
    pending: Option<Pending>,
    pub(super) message: Option<String>,
}

#[derive(PartialEq)]
enum Pending {
    Confirm(Owner, u64),
    Request(Owner, u64),
}

impl State {
    pub(super) fn disconnected(&mut self, owner: Owner) {
        match self.pending {
            Some(Pending::Confirm(id, _)) if id == owner => self.pending = None,
            Some(Pending::Request(id, _)) if id == owner => {
                self.pending = None;
                self.message = Some("No confirmation. Check limits before trying again.".into());
            }
            _ => {}
        }
    }
}

#[derive(Clone, PartialEq)]
struct Choice {
    owner: Owner,
    input: ResetCreditInput,
    label: Option<String>,
    description: String,
    available: i64,
    expires: Option<i64>,
}

// A hub reset also clears its routing cooldown. The freshest balance may
// instead come from a native instance signed into the same login.
fn route(
    account: &Account,
    connected: impl Fn(Owner) -> bool,
) -> Option<(Owner, ResetCreditInput)> {
    let mut hub = None;
    for origin in &account.origins {
        if let Origin::Source {
            owner,
            source_id,
            account_id,
            next_credit_id: Some(id),
            checked_at,
            ..
        } = origin
            && connected(*owner)
            && hub.as_ref().is_none_or(
                |(previous, _)| matches!((*checked_at, *previous), (Some(a), Some(b)) if a > b),
            )
        {
            hub = Some((
                *checked_at,
                (
                    *owner,
                    ResetCreditInput::Source {
                        source_id: source_id.clone(),
                        account_id: account_id.clone(),
                        credit_id: id.clone(),
                    },
                ),
            ));
        }
    }
    if let Some((_, route)) = hub {
        return Some(route);
    }
    let (owner, id) = instance(account.redeem.as_deref()?)?;
    Some((
        owner,
        ResetCreditInput::Instance {
            instance_id: id.into(),
            credit_id: None,
        },
    ))
}

fn choices(account: &Account, connected: impl Fn(Owner) -> bool) -> Option<(Owner, Vec<Choice>)> {
    let credits = account.limits.reset_credits.as_ref()?;
    let (owner, input) = route(account, connected)?;
    if let (ResetCreditInput::Instance { instance_id, .. }, Some(options)) =
        (&input, &credits.options)
    {
        return Some((
            owner,
            options
                .iter()
                .map(|option| Choice {
                    owner,
                    label: Some(option.label.clone()),
                    input: ResetCreditInput::Instance {
                        instance_id: instance_id.clone(),
                        credit_id: Some(option.credit_id.clone()),
                    },
                    description: format!(
                        "{}: {} This cannot be undone.",
                        option.label, option.description
                    ),
                    available: option.available,
                    expires: option.expires_at,
                })
                .collect(),
        ));
    }
    let choice = Choice {
        owner,
        input,
        label: None,
        available: credits.available,
        expires: credits.next_expires_at,
        description: "This redeems one credit on your account and clears the current rate-limit windows. It cannot be undone.".into(),
    };
    Some((owner, vec![choice]))
}

impl Choice {
    fn summary(&self, credits: &ResetCredits, now: i64) -> (String, &'static str) {
        if let Some(label) = &self.label {
            let mut summary = format!("{label} · {} left", self.available);
            if let Some(at) = self.expires {
                summary.push_str(&format!(" · expires in {}", format_duration(at - now)));
            }
            (summary, "Use")
        } else {
            (
                limits::reset_credits_summary(credits, now, false),
                "Use reset",
            )
        }
    }
}

impl App {
    fn connected(&self, owner: Owner) -> bool {
        self.environments
            .iter()
            .any(|e| e.id == owner && e.status == Status::Connected)
    }

    fn reset_epoch(&self, owner: Owner) -> Option<u64> {
        self.environments
            .iter()
            .find(|e| {
                e.id == owner
                    && e.status == Status::Connected
                    && e.access.read
                    && e.access.providers_manage
                    && self.usage.includes(owner)
            })
            .map(|e| e.access.epoch)
    }

    pub(super) fn account_credits(&self, account: &Account, cx: &Context<Self>) -> Option<Div> {
        let credits = account.limits.reset_credits.as_ref()?;
        let (owner, options) = choices(account, |owner| self.connected(owner))?;
        let epoch = self.reset_epoch(owner);
        let pending = &self.usage.account.reset.pending;
        let now = now_ms();
        let p = self.settings.prefs.appearance.palette();
        let mut rows = column().gap(px(3.5));
        for (index, choice) in options.into_iter().enumerate() {
            let (summary, action) = choice.summary(credits, now);
            let mut row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(10.5))
                .gap_y(px(3.5))
                .child(caption(self.local(&summary), p.tertiary));
            if choice.available > 0 {
                let id = format!("usage-reset-{index}");
                let title = self.local(if matches!(pending, Some(Pending::Request(..))) {
                    "Using…"
                } else {
                    action
                });
                row = row.child(
                    div()
                        .id(id.clone())
                        .debug_selector(move || id)
                        .role(gpui::Role::Button)
                        .aria_label(title.clone())
                        .min_h(px(44.))
                        .min_w(px(44.))
                        .px(px(10.5))
                        .py(px(5.25))
                        .rounded_full()
                        .bg(rgb(p.subtle_strong))
                        .flex()
                        .justify_center()
                        .items_center()
                        .child(small(title, p.text).font_weight(crate::MEDIUM))
                        .when(
                            epoch.is_none() || matches!(pending, Some(Pending::Request(..))),
                            |button| button.opacity(0.45),
                        )
                        .when_some(epoch.filter(|_| pending.is_none()), |button, epoch| {
                            button.on_click(cx.listener(move |app, _, window, cx| {
                                app.confirm_reset(epoch, choice.clone(), window, cx);
                            }))
                        }),
                );
            }
            rows = rows.child(row);
        }
        let rows = rows
            .when(epoch.is_none(), |d| {
                d.child(
                    caption(
                        self.local("This connection cannot manage provider accounts."),
                        p.tertiary,
                    )
                    .debug_selector(|| "usage-reset-denied".into()),
                )
            })
            .children(self.reset_status());
        Some(
            group(&p)
                .debug_selector(|| "usage-reset-credits".into())
                .child(small(self.local("Reset credits"), p.text).font_weight(crate::MEDIUM))
                .child(rows),
        )
    }

    pub(super) fn reset_status(&self) -> Option<Div> {
        let p = self.settings.prefs.appearance.palette();
        self.usage.account.reset.message.as_deref().map(|message| {
            small(self.local(message), p.text).debug_selector(|| "usage-reset-status".into())
        })
    }

    fn can_reset(&self, epoch: u64, choice: &Choice) -> bool {
        let Screen::UsageAccount(selection) = &self.screen else {
            return false;
        };
        choice.available > 0
            && self.reset_epoch(choice.owner) == Some(epoch)
            && selection
                .report(&self.usage)
                .and_then(|report| choices(report.account, |owner| self.connected(owner)))
                .is_some_and(|(_, options)| options.contains(choice))
    }

    fn confirm_reset(
        &mut self,
        epoch: u64,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.usage.account.reset.pending.is_some() || !self.can_reset(epoch, &choice) {
            return;
        }
        let title = self.local("Use a reset credit?");
        let description = self.local(&choice.description);
        let cancel = self.local("Cancel");
        let accept = self.local("Use credit");
        #[cfg(all(target_os = "ios", not(test)))]
        let response = {
            let Some(host) = glass::native::host(window) else {
                return;
            };
            let rx = crate::phone::confirm(host, [&title, &description, &cancel, &accept]);
            async move { rx.recv().await.unwrap_or(false) }
        };
        #[cfg(any(not(target_os = "ios"), test))]
        let response = {
            let rx = window.prompt(
                gpui::PromptLevel::Warning,
                &title,
                Some(&description),
                &[cancel.as_str(), accept.as_str()],
                cx,
            );
            async move { matches!(rx.await, Ok(1)) }
        };
        self.usage.generation += 1;
        let request = self.usage.generation;
        self.usage.account.reset.pending = Some(Pending::Confirm(choice.owner, request));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let confirmed = response.await;
            let _ = this.update(cx, |app, cx| {
                let owner = choice.owner;
                if app.usage.account.reset.pending != Some(Pending::Confirm(owner, request)) {
                    return;
                }
                app.usage.account.reset.pending = None;
                cx.notify();
                if !confirmed {
                    return;
                }
                if !app.can_reset(epoch, &choice) {
                    app.usage.account.reset.message =
                        Some("Account or credit changed. Check limits before trying again.".into());
                    return;
                }
                let reset = &mut app.usage.account.reset;
                let command = Command::ResetCredit {
                    epoch,
                    request,
                    input: choice.input,
                };
                if app.commands.try_send((owner, command)).is_ok() {
                    reset.pending = Some(Pending::Request(owner, request));
                    reset.message = None;
                } else {
                    reset.message = Some("Unable to reach this server.".into());
                }
            });
        })
        .detach();
    }

    pub(in crate::app) fn reset_reply(
        &mut self,
        owner: Owner,
        request: u64,
        result: Result<String, String>,
    ) {
        let reset = &mut self.usage.account.reset;
        if reset.pending == Some(Pending::Request(owner, request)) {
            reset.pending = None;
            reset.message = Some(result.unwrap_or_else(|error| error));
        }
    }
}
