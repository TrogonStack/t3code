use super::*;
use crate::localization::{format_slots, key_or_text, settings_text as tr};

const GITHUB: &str = "github";
const HOST: &str = "github.com";
const INSTALL_URL: &str = "https://github.com/apps/t3-code-for-github/installations/new";
const MANAGE_URL: &str = "https://github.com/settings/apps/authorizations";

#[derive(Default)]
pub(super) struct SignIns {
    attempts: HashMap<String, Attempt>,
    #[cfg(test)]
    effects: Vec<Effect>,
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Copy(String),
    Open(String),
}

struct Request {
    token: u64,
    sender: ActionSender,
}

enum Attempt {
    Starting(Request),
    Waiting {
        request: Request,
        prompt: Prompt,
        copied: bool,
    },
    Cancelling(Request),
    Failed(String),
}

impl Attempt {
    fn request(&self) -> Option<&Request> {
        match self {
            Self::Starting(request) | Self::Waiting { request, .. } | Self::Cancelling(request) => {
                Some(request)
            }
            Self::Failed(_) => None,
        }
    }
}

struct Prompt {
    code: String,
    url: url::Url,
    expires_at: i64,
}

impl Prompt {
    fn parse(value: &Value) -> Option<Self> {
        let code = value["userCode"].as_str()?.trim();
        if code.is_empty()
            || code.len() > 32
            || !code
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return None;
        }
        let url = url::Url::parse(value["verificationUri"].as_str()?).ok()?;
        if url.scheme() != "https"
            || url.host_str() != Some(HOST)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            return None;
        }
        Some(Self {
            code: code.to_owned(),
            url,
            expires_at: value["expiresAt"]
                .as_f64()
                .filter(|time| time.abs() <= 8_640_000_000_000_000.)?
                as i64,
        })
    }

    fn expiry_label(&self, format: TimeFormat) -> String {
        use crate::usage_data::{Zone, format_clock_time};

        let time = match format {
            TimeFormat::Locale => system_clock_time(self.expires_at),
            TimeFormat::Hour12 | TimeFormat::Hour24 => format_clock_time(
                self.expires_at,
                &Zone::detect(),
                format == TimeFormat::Hour12,
            ),
        };
        format_slots("31afa371004d5c12", &[&time])
            .unwrap_or_else(|| format!("Waiting for approval · code expires at {time}"))
    }
}

#[cfg(target_os = "macos")]
fn system_clock_time(at: i64) -> String {
    use objc2_foundation::{NSDate, NSDateFormatter, NSDateFormatterStyle};

    let date = NSDate::dateWithTimeIntervalSince1970(at as f64 / 1_000.);
    NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(
        &date,
        NSDateFormatterStyle::NoStyle,
        NSDateFormatterStyle::ShortStyle,
    )
    .to_string()
}

#[cfg(not(target_os = "macos"))]
fn system_clock_time(at: i64) -> String {
    use crate::usage_data::{Zone, format_clock_time};

    // SAFETY: the format string is read before its locale is freed.
    let hour12 = unsafe {
        let locale = libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            false
        } else {
            let pattern = libc::nl_langinfo_l(libc::T_FMT, locale);
            let hour12 = !pattern.is_null()
                && std::ffi::CStr::from_ptr(pattern)
                    .to_bytes()
                    .windows(2)
                    .any(|pair| matches!(pair, b"%I" | b"%l" | b"%r" | b"%p"));
            libc::freelocale(locale);
            hour12
        }
    };
    format_clock_time(at, &Zone::detect(), hour12)
}

impl SignIns {
    pub(super) fn retain(&mut self, can_write: impl Fn(&str) -> bool) {
        self.attempts
            .retain(|environment, _| can_write(environment));
    }

    #[cfg(test)]
    pub(super) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }
}

impl SourceControlPanel {
    fn github_app_selected(&self, environment: &str, cx: &App) -> bool {
        self.ctx(cx).environment.as_deref() == Some(environment)
            && self.discovery_environment.as_deref() == Some(environment)
            && self.expanded.contains(GITHUB)
            && self.discovery.as_ref().is_some_and(|discovery| {
                discovery
                    .providers
                    .iter()
                    .any(|item| item.kind == GITHUB && item.app_sign_in)
            })
    }

    fn send_github_sign_in(&mut self, environment: &str, call: Call) -> Result<Request, String> {
        let token = self.next_token;
        self.next_token += 1;
        let unreachable = || "Could not reach the selected environment.".to_owned();
        let sender = self.sender_for(environment).ok_or_else(unreachable)?;
        sender
            .try_send(Action::Call {
                token,
                call,
                payload: json!({"provider": GITHUB, "host": HOST}),
            })
            .map_err(|_| unreachable())?;
        Ok(Request { token, sender })
    }

