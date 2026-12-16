//! Sharing & access network rows: Network access, Tailscale HTTPS, the endpoint setup and
//! disable actions, and their confirmation dialogs. Desktop-owned values live in
//! `desktop-settings.json`; the running backend keeps its started values until restart.

use super::super::devices_panel::widgets::{button, dialog_of, field, labeled, problem};
use super::*;
use crate::desktop_settings::{DesktopSettings, ServerExposureMode};
use crate::localization::settings_text as tr;
use crate::settings_access::{
    is_server_network_accessible, missing_tailscale_description, network_access_description,
    parse_port, tailscale_serve_base_url,
};

#[derive(Clone)]
pub(super) struct TailscaleSetupDialog {
    pub(super) endpoint_url: Option<String>,
    pub(super) port: Entity<InputState>,
}

impl AccessPanel {
    pub(super) fn can_view_local_backend(&self, environment: &Environment) -> bool {
        environment.id == PRIMARY_ENVIRONMENT
            && environment.connected
            && environment
                .permission
                .grants(crate::permissions::ScopeRequirement::EnvironmentMaintain)
    }

    pub(super) fn can_manage_local_backend(&self, environment: &Environment) -> bool {
        self.desktop_managed && self.can_view_local_backend(environment)
    }

    pub(super) fn remote_clients_denial(&self, cx: &App) -> Option<String> {
        self.devices
            .read(cx)
            .config_facts()
            .managed_policy
            .as_ref()
            .and_then(crate::providers::ManagedPolicy::remote_clients_denial)
    }

    pub(super) fn network_access_rows(
        &self,
        environment: &Environment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !self.can_view_local_backend(environment) {
            return Vec::new();
        }
        if self.desktop_managed {
            vec![self.network_access_row(environment, window, cx)]
        } else {
            vec![self.read_only_network_access_row(window, cx)]
        }
    }

    fn network_access_row(
        &self,
        environment: &Environment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let inventory = self.endpoint_inventory(environment, cx);
        let default = self.default_network_endpoint(environment, &inventory);
        let description = network_access_description(
            self.exposure.active.server_exposure_mode,
            default
                .as_ref()
                .map(|endpoint| endpoint.http_base_url.as_str()),
            None,
        );
        let view = cx.entity();
        let toggle: Toggle = Rc::new(move |_, cx| {
            view.update(cx, |this, cx| this.open_network_access_confirm(cx));
        });
        let denial = (!self
            .exposure
            .desired
            .server_exposure_mode
            .is_network_accessible())
        .then(|| self.remote_clients_denial(cx))
        .flatten();
        let enabled = !self.exposure.updating && denial.is_none();
        let control = div()
            .id("settings-access-network-access-switch")
            .debug_selector(|| "settings-access-network-access-switch".to_owned())
            .when(!enabled, |control| control.opacity(0.55))
            .child(switch(
                "settings-access-network-access-toggle",
                self.exposure
                    .desired
                    .server_exposure_mode
                    .is_network_accessible(),
                toggle,
                window,
                cx,
            ))
            .into_any_element();
        let theme = Tokens::of(cx);
        let mut container = v_flex().child(row(
            tr("Network access"),
            description,
            None,
            control,
            true,
            cx,
        ));
        if let Some(error) = self.exposure.error.clone().or(denial) {
            container = container.child(
                div()
                    .px_4()
                    .pb_3()
                    .debug_selector(|| "settings-access-network-access-error".to_owned())
                    .child(problem(error, cx)),
            );
        } else if self.exposure.updating {
            container = container.child(
                div()
                    .px_4()
                    .pb_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .debug_selector(|| "settings-access-network-access-restarting".to_owned())
                    .child(tr("Restarting T3 Code…")),
            );
        }
        container
            .id("settings-access-network-access")
            .debug_selector(|| "settings-access-network-access".to_owned())
            .into_any_element()
    }

