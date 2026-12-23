use super::parts::{UNDER_TEXT, card, column, row, small, text};
use super::*;
use crate::app::controls::switch_track;
use crate::net::UsageAccessChoice;

#[derive(Default)]
pub(super) struct State {
    declined: BTreeSet<(Owner, String)>,
    saving: usize,
    error: Option<String>,
}

pub(super) struct Prompt {
    owner: Owner,
    instance: String,
    driver: String,
    name: String,
    detail: String,
}

fn reads(driver: &str) -> &'static str {
    match driver {
        "claudeAgent" | "grok" | "antigravity" => "Session history and sign-in",
        "opencode" => "Usage database and Go key",
        "cursor" => "Account usage from Cursor",
        _ => "Session history",
    }
}

impl App {
    pub(super) fn usage_prompts(&self) -> Vec<Prompt> {
        let mut prompts = Vec::new();
        for env in self.usage_environments() {
            if env.status != Status::Connected || !env.access.providers_manage {
                continue;
            }
            let (Some(report), Some(info)) = (self.usage.report(env.id), env.info.as_ref()) else {
                continue;
            };
            for request in &report.access {
                let Some(provider) = info
                    .providers
                    .iter()
                    .find(|p| p.instance == request.instance && p.asks_usage)
                else {
                    continue;
                };
                let reads = self.local(reads(&request.driver));
                prompts.push(Prompt {
                    owner: env.id,
                    instance: request.instance.clone(),
                    driver: request.driver.clone(),
                    name: provider.name.clone(),
                    detail: reads,
                });
            }
        }
        let several = prompts
            .iter()
            .any(|prompt| prompt.owner != prompts[0].owner);
        for prompt in prompts.iter_mut().filter(|_| several) {
            if let Some(env) = self.environments.iter().find(|env| env.id == prompt.owner) {
                prompt.detail = format!("{} · {}", thread_filters::name(env), prompt.detail);
            }
        }
        prompts
    }

    fn allows_usage(&self, prompt: &Prompt) -> bool {
        !self
            .usage
            .access
            .declined
            .contains(&(prompt.owner, prompt.instance.clone()))
    }

    fn save_usage_access(&mut self, allow: bool, cx: &mut Context<Self>) {
        if self.usage.access.saving > 0 {
            return;
        }
        let mut choices: BTreeMap<Owner, Vec<UsageAccessChoice>> = BTreeMap::new();
        for prompt in self.usage_prompts() {
            let allowed = allow && self.allows_usage(&prompt);
            choices
                .entry(prompt.owner)
                .or_default()
                .push(UsageAccessChoice {
                    instance: prompt.instance,
                    driver: prompt.driver,
                    allowed,
                });
        }
        self.usage.access.error = None;
        for env in &self.environments {
            let Some(choices) = choices.remove(&env.id) else {
                continue;
            };
            let command = Command::UsageAccess {
                epoch: env.access.epoch,
                choices,
            };
            if self.commands.try_send((env.id, command)).is_ok() {
                self.usage.access.saving += 1;
            } else {
                self.usage.access.error = Some(self.local("Could not save usage access"));
            }
        }
        cx.notify();
    }

    pub(in crate::app) fn usage_access_saved(
        &mut self,
        owner: Owner,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let error = result.err().map(|message| self.local(&message));
        let state = &mut self.usage.access;
        state.saving = state.saving.saturating_sub(1);
        if error.is_some() {
            state.error = error;
        } else if let Some(env) = self.environments.iter_mut().find(|env| env.id == owner) {
            let asked: Vec<_> = self
                .usage
                .readings
                .get(&owner)
                .and_then(|reading| reading.report(self.usage.days, self.usage.span.as_ref()))
                .map(|report| report.access.iter().map(|r| r.instance.clone()).collect())
                .unwrap_or_default();
            if let Some(info) = &mut env.info {
                for provider in &mut info.providers {
                    if asked.contains(&provider.instance) {
                        provider.asks_usage = false;
                    }
                }
            }
            state.declined.retain(|(id, _)| *id != owner);
            let refresh = Command::RefreshEnvironment {
                epoch: env.access.epoch,
            };
            let _ = self.commands.try_send((owner, refresh));
            if let Some(reading) = self.usage.readings.get_mut(&owner) {
                for saved in reading.summaries.values_mut() {
                    saved.settled_at = None;
                }
            }
            if self.screen == Screen::Usage {
                self.load_usage(false);
            }
        }
        cx.notify();
    }