    fn start_github_sign_in(&mut self, environment: &str, cx: &mut Context<Self>) {
        if !self.github_app_selected(environment, cx)
            || self.host_write_block(cx).is_some()
            || !self.github_app_can_write(environment, cx)
            || self.github_signed_in(cx)
            || self
                .github_attempt(environment)
                .and_then(Attempt::request)
                .is_some()
        {
            return;
        }
        let attempt = match self.send_github_sign_in(environment, Call::SourceControlSignInStart) {
            Ok(request) => Attempt::Starting(request),
            Err(message) => Attempt::Failed(message),
        };
        self.github_app
            .attempts
            .insert(environment.to_owned(), attempt);
        cx.notify();
    }

    fn cancel_github_sign_in(
        &mut self,
        environment: &str,
        wait_token: u64,
        cx: &mut Context<Self>,
    ) {
        if !self.github_app_selected(environment, cx)
            || !self.github_app_can_write(environment, cx)
            || !matches!(
                self.github_attempt(environment),
                Some(Attempt::Waiting { request, .. }) if request.token == wait_token
            )
        {
            return;
        }
        match self.send_github_sign_in(environment, Call::SourceControlSignInCancel) {
            Ok(request) => {
                self.github_app
                    .attempts
                    .insert(environment.to_owned(), Attempt::Cancelling(request));
            }
            Err(message) => {
                self.host_error = Some(message);
            }
        }
        cx.notify();
    }

    fn github_attempt(&self, environment: &str) -> Option<&Attempt> {
        self.github_app.attempts.get(environment).filter(|attempt| {
            attempt
                .request()
                .is_none_or(|request| self.github_app_session_current(environment, request))
        })
    }

    fn github_app_session_current(&self, environment: &str, request: &Request) -> bool {
        self.sender_for(environment)
            .is_some_and(|sender| request.sender.same_channel(&sender))
    }

    fn github_app_can_write(&self, environment: &str, cx: &App) -> bool {
        self.scope.read(cx).data().environments.iter().any(|entry| {
            entry.id == environment
                && entry.connected
                && entry.writable
                && entry.permission.grants(ScopeRequirement::SettingsWrite)
                && entry.permission.grants(ScopeRequirement::OrchestrationRead)
        })
    }

    fn github_sign_ins(&self, cx: &App) -> serde_json::Map<String, Value> {
        self.host_config(cx)
            .and_then(|config| config.host_value(GITHUB, "signIns").as_object().cloned())
            .unwrap_or_default()
    }

    fn github_signed_in(&self, cx: &App) -> bool {
        self.github_sign_ins(cx)
            .get(HOST)
            .is_some_and(crate::secret_source::is_set)
    }

    fn sign_out_github_app(&mut self, environment: &str, cx: &mut Context<Self>) {
        if !self.github_app_selected(environment, cx)
            || self.host_write_block(cx).is_some()
            || !self.github_app_can_write(environment, cx)
            || !self.github_signed_in(cx)
            || self
                .github_attempt(environment)
                .and_then(Attempt::request)
                .is_some()
        {
            return;
        }
        let mut sign_ins = self.github_sign_ins(cx);
        sign_ins.insert(HOST.to_owned(), json!(""));
        let patch = serde_json::Map::from_iter([("signIns".to_owned(), json!(sign_ins))]);
        self.github_app.attempts.remove(environment);
        self.write_host_setting(
            SourceControlConfig::host_patch(GITHUB, &patch),
            |config| config.apply_host(GITHUB, &patch),
            true,
            cx,
        );
    }

    pub(super) fn on_github_sign_in_call(
        &mut self,
        token: u64,
        event: &CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(environment) = self.github_app.attempts.iter().find_map(|(id, attempt)| {
            attempt
                .request()
                .is_some_and(|request| request.token == token)
                .then(|| id.clone())
        }) else {
            return false;
        };
        let Some(attempt) = self.github_app.attempts.remove(&environment) else {
            return false;
        };
        if !self.github_app_can_write(&environment, cx)
            || !attempt
                .request()
                .is_some_and(|request| self.github_app_session_current(&environment, request))
        {
            cx.notify();
            return true;
        }
        let next = match (attempt, event) {
            (Attempt::Starting(_), CallEvent::Done(value)) => Some(match Prompt::parse(value) {
                Some(prompt) => {
                    match self.send_github_sign_in(&environment, Call::SourceControlSignInWait) {
                        Ok(request) => Attempt::Waiting {
                            request,
                            prompt,
                            copied: false,
                        },
                        Err(message) => Attempt::Failed(message),
                    }
                }
                None => {
                    Attempt::Failed("The server returned an invalid GitHub device prompt.".into())
                }
            }),
            (Attempt::Waiting { .. }, CallEvent::Done(_)) => {
                self.refresh_github_sign_in(&environment, cx);
                None
            }
            (Attempt::Waiting { .. }, CallEvent::Failed(message)) => {
                self.refresh_github_sign_in(&environment, cx);
                Some(Attempt::Failed(message.clone()))
            }
            (Attempt::Cancelling(_), CallEvent::Done(_)) => {
                self.refresh_github_sign_in(&environment, cx);
                None
            }
            (_, CallEvent::Failed(message)) => Some(Attempt::Failed(message.clone())),
            (attempt, CallEvent::Progress(_)) => Some(attempt),
            (Attempt::Failed(_), _) => unreachable!(),
        };
        if let Some(next) = next {
            self.github_app.attempts.insert(environment, next);
        }
        cx.notify();
        true
    }

