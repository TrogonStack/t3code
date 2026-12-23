//! `AddEnvironmentDialog.tsx`: pair another environment over a remote link, or name an SSH host.

use super::{Menu, *};
use crate::add_environment::{self, SshHost};
use crate::localization::settings_text as tr;
use crate::ui::settings::devices_panel::widgets::{dialog_of, field};
use gpui::Subscription;
use gpui_component::input::{InputEvent, InputState};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Remote,
    Ssh,
}

/// Add Environment, Add a route, and Connect to a chosen machine stay separate dialogs.
#[derive(Clone, PartialEq, Eq)]
enum Intent {
    Environment,
    Route {
        id: String,
        label: String,
        relay_offer: bool,
    },
    Connect(add_environment::MachinePrefill),
}

pub(super) struct AddDialog {
    mode: Mode,
    host: Entity<InputState>,
    code: Entity<InputState>,
    ssh_host: Entity<InputState>,
    ssh_user: Entity<InputState>,
    ssh_port: Entity<InputState>,
    intent: Intent,
    pub(super) busy: bool,
    error: Option<String>,
    /// `None` while `~/.ssh/config` is still being read.
    hosts: Option<Vec<SshHost>>,
    _subscriptions: Vec<Subscription>,
}

impl AddDialog {
    #[cfg(test)]
    pub(super) fn host(&self, cx: &App) -> String {
        self.host.read(cx).value().to_string()
    }

    #[cfg(test)]
    pub(super) fn code(&self, cx: &App) -> String {
        self.code.read(cx).value().to_string()
    }

    #[cfg(test)]
    pub(super) fn ssh_host(&self, cx: &App) -> String {
        self.ssh_host.read(cx).value().to_string()
    }

    #[cfg(test)]
    pub(super) fn ssh_mode(&self) -> bool {
        self.mode == Mode::Ssh
    }

    #[cfg(test)]
    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The machine a route or a prefill must answer as. A blank Add Environment accepts any.
    fn expected_environment(&self) -> Option<String> {
        match &self.intent {
            Intent::Environment => None,
            Intent::Route { id, .. } => Some(id.clone()),
            Intent::Connect(prefill) => Some(prefill.environment_id.clone()),
        }
    }

    fn pairs_through_connect(&self) -> bool {
        matches!(
            &self.intent,
            Intent::Connect(prefill)
                if prefill.source == add_environment::PrefillSource::Relay
        )
    }

    fn route_label(&self) -> Option<String> {
        match &self.intent {
            Intent::Route { label, .. } => Some(label.clone()),
            Intent::Environment | Intent::Connect(_) => None,
        }
    }
}

fn input(
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<ConnectionsPanel>,
) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

/// The host and pairing fields, so a click focuses the real input.
fn entry_field(
    selector: &'static str,
    input: &Entity<InputState>,
    disabled: bool,
    window: &mut Window,
    cx: &mut Context<ConnectionsPanel>,
) -> impl IntoElement {
    let focus = input.clone();
    div()
        .id(selector)
        .debug_selector(move || selector.to_owned())
        .on_click(move |_, window, cx| {
            window.focus(&focus.read(cx).focus_handle(cx), cx);
        })
        .child(field(input, disabled, window, cx))
}

impl ConnectionsPanel {
    pub(super) fn open_add(
        &mut self,
        target: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let intent = match target {
            Some((id, label)) => {
                let relay_offer = environment_state::get(&id)
                    .is_some_and(|env| env.relay_listed && env.relay_url.is_some());
                Intent::Route {
                    id,
                    label,
                    relay_offer,
                }
            }
            None => Intent::Environment,
        };
        self.open_intent(intent, window, cx);
    }

    /// `openAddEnvironment`: Connect to a machine chosen elsewhere. The host is its address.
    pub(super) fn open_connect(
        &mut self,
        prefill: add_environment::MachinePrefill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_intent(Intent::Connect(prefill), window, cx);
    }