    pub(super) fn usage_access_card(&self, cx: &Context<Self>) -> Option<Div> {
        let prompts = self.usage_prompts();
        if prompts.is_empty() {
            return None;
        }
        let p = self.settings.prefs.appearance.palette();
        let saving = self.usage.access.saving > 0;
        let allows = prompts.iter().any(|prompt| self.allows_usage(prompt));
        let rows = prompts.iter().enumerate().map(|(index, prompt)| {
            let on = self.allows_usage(prompt);
            let key = (prompt.owner, prompt.instance.clone());
            row()
                .id(("usage-access", index))
                .debug_selector(move || format!("usage-access-{index}"))
                .role(gpui::Role::Switch)
                .aria_label(prompt.name.clone())
                .aria_toggled(on.into())
                .min_h(px(63.))
                .gap(px(10.5))
                .px(px(14.))
                .py(px(10.5))
                .when(saving, |d| d.opacity(0.45))
                .child(
                    row()
                        .size(px(21.))
                        .flex_none()
                        .justify_center()
                        .child(crate::icons::provider_sized(&prompt.driver, p.light, 20.)),
                )
                .child(
                    column()
                        .flex_1()
                        .gap(px(11. / 3.))
                        .child(text(prompt.name.clone(), 16., 23.).pb(px(UNDER_TEXT)))
                        .child(small(prompt.detail.clone(), p.muted).pb(px(UNDER_TEXT))),
                )
                .child(switch_track(on, p.accent).when(saving, |d| d.opacity(0.48)))
                .when(!saving, |d| {
                    d.on_click(cx.listener(move |app, _, _, cx| {
                        let declined = &mut app.usage.access.declined;
                        if !declined.remove(&key) {
                            declined.insert(key.clone());
                        }
                        cx.notify();
                    }))
                })
        });
        let button = |id: &'static str, label: &str, enabled: bool, busy: bool| {
            row()
                .id(id)
                .debug_selector(move || id.into())
                .role(gpui::Role::Button)
                .aria_label(self.local(label))
                .w_full()
                .min_h(px(44.))
                .px(px(21.))
                .gap(px(7.))
                .justify_center()
                .rounded_full()
                .bg(rgb(p.subtle_strong))
                .text_color(rgb(if enabled { p.text } else { p.muted }))
                .when(busy, |d| d.child(self.spinner(20., p.muted, cx)))
                .child(text(self.local(label), 14., 17.).font_weight(crate::MEDIUM))
                .when(enabled, |d| d.active(|style| style.opacity(0.7)))
        };
        let heading = column()
            .px(px(28.))
            .pt(px(28. + UNDER_TEXT))
            .pb(px(28.))
            .gap(px(7.))
            .text_center()
            .child(text(self.local("Show agent usage?"), 21., 28.).font_weight(FontWeight::BOLD))
            .child(
                text(
                    self.local(
                        "T3 Code reads these from each agent, system-wide. Pick which agents to allow.",
                    ),
                    16.,
                    24.,
                )
                .text_color(rgb(p.muted)),
            );
        let choices = column().gap(px(7.)).child(card(&p).children(rows)).child(
            small(
                self.local(
                    "You can change this for each agent in web or desktop Settings → Providers.",
                ),
                p.muted,
            )
            .px(px(14.)),
        );
        let allow = button("usage-access-allow", "Allow", allows && !saving, saving).when(
            allows && !saving,
            |d| {
                d.bg(rgb(p.accent))
                    .text_color(rgb(p.on_primary))
                    .on_click(cx.listener(|app, _, _, cx| app.save_usage_access(true, cx)))
            },
        );
        let deny = button("usage-access-deny", "Don't allow", !saving, false).when(!saving, |d| {
            d.on_click(cx.listener(|app, _, _, cx| app.save_usage_access(false, cx)))
        });
        Some(
            column()
                .debug_selector(|| "usage-access-card".into())
                .text_color(rgb(p.text))
                .child(heading)
                .child(
                    column()
                        .gap(px(17.5))
                        .child(choices)
                        .children(self.usage.access.error.clone().map(|message| {
                            small(message, p.danger)
                                .font_weight(crate::MEDIUM)
                                .debug_selector(|| "usage-access-error".into())
                                .rounded(px(14.))
                                .border_1()
                                .border_color(rgb(p.danger_border))
                                .bg(rgb(p.danger_bg))
                                .px(px(12.25))
                                .py(px(10.5))
                        }))
                        .child(column().gap(px(8.75)).child(allow).child(deny)),
                ),
        )
    }
}
