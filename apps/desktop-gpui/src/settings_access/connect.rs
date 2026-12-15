//! The T3 Connect row (`CloudLinkRow` in `SavedEnvironmentRows.tsx`): the environment's
//! cloud-link state, its reachability text, and the tunnel account links.

use serde::Deserialize;

pub(crate) const T3CHAT_SUBSCRIPTION_URL: &str = "https://t3.chat/settings/subscription";
pub(crate) const T3_CONNECT_ACCOUNT_URL: &str = "https://t3.chat/";

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CloudLinkFacts {
    pub(crate) linked: bool,
    pub(crate) managed_tunnel_active: Option<bool>,
    #[serde(default)]
    pub(crate) link_revoked: bool,
    pub(crate) tunnel_hostname: Option<String>,
    pub(crate) reachability: Option<CloudReachability>,
    #[serde(default)]
    pub(crate) publish_agent_activity: bool,
    #[serde(default)]
    pub(crate) hold_webhooks_while_offline: bool,
    #[serde(default)]
    pub(crate) linkable_here: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CloudReachability {
    pub(crate) status: String,
    #[serde(default)]
    pub(crate) ready_connections: Option<i64>,
    #[serde(default)]
    pub(crate) protocol: Option<String>,
    #[serde(default)]
    pub(crate) cause: Option<String>,
    #[serde(default)]
    pub(crate) reason: Option<String>,
    #[serde(default)]
    pub(crate) hint: Option<String>,
    #[serde(default)]
    pub(crate) fix: Option<String>,
}

impl CloudLinkFacts {
    pub(crate) fn tunnel_active(&self) -> bool {
        !self.link_revoked && self.managed_tunnel_active.unwrap_or(self.linked)
    }

    pub(crate) fn linkable_here(&self) -> bool {
        self.linkable_here.unwrap_or(true)
    }
}

/// `formatConnectReachable`.
pub(crate) fn format_reachable(reachability: &CloudReachability) -> String {
    let mut parts = vec!["Tunnel connected".to_owned()];
    if let Some(count) = reachability.ready_connections {
        parts.push(format!(
            "{count} connection{}",
            if count == 1 { "" } else { "s" }
        ));
    }
    if let Some(protocol) = reachability.protocol.as_deref() {
        parts.push(protocol.to_uppercase());
    }
    parts.join(" · ")
}

/// `connectReachabilityHelpUrl`: the troubleshooting section for a reachability cause.
pub(crate) fn reachability_help_url(cause: &str) -> String {
    let section = match cause {
        "not_linked" => "sign-in-account-or-link-problems",
        "connector_not_running" | "connector_not_ready" | "no_connector" => {
            "the-hosts-tunnel-is-offline"
        }
        "edge_unreachable" => "port-7844-is-blocked-on-the-host",
        "origin_unreachable" | "unexpected_response" => {
            "the-tunnel-works-but-t3-code-does-not-answer"
        }
        "dns_failed" | "timeout" => "the-t3-connect-address-does-not-resolve-or-answer",
        _ => "t3-connect-returned-an-error",
    };
    format!(
        "https://github.com/pingdotgg/t3code/blob/main/docs/user/t3-connect-troubleshooting.md#{section}"
    )
}

/// The unreachable line: reason, hint, `Fix: …`, and the More info link.
pub(crate) fn unreachable_text(reachability: &CloudReachability) -> String {
    let mut parts = Vec::new();
    if let Some(reason) = reachability.reason.as_deref() {
        parts.push(reason.to_owned());
    }
    if let Some(hint) = reachability.hint.as_deref() {
        parts.push(hint.to_owned());
    }
    if let Some(fix) = reachability.fix.as_deref() {
        parts.push(format!("Fix: {fix}"));
    }
    parts.join(" ")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TurnOn {
    Here,
    Policy,
    OnHost,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConnectView {
    pub(crate) show_row: bool,
    pub(crate) scope_notice: bool,
    pub(crate) show_switch: bool,
    pub(crate) checked: bool,
    pub(crate) switch_disabled: bool,
    pub(crate) disabled_reason: Option<String>,
    pub(crate) sign_in: bool,
    pub(crate) signing_in: bool,
    pub(crate) description: String,
    pub(crate) status: Option<String>,
    pub(crate) status_is_error: bool,
    pub(crate) unreachable: Option<(String, String)>,
    pub(crate) tunnel_links: bool,
}

pub(crate) struct ConnectInput<'a> {
    pub(crate) connected: bool,
    pub(crate) can_read_relay: bool,
    pub(crate) can_manage_relay: bool,
    pub(crate) can_configure_relay: bool,
    pub(crate) signed_in: bool,
    pub(crate) signing_in: bool,
    pub(crate) connect_denial: Option<String>,
    pub(crate) link: Option<&'a CloudLinkFacts>,
    pub(crate) link_loaded: bool,
    pub(crate) pending: bool,
    pub(crate) cloud_error: Option<&'a str>,
}

/// The state `ConfiguredCloudLinkRow` renders. `link` is absent while loading or after a failed
/// read; `link_loaded` distinguishes a failed read from a signed-out empty state.
pub(crate) fn connect_view(input: ConnectInput<'_>) -> ConnectView {
    let hidden = ConnectView {
        show_row: false,
        scope_notice: false,
        show_switch: false,
        checked: false,
        switch_disabled: true,
        disabled_reason: None,
        sign_in: false,
        signing_in: false,
        description: String::new(),
        status: None,
        status_is_error: false,
        unreachable: None,
        tunnel_links: false,
    };
    if !input.connected || (!input.can_read_relay && !input.can_manage_relay) {
        return hidden;
    }
    if !input.can_read_relay {
        return ConnectView {
            show_row: true,
            scope_notice: true,
            description:
                "To edit these settings, pair this connection with both View relay and Manage relay permissions."
                    .to_owned(),
            ..hidden
        };
    }
    let Some(facts) = input.link else {
        let show_switch =
            input.connect_denial.is_some() || (input.can_manage_relay && input.can_configure_relay);
        let description = if !show_switch {
            "Run `t3 connect link` on the host, then restart T3 Code there.".to_owned()
        } else if let Some(denial) = input.connect_denial.as_ref() {
            denial.clone()
        } else if !input.signed_in {
            "Sign in to make this environment available to your other devices through T3 Connect."
                .to_owned()
        } else {
            "Make this environment available to your other devices through T3 Connect.".to_owned()
        };
        return ConnectView {
            show_row: true,
            show_switch,
            switch_disabled: true,
            disabled_reason: (!input.can_manage_relay).then(|| {
                "Your session does not have permission to manage T3 Connect access.".to_owned()
            }),
            sign_in: show_switch && !input.signed_in,
            signing_in: input.signing_in,
            description,
            status: input
                .link_loaded
                .then(|| "Could not load T3 Connect settings.".to_owned()),
            status_is_error: input.link_loaded || input.cloud_error.is_some(),
            tunnel_links: show_switch && input.signed_in && input.connect_denial.is_none(),
            ..hidden
        };
    };
    let tunnel_active = facts.tunnel_active();
    let link_revoked = facts.link_revoked;
    let turn_on = if input.connect_denial.is_some() {
        TurnOn::Policy
    } else if facts.linkable_here()
        && input.can_read_relay
        && input.can_manage_relay
        && input.can_configure_relay
    {
        TurnOn::Here
    } else {
        TurnOn::OnHost
    };
    let show_switch = turn_on != TurnOn::OnHost || tunnel_active;
    let signed_out = !input.signed_in;
    let desired_managed_tunnel = !tunnel_active;
    let replaces_link = (desired_managed_tunnel || facts.publish_agent_activity)
        && (!facts.linked || link_revoked || tunnel_active != desired_managed_tunnel);
    let needs_configure = !input.can_configure_relay && input.link.is_some() && replaces_link;
    let disabled_reason = if !input.can_manage_relay {
        Some("Your session does not have permission to manage T3 Connect access.".to_owned())
    } else if needs_configure {
        Some(
            "This connection needs the relay configuration permission to configure T3 Connect."
                .to_owned(),
        )
    } else {
        None
    };
    let switch_disabled = !input.can_manage_relay
        || signed_out
        || input.pending
        || needs_configure
        || disabled_reason.is_some();
    let reachability = tunnel_active
        .then_some(facts.reachability.as_ref())
        .flatten();
    let unreachable = reachability.and_then(|reachability| {
        (reachability.status == "unreachable").then(|| {
            (
                unreachable_text(reachability),
                reachability_help_url(reachability.cause.as_deref().unwrap_or_default()),
            )
        })
    });
    let description = if !show_switch {
        if link_revoked {
            "This environment was removed from T3 Connect. Run `t3 connect link` on the host to link it again."
                .to_owned()
        } else {
            "Run `t3 connect link` on the host, then restart T3 Code there.".to_owned()
        }
    } else if let Some(denial) = input.connect_denial.as_ref()
        && !tunnel_active
    {
        denial.clone()
    } else if signed_out {
        "Sign in to make this environment available to your other devices through T3 Connect."
            .to_owned()
    } else if link_revoked {
        "This environment was removed from T3 Connect. Turn it on to link it again.".to_owned()
    } else if tunnel_active {
        match reachability.map(|reachability| reachability.status.as_str()) {
            Some("unreachable") => {
                "T3 Connect is on, but other devices cannot reach this environment.".to_owned()
            }
            Some("reachable") => {
                "This environment is available to your other devices through T3 Connect.".to_owned()
            }
            _ => "T3 Connect is on. Reachability has not been checked yet.".to_owned(),
        }
    } else {
        "Make this environment available to your other devices through T3 Connect.".to_owned()
    };
    let reachable = reachability
        .filter(|reachability| reachability.status == "reachable")
        .map(format_reachable);
    let status = input
        .cloud_error
        .map(str::to_owned)
        .or_else(|| (!input.link_loaded).then(|| "Could not load T3 Connect settings.".to_owned()))
        .or_else(|| reachable.clone());
    ConnectView {
        show_row: true,
        scope_notice: false,
        show_switch,
        checked: tunnel_active,
        switch_disabled,
        disabled_reason,
        sign_in: signed_out && show_switch,
        signing_in: input.signing_in,
        description,
        status,
        status_is_error: input.cloud_error.is_some() || !input.link_loaded,
        unreachable,
        tunnel_links: show_switch && !signed_out && input.connect_denial.is_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linked() -> CloudLinkFacts {
        CloudLinkFacts {
            linked: true,
            managed_tunnel_active: Some(true),
            link_revoked: false,
            tunnel_hostname: Some("env.example.com".to_owned()),
            reachability: None,
            publish_agent_activity: false,
            hold_webhooks_while_offline: false,
            linkable_here: Some(true),
        }
    }

    fn input(link: Option<&CloudLinkFacts>) -> ConnectInput<'_> {
        ConnectInput {
            connected: true,
            can_read_relay: true,
            can_manage_relay: true,
            can_configure_relay: true,
            signed_in: true,
            signing_in: false,
            connect_denial: None,
            link,
            link_loaded: true,
            pending: false,
            cloud_error: None,
        }
    }

    #[test]
    fn reachable_text_matches_the_web_formatter() {
        let reachability = CloudReachability {
            status: "reachable".to_owned(),
            ready_connections: Some(1),
            protocol: Some("quic".to_owned()),
            cause: None,
            reason: None,
            hint: None,
            fix: None,
        };
        assert_eq!(
            format_reachable(&reachability),
            "Tunnel connected · 1 connection · QUIC"
        );
        assert!(reachability_help_url("dns_failed").ends_with(
            "t3-connect-troubleshooting.md#the-t3-connect-address-does-not-resolve-or-answer"
        ));
    }

    #[test]
    fn signed_out_shows_sign_in_and_scope_notice_hides_the_switch() {
        let facts = linked();
        let view = connect_view(ConnectInput {
            signed_in: false,
            ..input(Some(&facts))
        });
        assert!(view.show_switch && view.sign_in && view.switch_disabled);
        let view = connect_view(ConnectInput {
            can_read_relay: false,
            ..input(Some(&facts))
        });
        assert!(view.scope_notice && !view.show_switch);
        let view = connect_view(ConnectInput {
            can_manage_relay: false,
            ..input(Some(&facts))
        });
        assert_eq!(
            view.disabled_reason.as_deref(),
            Some("Your session does not have permission to manage T3 Connect access.")
        );
    }

    #[test]
    fn unreachable_row_carries_the_fix_and_help_link() {
        let mut facts = linked();
        facts.reachability = Some(CloudReachability {
            status: "unreachable".to_owned(),
            ready_connections: None,
            protocol: None,
            cause: Some("timeout".to_owned()),
            reason: Some("The tunnel did not answer.".to_owned()),
            hint: Some("Check the host network.".to_owned()),
            fix: Some("Restart the host.".to_owned()),
        });
        let view = connect_view(input(Some(&facts)));
        assert_eq!(
            view.description,
            "T3 Connect is on, but other devices cannot reach this environment."
        );
        let (text, help) = view.unreachable.expect("unreachable");
        assert_eq!(
            text,
            "The tunnel did not answer. Check the host network. Fix: Restart the host."
        );
        assert!(help.ends_with("the-t3-connect-address-does-not-resolve-or-answer"));
    }
}