    fn read_only_network_access_row(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let facts = self.devices.read(cx).config_facts();
        let network_accessible =
            is_server_network_accessible(facts.auth_policy.as_deref(), &facts.direct_endpoints);
        let description = if network_accessible {
            tr(
                "Remote access is already configured. Change network exposure where the server starts.",
            )
        } else if facts.auth_policy.as_deref() == Some("loopback-browser") {
            tr(
                "Only this machine can connect. Restart with a non-loopback host for remote pairing.",
            )
        } else {
            tr("Network exposure information is unavailable.")
        };
        let show_switch = matches!(
            facts.auth_policy.as_deref(),
            Some("remote-reachable" | "loopback-browser")
        );
        let control = if show_switch {
            div()
                .id("settings-access-network-access-readonly-switch")
                .debug_selector(|| "settings-access-network-access-readonly-switch".to_owned())
                .opacity(0.55)
                .tooltip(tooltip(
                    tr("Network exposure changes restart the backend and must be controlled where the server process is launched."),
                ))
                .child(switch(
                    "settings-access-network-access-readonly-toggle",
                    network_accessible,
                    Rc::new(|_, _| {}),
                    window,
                    cx,
                ))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        row(tr("Network access"), description, None, control, true, cx)
            .id("settings-access-network-access-readonly")
            .debug_selector(|| "settings-access-network-access-readonly".to_owned())
            .into_any_element()
    }

    pub(super) fn open_network_access_confirm(&mut self, cx: &mut Context<Self>) {
        if self.exposure.updating {
            return;
        }
        let next = match self.exposure.desired.server_exposure_mode {
            ServerExposureMode::LocalOnly => ServerExposureMode::NetworkAccessible,
            ServerExposureMode::NetworkAccessible => ServerExposureMode::LocalOnly,
        };
        if next.is_network_accessible() && self.remote_clients_denial(cx).is_some() {
            return;
        }
        self.confirm = Some(AccessConfirm::NetworkAccess(next));
        cx.notify();
    }

    pub(super) fn confirm_network_access(
        &mut self,
        mode: ServerExposureMode,
        cx: &mut Context<Self>,
    ) {
        let mut settings = self.exposure.desired.clone();
        settings.server_exposure_mode = mode;
        self.save_exposure(settings, cx);
        self.confirm = None;
        cx.notify();
    }

    pub(super) fn save_exposure(&mut self, settings: DesktopSettings, cx: &mut Context<Self>) {
        if self.exposure.updating {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        if !self.can_manage_local_backend(&environment) {
            self.exposure.error =
                Some("Your session does not have permission to change network access.".to_owned());
            cx.notify();
            return;
        }
        let opens_network = settings.server_exposure_mode.is_network_accessible()
            && settings.server_exposure_mode != self.exposure.desired.server_exposure_mode;
        let changes_serve = settings.tailscale_serve_enabled
            && (!self.exposure.desired.tailscale_serve_enabled
                || settings.tailscale_serve_port != self.exposure.desired.tailscale_serve_port);
        if (opens_network || changes_serve)
            && let Some(denial) = self.remote_clients_denial(cx)
        {
            self.exposure.error = Some(denial);
            cx.notify();
            return;
        }
        match self.desktop_settings_path.as_deref() {
            Some(path) => match settings.save_to(path) {
                Ok(()) => {
                    self.exposure.desired = settings;
                    self.exposure.error = None;
                }
                Err(error) => {
                    self.exposure.error = Some(format!("Could not save the setting: {error}"));
                    cx.notify();
                    return;
                }
            },
            None => {
                self.exposure.desired = settings;
                self.exposure.error = None;
            }
        }
        if self.exposure.restart_required() {
            self.restart_exposure(cx);
        }
        cx.notify();
    }

    fn restart_exposure(&mut self, cx: &mut Context<Self>) {
        if !self.desktop_managed || self.exposure.updating {
            return;
        }
        let desired = self.exposure.desired.clone();
        let restart = self.restart_backend.clone();
        self.exposure.updating = true;
        self.exposure.error = None;
        #[cfg(test)]
        {
            let result = restart(desired.clone());
            self.finish_restart(desired, result, cx);
        }
        #[cfg(not(test))]
        {
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let result = restart(desired.clone());
                let _ = tx.send_blocking((desired, result));
            });
            cx.spawn(async move |this, cx| {
                if let Ok((desired, result)) = rx.recv().await {
                    let _ = this.update(cx, |panel, cx| panel.finish_restart(desired, result, cx));
                }
            })
            .detach();
        }
    }

