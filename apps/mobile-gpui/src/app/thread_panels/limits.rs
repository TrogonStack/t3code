//! What a usage limit means for the thread it stopped, and how to go on after it.
use super::*;
use crate::net::notices::{CHATGPT_LIMIT, CHATGPT_WORKSPACE_LIMIT};
use crate::shell_model::timestamp_ms;

const CHANGE: &str = "limit-recovery";
const WORKSPACE_REQUEST: &str = "I've reached the limit for using my ChatGPT plan in T3 Code. Could you increase our workspace's usage limits so I can continue?\n\nGo to admin.openai.com → Workspace → Usage limits. Thank you!";

#[derive(Default)]
pub(super) struct Note {
    error: Option<String>,
    copied: bool,
}

#[derive(Debug, PartialEq)]
struct Timing {
    /// The provider said when the limit ends, and that is after the run it stopped.
    schedules: bool,
    scheduled: bool,
    passed: bool,
    resumes: bool,
    shown_ms: Option<i64>,
}

fn timing(notices: &notices::State, limit: &notices::Limit, now: i64) -> Timing {
    let reset = limit.reset_at.as_deref().and_then(timestamp_ms);
    let schedules = !notices.row.placement.settled && reset.is_some() && reset > limit.ended_ms;
    let scheduled = notices.recovery.as_ref().is_some_and(|recovery| {
        recovery.auto_resume
            && recovery.run == limit.run
            && timestamp_ms(&recovery.reset_at) == reset
    });
    let snoozed = notices.snoozed_until.as_deref().and_then(timestamp_ms);
    let resumed = if schedules && scheduled {
        reset.max(snoozed)
    } else {
        reset
    };
    let resumes = schedules && scheduled && resumed.is_some_and(|at| at > now);
    Timing {
        schedules,
        scheduled,
        passed: reset.is_some_and(|at| at <= now),
        resumes,
        shown_ms: if resumes { resumed } else { reset },
    }
}

impl App {
    fn limit_date(&self, at: i64) -> String {
        format!("{}, {}", work::day(at), self.clock_time(at))
    }