    fn refresh_github_sign_in(&mut self, environment: &str, cx: &mut Context<Self>) {
        if let Some(sender) = self.sender_for(environment) {
            let token = self.next_token;
            self.next_token += 1;
            if sender
                .try_send(Action::Call {
                    token,
                    call: Call::GetConfig,
                    payload: json!({}),
                })
                .is_ok()
            {
                self.config_requests.retain(|_, id| id != environment);
                self.config_requests.insert(token, environment.to_owned());
            }
        }
        if self.discovery_environment.as_deref() == Some(environment) {
            self.scan_token = None;
            self.scan(cx);
        }
    }

    fn github_code_action(
        &mut self,
        environment: &str,
        wait_token: u64,
        open: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.github_app_selected(environment, cx) || !self.github_app_can_write(environment, cx)
        {
            return;
        }
        if !matches!(
            self.github_attempt(environment),
            Some(Attempt::Waiting { request, .. }) if request.token == wait_token
        ) {
            return;
        }
        let Some(Attempt::Waiting { prompt, copied, .. }) =
            self.github_app.attempts.get_mut(environment)
        else {
            return;
        };
        let code = prompt.code.clone();
        let url = prompt.url.to_string();
        *copied = true;
        #[cfg(not(test))]
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            gpui::ClipboardItem::new_string(code),
        );
        #[cfg(test)]
        self.github_app.effects.push(Effect::Copy(code));
        if open {
            self.open_github_url(&url, cx);
        }
        cx.notify();
    }

    fn open_github_url(&mut self, url: &str, _cx: &mut App) {
        #[cfg(not(test))]
        _cx.open_url(url);
        #[cfg(test)]
        self.github_app.effects.push(Effect::Open(url.to_owned()));
    }

    pub(super) fn github_app_row(&self, item: &Item, cx: &mut Context<Self>) -> Option<AnyElement> {
        let environment = self.discovery_environment.clone()?;
        let attempt = self.github_attempt(&environment);
        let writable =
            self.github_app_can_write(&environment, cx) && self.host_write_block(cx).is_none();
        let signed_in = self.github_signed_in(cx);
        let theme = Tokens::of(cx);
        let (subtitle, action): (AnyElement, AnyElement) = match attempt {
            Some(Attempt::Starting(_)) => (
                note("Starting GitHub sign-in…", cx).into_any_element(),
                spinner(14., theme.muted_foreground).into_any_element(),
            ),
            Some(Attempt::Cancelling(_)) => (
                note("Cancelling GitHub sign-in…", cx).into_any_element(),
                spinner(14., theme.muted_foreground).into_any_element(),
            ),
            Some(Attempt::Waiting { request, .. }) => {
                let token = request.token;
                let environment = environment.clone();
                (
                    note(tr("Approve the app on GitHub to finish signing in."), cx)
                        .into_any_element(),
                    app_button(
                        "github-app-cancel",
                        Variant::Ghost,
                        self.github_app_can_write(&environment, cx),
                        cx,
                    )
                    .child(key_or_text("c4a614427d045f96", "Cancel"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.cancel_github_sign_in(&environment, token, cx);
                    }))
                    .into_any_element(),
                )
            }
            _ if signed_in => {
                let token_overrides = self.host_config(cx).is_some_and(|config| {
                    config
                        .tokens(GITHUB)
                        .iter()
                        .any(|(host, value)| host == HOST && crate::secret_source::is_set(value))
                });
                let account = item.auth.as_ref().and_then(|auth| auth.account.as_deref());
                let subtitle = if token_overrides {
                    note(
                        tr("Signed in, but the token saved below is used while it can be read."),
                        cx,
                    )
                    .into_any_element()
                } else if let Some(account) = account {
                    h_flex()
                        .id("github-app-account")
                        .gap_1()
                        .cursor_pointer()
                        .child(note(tr("Signed in as"), cx))
                        .child(hosts::redacted_login(
                            account,
                            self.reveal_accounts.contains("github-app"),
                            cx,
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.reveal_accounts.remove("github-app") {
                                this.reveal_accounts.insert("github-app".into());
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                } else {
                    note(key_or_text("2c5ad3233c3687d6", "Signed in"), cx).into_any_element()
                };
                let environment = environment.clone();
                (
                    subtitle,
                    app_button("github-app-sign-out", Variant::Outline, writable, cx)
                        .child(tr("Sign out"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sign_out_github_app(&environment, cx);
                        }))
                        .into_any_element(),
                )
            }
            _ => {
                let label = if matches!(attempt, Some(Attempt::Failed(_))) {
                    tr("Try again")
                } else {
                    tr("Sign in with GitHub")
                };
                let environment = environment.clone();
                (
                    note(
                        "A higher GitHub API rate limit than a personal token or gh login.",
                        cx,
                    )
                    .into_any_element(),
                    app_button("github-app-sign-in", Variant::Primary, writable, cx)
                        .child(
                            div()
                                .debug_selector(|| {
                                    format!(
                                        "github-app-sign-in-label-{}",
                                        tr("Sign in with GitHub")
                                    )
                                })
                                .child(label),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_github_sign_in(&environment, cx);
                        }))
                        .into_any_element(),
                )
            }
        };
        let mut body = v_flex()
            .id("github-app-row")
            .debug_selector(|| "github-app-row".to_owned())
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.card)
            .p_3()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("T3 Code for GitHub"),
                            )
                            .child(subtitle),
                    )
                    .child(action),
            );
        if let Some(Attempt::Waiting {
            request,
            prompt,
            copied,
        }) = attempt
        {
            let token = request.token;
            let code_button = |id: &'static str, label, variant, open, cx: &mut Context<Self>| {
                let environment = environment.clone();
                app_button(id, variant, self.github_app_can_write(&environment, cx), cx)
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.github_code_action(&environment, token, open, cx);
                    }))
            };
            body = body.child(
                v_flex()
                    .id("github-app-device-code")
                    .debug_selector(|| "github-app-device-code".to_owned())
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_1()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .children(prompt.code.chars().map(|character| {
                                        let cell = div().child(character.to_string());
                                        if character == '-' {
                                            cell.text_color(theme.muted_foreground)
                                        } else {
                                            cell.flex()
                                                .items_center()
                                                .justify_center()
                                                .w(px(24.))
                                                .h(px(30.))
                                                .rounded_md()
                                                .border_1()
                                                .border_color(theme.border)
                                                .bg(theme.background)
                                        }
                                    })),
                            )
                            .child(code_button(
                                "github-app-copy",
                                if *copied {
                                    tr("Copied")
                                } else {
                                    key_or_text("be77eeb30301c795", "Copy code")
                                },
                                Variant::Outline,
                                false,
                                cx,
                            ))
                            .child(code_button(
                                "github-app-copy-open",
                                tr("Copy code & open GitHub"),
                                Variant::Primary,
                                true,
                                cx,
                            )),
                    )
                    .child(note(prompt.expiry_label(self.time_format), cx)),
            );
        } else if attempt.and_then(Attempt::request).is_none() {
            let link = |id: &'static str, label, url, cx: &mut Context<Self>| {
                let environment = environment.clone();
                app_button(id, Variant::Ghost, true, cx)
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.github_app_selected(&environment, cx)
                            && this.github_signed_in(cx) == signed_in
                            && this
                                .github_attempt(&environment)
                                .and_then(Attempt::request)
                                .is_none()
                        {
                            this.open_github_url(url, cx);
                        }
                    }))
            };
            body = if signed_in {
                body.child(
                    v_flex().gap_1()
                        .child(note(tr("Reaches repositories in accounts and organizations that installed the app."), cx))
                        .child(h_flex().flex_wrap().gap_2()
                            .child(link("github-app-install", tr("Install on an organization"), INSTALL_URL, cx))
                            .child(link("github-app-manage", tr("Manage on GitHub"), MANAGE_URL, cx))),
                )
            } else {
                body.child(h_flex().child(link(
                    "github-app-add",
                    "Add to GitHub".to_owned(),
                    INSTALL_URL,
                    cx,
                )))
            };
        }
        if let Some(Attempt::Failed(message)) = attempt {
            body = body.child(
                div()
                    .id("github-app-failure")
                    .debug_selector(|| "github-app-failure".to_owned())
                    .text_xs()
                    .text_color(theme.destructive)
                    .child(message.clone()),
            );
        }
        Some(body.into_any_element())
    }
}

fn app_button(
    id: &'static str,
    variant: Variant,
    enabled: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    button(id, variant, enabled, cx).debug_selector(move || id.to_owned())
}