    fn open_intent(&mut self, intent: Intent, window: &mut Window, cx: &mut Context<Self>) {
        let ssh_target = match &intent {
            Intent::Connect(prefill) => match &prefill.source {
                add_environment::PrefillSource::Ssh(target) => Some(target.clone()),
                _ => None,
            },
            _ => None,
        };
        let mode = if ssh_target.is_some() {
            Mode::Ssh
        } else {
            Mode::Remote
        };
        let host_value = match &intent {
            Intent::Connect(prefill) => prefill.host.clone().unwrap_or_default(),
            Intent::Environment | Intent::Route { .. } => String::new(),
        };
        let host = cx.new(|cx| {
            let state = InputState::new(window, cx).placeholder("backend.example.com");
            if host_value.is_empty() {
                state
            } else {
                state.default_value(host_value)
            }
        });
        let code = input("PAIRCODE", window, cx);
        let ssh_value = |value: Option<String>| {
            let value = value.unwrap_or_default();
            if value.is_empty() { None } else { Some(value) }
        };
        let ssh_host_value = ssh_value(ssh_target.as_ref().map(|target| target.alias.clone()));
        let ssh_host = cx.new(|cx| {
            let state = InputState::new(window, cx).placeholder(tr("Search hosts or type devbox"));
            match ssh_host_value {
                Some(value) => state.default_value(value),
                None => state,
            }
        });
        let ssh_user_value = ssh_value(
            ssh_target
                .as_ref()
                .and_then(|target| target.username.clone()),
        );
        let ssh_user = cx.new(|cx| {
            let state = InputState::new(window, cx).placeholder("root");
            match ssh_user_value {
                Some(value) => state.default_value(value),
                None => state,
            }
        });
        let ssh_port_value = ssh_value(
            ssh_target
                .as_ref()
                .and_then(|target| target.port.map(|port| port.to_string())),
        );
        let ssh_port = cx.new(|cx| {
            let state = InputState::new(window, cx).placeholder("22");
            match ssh_port_value {
                Some(value) => state.default_value(value),
                None => state,
            }
        });
        let mut subscriptions = Vec::new();
        // Pasting a full pairing URL into Host fills both fields.
        subscriptions.push(cx.subscribe_in(&host, window, {
            let code = code.clone();
            move |this, host, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let value = host.read(cx).value().to_string();
                    if let Some((base, token)) = add_environment::parse_pairing_url_fields(&value) {
                        host.update(cx, |state, cx| state.set_value(base, window, cx));
                        code.update(cx, |state, cx| state.set_value(token, window, cx));
                    }
                    this.clear_add_error(cx);
                }
                InputEvent::PressEnter { .. } => this.submit_add(cx),
                _ => {}
            }
        }));
        subscriptions.push(
            cx.subscribe(&code, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => this.clear_add_error(cx),
                InputEvent::PressEnter { .. } => this.submit_add(cx),
                _ => {}
            }),
        );
        subscriptions.push(cx.subscribe(
            &ssh_host,
            |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => this.clear_add_error(cx),
                InputEvent::PressEnter { .. } => this.submit_add(cx),
                _ => {}
            },
        ));
        for state in [&ssh_user, &ssh_port] {
            subscriptions.push(cx.subscribe(
                state,
                |this, _, event: &InputEvent, cx| match event {
                    InputEvent::Change => this.clear_add_error(cx),
                    InputEvent::PressEnter { .. } => this.submit_add(cx),
                    _ => {}
                },
            ));
        }
        let focus_code = matches!(
            &intent,
            Intent::Connect(prefill) if prefill.host.as_ref().is_some_and(|host| !host.is_empty())
        );
        let focus = if mode == Mode::Ssh {
            &ssh_host
        } else if focus_code {
            &code
        } else {
            &host
        };
        window.focus(&focus.read(cx).focus_handle(cx), cx);
        self.add = Some(AddDialog {
            mode,
            host,
            code,
            ssh_host,
            ssh_user,
            ssh_port,
            intent,
            busy: false,
            error: None,
            hosts: None,
            _subscriptions: subscriptions,
        });
        if mode == Mode::Ssh && !cfg!(test) {
            self.set_add_mode(Mode::Ssh, cx);
        }
        self.menu = None;
        cx.notify();
    }

    fn clear_add_error(&mut self, cx: &mut Context<Self>) {
        if self
            .add
            .as_mut()
            .is_some_and(|add| add.error.take().is_some())
        {
            cx.notify();
        }
    }

    fn set_add_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let Some(add) = &mut self.add else { return };
        add.mode = mode;
        add.error = None;
        if mode == Mode::Ssh && add.hosts.is_none() {
            let task = cx.background_spawn(async { add_environment::discover_ssh_hosts() });
            cx.spawn(async move |this, cx| {
                let hosts = task.await;
                let _ = this.update(cx, |panel, cx| {
                    if let Some(add) = &mut panel.add {
                        add.hosts = Some(hosts);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn submit_add(&mut self, cx: &mut Context<Self>) {
        let Some(add) = &mut self.add else { return };
        if add.busy {
            return;
        }
        match add.mode {
            Mode::Remote => {
                let host = add.host.read(cx).value().to_string();
                let code = add.code.read(cx).value().to_string();
                let (host, code) = match add_environment::parse_remote_fields(&host, &code) {
                    Ok(fields) => fields,
                    Err(message) => return self.add_failed(message, cx),
                };
                let expected = add.expected_environment();
                let through_connect = add.pairs_through_connect();
                let route_label = add.route_label();
                #[cfg(test)]
                if let Some(result) = pair_hook(&host, &code, &expected) {
                    self.finish_pair(result, route_label, cx);
                    return;
                }
                let Some((store, runtime)) = crate::environments::services() else {
                    return self.add_failed("Environments are not running yet.".into(), cx);
                };
                add.busy = true;
                add.error = None;
                let (tx, rx) = tokio::sync::oneshot::channel();
                runtime.spawn(async move {
                    let result = if through_connect {
                        add_environment::pair_remote_dpop(store, host, code, expected).await
                    } else {
                        add_environment::pair_remote(store, host, code, expected).await
                    };
                    let _ = tx.send(result);
                });
                cx.spawn(async move |this, cx| {
                    let result = rx
                        .await
                        .unwrap_or_else(|_| Err("Pairing was interrupted.".into()));
                    let _ = this.update(cx, |panel, cx| {
                        panel.finish_pair(result, route_label, cx);
                    });
                })
                .detach();
                cx.notify();
            }
            Mode::Ssh => {
                let host = add.ssh_host.read(cx).value().to_string();
                let user = add.ssh_user.read(cx).value().to_string();
                let port = add.ssh_port.read(cx).value().to_string();
                match add_environment::parse_ssh_target(&host, &user, &port) {
                    Err(message) => self.add_failed(message, cx),
                    // The app has no SSH-managed tunnel yet.
                    Ok(_) => self.add_failed(
                        "SSH-managed tunnels are not available in this app yet.".into(),
                        cx,
                    ),
                }
            }
        }
    }

    fn finish_pair(
        &mut self,
        result: Result<crate::credentials::StoredCredential, String>,
        route_label: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(credential) => {
                let environment = credential.environment_id.clone();
                environment_prefs::set_route_hidden(&environment, "direct", false);
                environment_prefs::remember_direct_route(&environment, &credential.http_base);
                environment_state::update(&environment, |state| {
                    state.saved = true;
                    state.direct_url = Some(credential.http_base.clone());
                    state.refused_route_ids.remove("direct");
                });
                crate::environments::attach(credential);
                self.add = None;
                match route_label {
                    Some(name) => self.notice(
                        tr("Route added"),
                        Some(format!("{name} now has another way to connect.")),
                        false,
                        cx,
                    ),
                    None => self.notice(
                        tr("Backend added"),
                        Some(
                            tr("The environment is saved and will reconnect on app startup.")
                                .into(),
                        ),
                        false,
                        cx,
                    ),
                }
                self.refresh(cx);
            }
            Err(message) => {
                if let Some(add) = &mut self.add {
                    add.busy = false;
                }
                self.add_failed(message, cx);
            }
        }
    }

    fn add_failed(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(add) = &mut self.add {
            add.error = Some(message.clone());
        }
        self.notice(tr("Could not add backend"), Some(message), true, cx);
        cx.notify();
    }

    /// `addRelayRoute`: the account's T3 Connect listing becomes the fallback route.
    fn add_relay_route(&mut self, environment: String, label: String, cx: &mut Context<Self>) {
        environment_prefs::set_route_hidden(&environment, "relay", false);
        self.add = None;
        self.notice(
            tr("Route added"),
            Some(format!(
                "{label} falls back to T3 Connect when its other routes are unreachable."
            )),
            false,
            cx,
        );
        self.refresh(cx);
    }

    pub(super) fn add_view(
        &mut self,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let Some(add) = &self.add else {
            return div().into_any_element();
        };
        let (title, description) = match &add.intent {
            Intent::Route { label, .. } => (
                format!("Add a route to {label}"),
                tr(
                    "Pair this machine again over another address, such as its Tailscale name. It joins the existing routes instead of adding a second machine.",
                ),
            ),
            Intent::Connect(prefill) => (
                format!("Connect to {}", prefill.label),
                format!(
                    "Create a pairing code on {}, in its Settings → Sharing & access or with `t3 auth pairing create`, and enter it here.",
                    prefill.label
                ),
            ),
            Intent::Environment => (
                tr("Add Environment"),
                tr("Pair another environment to this client."),
            ),
        };
        let routing = matches!(add.intent, Intent::Route { .. });
        let relay_offer = match &add.intent {
            Intent::Route {
                id,
                label,
                relay_offer: true,
            } => Some((id.clone(), label.clone())),
            _ => None,
        };
        let card =
            |id: &'static str, mode: Mode, icon: Icons, label: &'static str, text: &'static str| {
                let selected = add.mode == mode;
                let panel = view.clone();
                h_flex()
                    .id(id)
                    .min_h(px(96.))
                    .flex_1()
                    .items_start()
                    .gap_3()
                    .p_4()
                    .rounded(px(8.))
                    .border_1()
                    .cursor_pointer()
                    .border_color(if selected {
                        theme.primary.opacity(0.5)
                    } else {
                        theme.border.opacity(0.6)
                    })
                    .when(selected, |card| card.bg(theme.primary.opacity(0.05)))
                    .when(!selected, |card| {
                        let hover = theme.muted.opacity(0.4);
                        card.hover(move |style| style.bg(hover))
                    })
                    .on_click(move |_, _, cx| {
                        panel.update(cx, |this, cx| this.set_add_mode(mode, cx))
                    })
                    .child(
                        div()
                            .size(px(32.))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if selected {
                                theme.primary.opacity(0.3)
                            } else {
                                theme.border.opacity(0.7)
                            })
                            .bg(if selected {
                                theme.primary.opacity(0.1)
                            } else {
                                theme.background
                            })
                            .text_color(if selected {
                                theme.primary
                            } else {
                                theme.muted_foreground
                            })
                            .child(Icon::new(icon).size(px(16.))),
                    )
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(text),
                            ),
                    )
            };
        let cards = h_flex()
            .gap_3()
            .child(card(
                "add-mode-remote",
                Mode::Remote,
                Icons::ChevronsLeftRightEllipsis,
                "Remote link",
                "Enter a backend host and pairing code.",
            ))
            .child(card(
                "add-mode-ssh",
                Mode::Ssh,
                Icons::Terminal,
                "SSH",
                "Use local SSH config, agent, and tunnels for the backend.",
            ));
        let busy = add.busy;
        let label = if busy {
            "Adding\u{2026}"
        } else if routing {
            "Add route"
        } else {
            "Add environment"
        };
        let submit = {
            let panel = view.clone();
            button("add-environment-submit", Variant::Outline, !busy, cx)
                .debug_selector({
                    let label = label.to_owned();
                    move || format!("add-submit:{label}")
                })
                .w_full()
                .child(Icon::new(Icons::Plus).size(px(14.)))
                .child(label)
                .when(!busy, |button| {
                    button
                        .on_click(move |_, _, cx| panel.update(cx, |this, cx| this.submit_add(cx)))
                })
        };
        let error = add.error.clone().map(|message| match add.mode {
            Mode::Remote => problem(message, cx).into_any_element(),
            Mode::Ssh => div()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.destructive.opacity(0.3))
                .bg(theme.destructive.opacity(0.05))
                .text_sm()
                .text_color(theme.destructive)
                .child(message)
                .into_any_element(),
        });
        let fields = match add.mode {
            Mode::Remote => {
                let relay = relay_offer.clone().map(|(id, label)| {
                    let panel = view.clone();
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(
                                    tr("This machine is on your T3 Connect account. Use it as a fallback route."),
                                ),
                        )
                        .child(
                            button("add-route-connect", Variant::Outline, !busy, cx)
                                .debug_selector(|| "add-route-connect".to_owned())
                                .child(tr("Add T3 Connect"))
                                .on_click(move |_, _, cx| {
                                    panel.update(cx, |this, cx| {
                                        this.add_relay_route(id.clone(), label.clone(), cx)
                                    })
                                }),
                        )
                        .into_any_element()
                });
                let helper = note(
                    tr("Paste a full pairing URL here to fill both fields automatically."),
                    cx,
                )
                .text_size(px(11.))
                .line_height(px(14.));
                v_flex()
                    .gap_2()
                    .children(relay)
                    .child(
                        h_flex()
                            .gap_3()
                            .items_start()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(6.))
                                    .child(div().text_sm().child(tr("Host")))
                                    .child(entry_field(
                                        "add-environment-host",
                                        &add.host,
                                        busy,
                                        window,
                                        cx,
                                    )),
                            )
                            .child(
                                v_flex()
                                    .w(px(160.))
                                    .gap(px(6.))
                                    .child(div().text_sm().child(tr("Pairing code")))
                                    .child(entry_field(
                                        "add-environment-code",
                                        &add.code,
                                        busy,
                                        window,
                                        cx,
                                    )),
                            ),
                    )
                    .child(helper)
                    .into_any_element()
            }
            Mode::Ssh => {
                let text = add.ssh_host.read(cx).value().to_string();
                let suggestions = self.ssh_suggestions(&text, view, cx);
                v_flex()
                    .gap_3()
                    .child(
                        v_flex()
                            .gap(px(6.))
                            .child(div().text_sm().child(tr("SSH host or alias")))
                            .child(field(&add.ssh_host, busy, window, cx))
                            .child(suggestions),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .items_start()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(6.))
                                    .child(div().text_sm().child(tr("Username")))
                                    .child(field(&add.ssh_user, busy, window, cx)),
                            )
                            .child(
                                v_flex()
                                    .w(px(112.))
                                    .gap(px(6.))
                                    .child(div().text_sm().child(tr("Port")))
                                    .child(field(&add.ssh_port, busy, window, cx)),
                            ),
                    )
                    .into_any_element()
            }
        };
        let body = v_flex()
            .gap_4()
            .pb_4()
            .child(cards)
            .child(fields)
            .children(error)
            .child(submit)
            .into_any_element();
        let dismiss = view.clone();
        let description = div()
            .debug_selector({
                let description = description.clone();
                move || format!("add-description:{description}")
            })
            .child(description);
        dialog_of(
            "add-environment-dialog",
            768.,
            title,
            description,
            vec![body],
            Vec::new(),
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    if !this.add.as_ref().is_some_and(|add| add.busy) {
                        this.add = None;
                        cx.notify();
                    }
                })
            },
            cx,
        )
    }

    /// The host list under the SSH field: loading, matches, or nothing found.
    fn ssh_suggestions(&self, text: &str, view: &Entity<Self>, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let Some(add) = &self.add else {
            return div().into_any_element();
        };
        let Some(hosts) = &add.hosts else {
            return note(tr("Loading hosts\u{2026}"), cx).into_any_element();
        };
        let matches = add_environment::filter_ssh_hosts(hosts, text);
        if matches.is_empty() {
            return if text.trim().is_empty() {
                div().into_any_element()
            } else {
                note(format!("No hosts match \"{}\".", text.trim()), cx).into_any_element()
            };
        }
        if matches.iter().any(|host| host.alias == text.trim()) {
            return div().into_any_element();
        }
        let accent = theme.accent;
        v_flex()
            .p_1()
            .max_h(px(160.))
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.foreground.opacity(0.1))
            .bg(theme.popover)
            .children(
                matches
                    .into_iter()
                    .take(6)
                    .enumerate()
                    .map(|(index, host)| {
                        let panel = view.clone();
                        let alias = host.alias.clone();
                        h_flex()
                            .id(("ssh-host", index))
                            .min_h(px(28.))
                            .items_center()
                            .justify_between()
                            .gap_4()
                            .px_2()
                            .py_1()
                            .rounded(px(4.))
                            .text_sm()
                            .cursor_pointer()
                            .hover(move |style| style.bg(accent))
                            .on_click(move |_, window, cx| {
                                let alias = alias.clone();
                                panel.update(cx, |this, cx| {
                                    if let Some(add) = &this.add {
                                        add.ssh_host.update(cx, |state, cx| {
                                            state.set_value(alias, window, cx)
                                        });
                                    }
                                })
                            })
                            .child(host.alias)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(host.hostname),
                            )
                    }),
            )
            .into_any_element()
    }
}