    fn finish_restart(
        &mut self,
        desired: DesktopSettings,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.exposure.updating = false;
        match result {
            Ok(()) => {
                self.exposure.active = desired;
                self.exposure.error = None;
            }
            Err(message) => {
                self.exposure.error = Some(format!("Could not restart T3 Code: {message}"));
            }
        }
        self.sync_local_tailscale(cx);
        cx.notify();
    }

    pub(super) fn tailscale_https_row(
        &self,
        environment: &Environment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.can_manage_local_backend(environment) {
            return None;
        }
        let facts = self.devices.read(cx).config_facts();
        let endpoint = self.tailscale_endpoint(&facts, cx);
        let available = endpoint
            .as_ref()
            .is_some_and(|endpoint| endpoint.status == settings_access::EndpointStatus::Available);
        let description = match &endpoint {
            Some(endpoint) if available => endpoint.http_base_url.clone(),
            Some(_) => {
                tr("Use Tailscale Serve to expose this backend through a MagicDNS HTTPS URL.")
            }
            None => missing_tailscale_description(&self.exposure.active).to_owned(),
        };
        let view = cx.entity();
        let control = endpoint
            .clone()
            .map(|endpoint| {
                let toggle: Toggle = Rc::new(move |window, cx| {
                    view.update(cx, |this, cx| {
                        if this.exposure.updating {
                            return;
                        }
                        if available {
                            this.confirm = Some(AccessConfirm::TailscaleDisable);
                            cx.notify();
                        } else {
                            this.open_tailscale_setup(endpoint.clone(), window, cx);
                        }
                    });
                });
                div()
                    .id("settings-access-tailscale-https-switch")
                    .debug_selector(|| "settings-access-tailscale-https-switch".to_owned())
                    .when(self.exposure.updating, |control| control.opacity(0.55))
                    .child(switch(
                        "settings-access-tailscale-https-toggle",
                        available,
                        toggle,
                        window,
                        cx,
                    ))
                    .into_any_element()
            })
            .unwrap_or_else(|| div().into_any_element());
        let theme = Tokens::of(cx);
        let mut container = v_flex().child(row(
            tr("Tailscale HTTPS"),
            description,
            None,
            control,
            true,
            cx,
        ));
        if !available
            && let Some(denial) = facts
                .managed_policy
                .as_ref()
                .and_then(crate::providers::ManagedPolicy::remote_clients_denial)
        {
            container = container.child(
                div()
                    .px_4()
                    .pb_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .debug_selector(|| "settings-access-tailscale-managed".to_owned())
                    .child(denial),
            );
        }
        if self.exposure.updating {
            container = container.child(
                div()
                    .px_4()
                    .pb_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr("Restarting T3 Code…")),
            );
        }
        if let Some(error) = &self.exposure.error {
            container = container.child(
                div()
                    .px_4()
                    .pb_3()
                    .debug_selector(|| "settings-access-tailscale-error".to_owned())
                    .child(problem(error.clone(), cx)),
            );
        }
        Some(
            container
                .id("settings-access-tailscale-https")
                .debug_selector(|| "settings-access-tailscale-https".to_owned())
                .into_any_element(),
        )
    }

    pub(super) fn open_tailscale_setup(
        &mut self,
        endpoint: settings_access::AdvertisedEndpoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.exposure.updating
            || !self
                .selected_environment(cx)
                .is_some_and(|environment| self.can_manage_local_backend(&environment))
            || self.remote_clients_denial(cx).is_some()
        {
            return;
        }
        let port = self.exposure.desired.tailscale_serve_port;
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, cx| {
            state.set_value(port.to_string(), window, cx)
        });
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.tailscale_setup = Some(TailscaleSetupDialog {
            endpoint_url: (!endpoint.http_base_url.is_empty()).then_some(endpoint.http_base_url),
            port: input,
        });
        cx.notify();
    }

    pub(super) fn tailscale_setup_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(dialog) = self.tailscale_setup.clone() else {
            return div().into_any_element();
        };
        let raw = dialog.port.read(cx).value().to_string();
        let port = parse_port(&raw);
        let valid = port.is_some();
        let preview =
            tailscale_serve_base_url(dialog.endpoint_url.as_deref(), port.unwrap_or(0), valid);
        let theme = Tokens::of(cx);
        let endpoint_preview = v_flex()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.border.opacity(0.7))
            .bg(theme.muted.opacity(0.2))
            .px_3()
            .py_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground)
                    .child(tr("HTTPS endpoint")),
            )
            .child(
                div()
                    .id("settings-access-tailscale-setup-preview")
                    .debug_selector(|| "settings-access-tailscale-setup-preview".to_owned())
                    .mt_1()
                    .truncate()
                    .text_sm()
                    .child(
                        preview
                            .clone()
                            .unwrap_or_else(|| tr("Pending MagicDNS endpoint")),
                    ),
            );
        let body = vec![
            labeled(
                tr("HTTPS port"),
                field(&dialog.port, self.exposure.updating, window, cx),
            )
            .into_any_element(),
            if valid {
                div().into_any_element()
            } else {
                problem(tr("Enter a port from 1 to 65535."), cx).into_any_element()
            },
            endpoint_preview.into_any_element(),
        ];
        let accept = cx.entity();
        let dismiss = cx.entity();
        let dismiss_backdrop = dismiss.clone();
        let footer = vec![
            button(
                "settings-access-tailscale-setup-cancel",
                Variant::Outline,
                !self.exposure.updating,
                cx,
            )
            .debug_selector(|| "settings-access-tailscale-setup-cancel".to_owned())
            .child(tr("Cancel"))
            .on_click(move |_, _, cx| {
                dismiss.update(cx, |this, cx| {
                    if !this.exposure.updating {
                        this.tailscale_setup = None;
                        cx.notify();
                    }
                });
            })
            .into_any_element(),
            button(
                "settings-access-tailscale-setup-enable",
                Variant::Primary,
                valid && !self.exposure.updating,
                cx,
            )
            .debug_selector(|| "settings-access-tailscale-setup-enable".to_owned())
            .child(if self.exposure.updating {
                tr("Saving…")
            } else {
                tr("Enable")
            })
            .on_click(move |_, _, cx| {
                accept.update(cx, |this, cx| this.confirm_tailscale_setup(cx));
            })
            .into_any_element(),
        ];
        dialog_of(
            "settings-access-tailscale-setup",
            448.,
            "Set up Tailscale HTTPS?",
            "Restart T3 Code after saving to enable Tailscale Serve and proxy HTTPS traffic to this backend.",
            body,
            footer,
            move |_, cx| {
                dismiss_backdrop.update(cx, |this, cx| {
                    if !this.exposure.updating {
                        this.tailscale_setup = None;
                        cx.notify();
                    }
                });
            },
            cx,
        )
    }

    pub(super) fn confirm_tailscale_setup(&mut self, cx: &mut Context<Self>) {
        if self.exposure.updating || !self.desktop_managed {
            return;
        }
        let Some(dialog) = self.tailscale_setup.clone() else {
            return;
        };
        let Some(port) = parse_port(&dialog.port.read(cx).value().to_string()) else {
            return;
        };
        let mut settings = self.exposure.desired.clone();
        settings.tailscale_serve_enabled = true;
        settings.tailscale_serve_port = port;
        self.save_exposure(settings, cx);
        self.tailscale_setup = None;
        cx.notify();
    }

    pub(super) fn confirm_tailscale_disable(&mut self, cx: &mut Context<Self>) {
        if self.exposure.updating || !self.desktop_managed {
            return;
        }
        let mut settings = self.exposure.desired.clone();
        settings.tailscale_serve_enabled = false;
        self.save_exposure(settings, cx);
        self.confirm = None;
        cx.notify();
    }
}
