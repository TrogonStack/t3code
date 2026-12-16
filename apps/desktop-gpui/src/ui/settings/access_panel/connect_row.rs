//! The Sharing & access T3 Connect row (`CloudLinkRow`): status, switch, sign-in, reachability
//! and its fix text, tunnel account links, and relay scope notices.

use super::*;
use crate::localization::settings_text as tr;
use crate::settings_access::{
    ConnectInput, T3_CONNECT_ACCOUNT_URL, T3CHAT_SUBSCRIPTION_URL, connect_view,
};

impl AccessPanel {
    pub(super) fn refresh_tunnel_usage(&mut self) {
        self.tunnel_usage = None;
        self.tunnel_usage_requested = false;
        self.tunnel_usage_task = None;
    }

    fn ensure_tunnel_usage(&mut self, cx: &mut Context<Self>) {
        if self.tunnel_usage_requested || !self.cloud.signed_in {
            return;
        }
        self.tunnel_usage_requested = true;
        let (tx, rx) = async_channel::bounded(1);
        cloud::spawn_tunnel_usage(move |result| {
            let _ = tx.send_blocking(result);
        });
        self.tunnel_usage_task = Some(cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = this.update(cx, |panel, cx| {
                    if panel.cloud.signed_in {
                        panel.tunnel_usage = result.ok().flatten();
                        cx.notify();
                    }
                });
            }
        }));
    }

    pub(super) fn t3_connect_rows(
        &mut self,
        environment: &Environment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let can_read = environment.connected
            && environment
                .permission
                .grants(crate::permissions::ScopeRequirement::RelayRead);
        let can_manage = Self::can_manage_relay(environment);
        let link_loaded = matches!(self.cloud_link, CloudLink::Loaded(None));
        let view = connect_view(ConnectInput {
            connected: environment.connected,
            can_read_relay: can_read,
            can_manage_relay: can_manage,
            can_configure_relay: Self::can_configure_relay(environment),
            signed_in: self.cloud.signed_in,
            signing_in: self.cloud.signing_in,
            connect_denial: self.connect_denial(cx),
            link: self.cloud_link_facts(),
            link_loaded,
            pending: self.cloud_link_pending()
                || self.cloud_preferences_pending.is_some()
                || self.cloud_environment_link_pending.is_some(),
            cloud_error: self.cloud.error.as_deref(),
        });
        if !view.show_row {
            return Vec::new();
        }
        let theme = Tokens::of(cx);
        let control = if view.scope_notice {
            div().into_any_element()
        } else if view.sign_in {
            let enabled = self.connect_denial(cx).is_none() && !view.signing_in;
            xs_button(
                "settings-access-t3-connect-sign-in",
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(|| "settings-access-t3-connect-sign-in".to_owned())
            .child(if view.signing_in {
                tr("Waiting for browser")
            } else {
                tr("Sign in")
            })
            .when(enabled, |button| {
                button.on_click(|_, _, _| cloud::spawn_sign_in())
            })
            .into_any_element()
        } else if view.show_switch {
            let toggle: Toggle = Rc::new({
                let view = cx.entity();
                move |_, cx| {
                    view.update(cx, |this, cx| this.toggle_t3_connect(cx));
                }
            });
            self.cloud_switch_control(
                "settings-access-t3-connect-switch",
                view.checked,
                view.switch_disabled,
                view.disabled_reason.clone(),
                toggle,
                window,
                cx,
            )
        } else {
            div().into_any_element()
        };
        let mut container = v_flex().child(row(
            tr("T3 Connect"),
            view.description.clone(),
            None,
            control,
            true,
            cx,
        ));
        if let Some(status) = view.status.clone() {
            container = container.child(
                div()
                    .px_4()
                    .pb_3()
                    .debug_selector(|| "settings-access-t3-connect-status".to_owned())
                    .child(if view.status_is_error {
                        problem(status, cx).into_any_element()
                    } else {
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(status)
                            .into_any_element()
                    }),
            );
        }
        if let Some((text, help)) = view.unreachable.clone() {
            container = container.child(
                v_flex()
                    .px_4()
                    .pb_3()
                    .gap_1()
                    .debug_selector(|| "settings-access-t3-connect-reachability".to_owned())
                    .child(problem(text, cx))
                    .child(
                        div()
                            .id("settings-access-t3-connect-more-info")
                            .debug_selector(|| "settings-access-t3-connect-more-info".to_owned())
                            .cursor_pointer()
                            .text_xs()
                            .text_color(theme.foreground)
                            .child(tr("More info"))
                            .on_click(move |_, _, cx| cx.open_url(&help)),
                    ),
            );
        }
        if view.tunnel_links {
            self.ensure_tunnel_usage(cx);
            let usage = self.tunnel_usage.as_ref();
            if let Some(usage) = usage {
                container = container.child(
                    div()
                        .px_4()
                        .pb_2()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .debug_selector(|| "settings-access-t3-connect-usage".to_owned())
                        .child(format!("{} of {} tunnels in use", usage.used, usage.limit)),
                );
                if let Some(upgrade) = usage.upgrade {
                    let copy = match upgrade {
                        crate::relay::TunnelUpgrade::Link => {
                            "Link T3 Chat Pro for up to 10 tunnels, or Premier for up to 100."
                        }
                        crate::relay::TunnelUpgrade::Pro => {
                            "Upgrade to T3 Chat Pro for up to 10 tunnels, or Premier for up to 100."
                        }
                        crate::relay::TunnelUpgrade::Premier => {
                            "Upgrade to T3 Chat Premier for up to 100 tunnels."
                        }
                    };
                    container = container.child(
                        div()
                            .px_4()
                            .pb_2()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .debug_selector(|| "settings-access-t3-connect-upgrade".to_owned())
                            .child(copy),
                    );
                }
            }
            let mut links = h_flex().px_4().pb_3().gap_2().items_center();
            let show_upgrade = usage.is_none_or(|usage| usage.upgrade.is_some());
            let show_manage = usage.is_none_or(|usage| usage.used >= usage.limit);
            if show_upgrade {
                links = links.child(
                    xs_button(
                        "settings-access-t3-connect-get-more-tunnels",
                        Variant::Outline,
                        true,
                        cx,
                    )
                    .debug_selector(|| "settings-access-t3-connect-get-more-tunnels".to_owned())
                    .child(tr("Get more tunnels"))
                    .on_click(|_, _, cx| cx.open_url(T3CHAT_SUBSCRIPTION_URL)),
                );
            }
            if show_manage {
                links = links.child(
                    xs_button(
                        "settings-access-t3-connect-manage-tunnels",
                        Variant::Outline,
                        true,
                        cx,
                    )
                    .debug_selector(|| "settings-access-t3-connect-manage-tunnels".to_owned())
                    .child(tr("Manage tunnels"))
                    .on_click(|_, _, cx| cx.open_url(T3_CONNECT_ACCOUNT_URL)),
                );
            }
            container = container.child(links);
        }
        vec![
            container
                .id("settings-access-t3-connect")
                .debug_selector(|| "settings-access-t3-connect".to_owned())
                .into_any_element(),
        ]
    }

    fn toggle_t3_connect(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        let Some(facts) = self.cloud_link_facts().cloned() else {
            return;
        };
        if !Self::can_manage_relay(&environment)
            || self.cloud_link_pending()
            || self.cloud_preferences_pending.is_some()
            || self.cloud_environment_link_pending.is_some()
            || self.connect_denial(cx).is_some()
        {
            return;
        }
        let managed_tunnel = !facts.tunnel_active();
        let publish = facts.publish_agent_activity;
        if self.needs_relay_configuration(&environment, managed_tunnel, publish) {
            return;
        }
        self.start_cloud_environment_change(&environment, managed_tunnel, publish, cx);
    }
}