#[allow(dead_code)]
fn unused(_: Menu) {}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PairAttempt {
    pub(super) host: String,
    pub(super) code: String,
    pub(super) expected: Option<String>,
}

#[cfg(test)]
struct PairHook {
    tx: std::sync::mpsc::Sender<PairAttempt>,
    result: Result<crate::credentials::StoredCredential, String>,
}

#[cfg(test)]
fn pair_hooks() -> &'static std::sync::Mutex<Option<PairHook>> {
    static HOOKS: std::sync::OnceLock<std::sync::Mutex<Option<PairHook>>> =
        std::sync::OnceLock::new();
    HOOKS.get_or_init(|| std::sync::Mutex::new(None))
}

/// Records the next remote submit and answers it without a server. `None` uses the real pairing.
#[cfg(test)]
pub(super) fn set_pair_hook(
    hook: Option<(
        std::sync::mpsc::Sender<PairAttempt>,
        Result<crate::credentials::StoredCredential, String>,
    )>,
) {
    *pair_hooks().lock().expect("pair hook") = hook.map(|(tx, result)| PairHook { tx, result });
}

#[cfg(test)]
fn pair_hook(
    host: &str,
    code: &str,
    expected: &Option<String>,
) -> Option<Result<crate::credentials::StoredCredential, String>> {
    let hooks = pair_hooks().lock().expect("pair hook");
    let hook = hooks.as_ref()?;
    let _ = hook.tx.send(PairAttempt {
        host: host.to_owned(),
        code: code.to_owned(),
        expected: expected.clone(),
    });
    Some(hook.result.clone())
}