    pub(super) fn limit_banner(&self, cx: &Context<Self>) -> Option<Div> {
        let limit = self.panels.notices.limit.as_ref()?;
        let p = self.settings.prefs.appearance.palette();
        let workspace = limit.code.as_deref() == Some(CHATGPT_WORKSPACE_LIMIT);
        let chatgpt = workspace || limit.code.as_deref() == Some(CHATGPT_LIMIT);
        let time = timing(&self.panels.notices, limit, now_ms());
        let snoozed = self.limit_snoozes() && !time.passed;
        let dated = |plain: &str, limited: &str, at: i64| {
            self.local(if chatgpt { plain } else { limited })
                .replace("{date}", &self.limit_date(at))
        };
        let text = match time.shown_ms {
            _ if workspace && self.panels.limit.copied => {
                self.local("Request copied. Send it to your workspace admin.")
            }
            _ if workspace => self.local("You've reached your workspace's limit for using your ChatGPT plan in other apps. Copy a request to ask your workspace admin for increased usage limits."),
            Some(at) if time.resumes => dated(
                "Resumes {date}.",
                "Usage limit reached. Resumes {date}.",
                at,
            ),
            Some(at) if time.passed => {
                dated("Reset {date}.", "Usage limit reached. Reset {date}.", at)
            }
            Some(at) => dated("Resets {date}.", "Usage limit reached. Resets {date}.", at),
            None if chatgpt => self.local("Review your usage settings in ChatGPT."),
            None => self.local("Usage limit reached. The provider did not report a reset time. Retry manually when your limit is available."),
        };
        let link = |id: &'static str, label: &str, enabled: bool| {
            div()
                .id(id)
                .debug_selector(|| id.into())
                .role(gpui::Role::Button)
                .min_h(px(38.5))
                .flex()
                .items_center()
                .child(
                    note_text(self.local(label), if enabled { p.accent } else { p.muted })
                        .font_weight(crate::MEDIUM),
                )
        };
        let account = chatgpt.then(|| {
            if workspace {
                link("copy-limit-request", "Copy request for admin", true).on_click(cx.listener(
                    |app, _, _, cx| {
                        cx.write_clipboard(
                            gpui::ClipboardKind::Standard,
                            gpui::ClipboardItem::new_string(WORKSPACE_REQUEST.into()),
                        );
                        app.panels.limit = Note {
                            error: None,
                            copied: true,
                        };
                        cx.notify();
                    },
                ))
            } else {
                link("manage-usage", "Manage usage", true)
                    .role(gpui::Role::Link)
                    .on_click(|_, _, cx| cx.open_url(crate::app::usage_screen::view::CHATGPT_USAGE))
            }
        });
        let ready = self.panel_allows(|access| access.operate) && !self.busy(CHANGE);
        let changes = time.schedules.then(|| {
            let resume = if time.scheduled {
                "Cancel auto-resume"
            } else if time.passed {
                "Resume now"
            } else {
                "Resume at reset"
            };
            let snooze = if snoozed {
                "Wake now"
            } else {
                "Snooze until reset"
            };
            let can_snooze = ready && (snoozed || !time.passed);
            [
                link("limit-resume", resume, ready).when(ready, |button| {
                    let resume = !time.scheduled;
                    button.on_click(cx.listener(move |app, _, _, cx| {
                        app.change_limit("autoResume", resume, cx);
                    }))
                }),
                link("limit-snooze", snooze, can_snooze).when(can_snooze, |button| {
                    button.on_click(cx.listener(move |app, _, _, cx| {
                        app.change_limit("snooze", !snoozed, cx);
                    }))
                }),
            ]
        });
        Some(
            div()
                .debug_selector(|| "usage-limit-card".into())
                .mx(px(10.5))
                .mb(px(7.))
                .p(px(10.5))
                .flex()
                .gap(px(7.))
                .rounded(px(12.))
                .border_1()
                .border_color(tint(p.warning, 0.25))
                .bg(rgb(p.bg))
                .when(chatgpt, |card| {
                    card.child(
                        div()
                            .flex_none()
                            .pt(px(1.75))
                            .child(crate::icons::provider_sized("codex", p.light, 16.)),
                    )
                })
                .child(
                    column(3.5)
                        .flex_1()
                        .when(chatgpt, |text| {
                            text.child(
                                note_text(self.local("ChatGPT usage limit reached"), p.text)
                                    .font_weight(crate::MEDIUM),
                            )
                        })
                        .child(note_text(text, if chatgpt { p.muted } else { p.warning }))
                        .when(chatgpt || time.schedules, |text| {
                            text.child(
                                div()
                                    .mt(px(-7.))
                                    .mb(px(-10.5))
                                    .flex()
                                    .flex_wrap()
                                    .gap_x(px(14.))
                                    .children(account)
                                    .children(changes.into_iter().flatten()),
                            )
                        })
                        .children(
                            self.panels
                                .limit
                                .error
                                .clone()
                                .map(|error| note_text(error, p.danger)),
                        ),
                ),
        )
    }

    fn change_limit(&mut self, field: &'static str, on: bool, cx: &mut Context<Self>) {
        let (Some((owner, thread)), Some(limit)) =
            (self.panel_target(), self.panels.notices.limit.clone())
        else {
            return;
        };
        let Some(reset) = limit.reset_at else {
            return;
        };
        if field == "snooze" && on && timestamp_ms(&reset).is_some_and(|at| at <= now_ms()) {
            self.panels.limit.error =
                Some(self.local("The reset time has passed. Retry the thread manually."));
            cx.notify();
            return;
        }
        self.panels.limit.error = None;
        let mut recovery = json!({"runId": limit.run, "resetAt": reset});
        recovery[field] = json!(on);
        let command = json!({
            "type": "thread.metadata.update",
            "threadId": thread,
            "limitRecovery": recovery,
        });
        let call = (owner, Method::Dispatch, command);
        self.run(CHANGE, call, cx, |app, answer, _, _| {
            if let Err(error) = answer {
                let message = match error.text() {
                    Some(text) => text.to_owned(),
                    None => app.local("Could not change limit recovery."),
                };
                app.panels.limit.error = Some(message);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scheduled_resume_waits_for_a_longer_snooze() {
        const HOUR: i64 = 3_600_000;
        let reset = timestamp_ms("2026-03-14T10:00:00.000Z").unwrap();
        let limit = notices::Limit {
            run: "run".into(),
            reset_at: Some("2026-03-14T10:00:00.000Z".into()),
            ended_ms: Some(reset - HOUR),
            code: None,
        };
        let state = |auto_resume| notices::State {
            snoozed_until: Some("2026-03-14T12:00:00.000Z".into()),
            recovery: Some(notices::Recovery {
                run: "run".into(),
                reset_at: "2026-03-14T10:00:00.000Z".into(),
                auto_resume,
                snooze: false,
            }),
            ..Default::default()
        };
        let time = timing(&state(true), &limit, reset + HOUR);
        assert_eq!(
            (time.resumes, time.passed, time.shown_ms),
            (true, true, Some(reset + 2 * HOUR))
        );
        let time = timing(&state(false), &limit, reset + HOUR);
        assert_eq!((time.resumes, time.shown_ms), (false, Some(reset)));
    }
}
