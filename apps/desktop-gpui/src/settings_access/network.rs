//! Sharing & access network rows: the desktop-owned exposure mode, the server-owned auth
//! policy and direct endpoints, and the Tailscale HTTPS setup model.

use super::endpoints::ServerDirectEndpoint;
use crate::desktop_settings::{DesktopSettings, ServerExposureMode};

/// `isServerNetworkAccessible`: a remote-reachable server always is; a loopback one only once
/// it advertises a direct endpoint (for example its Tailscale Serve URL).
pub fn is_server_network_accessible(
    auth_policy: Option<&str>,
    direct: &[ServerDirectEndpoint],
) -> bool {
    if auth_policy == Some("remote-reachable") {
        return true;
    }
    auth_policy == Some("loopback-browser") && !direct.is_empty()
}

/// `missingTailscaleEndpointDescription`: probing is skipped until network access or Serve is
/// on, so an absent endpoint then means "not checked", not "Tailscale is missing".
pub fn missing_tailscale_description(settings: &DesktopSettings) -> &'static str {
    if !settings.server_exposure_mode.is_network_accessible() && !settings.tailscale_serve_enabled {
        "Turn on Network access to detect Tailscale."
    } else {
        "Start Tailscale to set up HTTPS access through MagicDNS."
    }
}

/// The web's `isTailscaleServePortValid`: decimal digits only, an integer from 1 to 65535.
pub fn parse_port(input: &str) -> Option<u16> {
    let trimmed = input.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let port = trimmed.parse::<u32>().ok()?;
    (1..=65_535).contains(&port).then_some(port as u16)
}

/// `resolveTailscaleServeBaseUrl`: the endpoint keeps its host and takes the chosen HTTPS port.
pub fn tailscale_serve_base_url(
    endpoint_url: Option<&str>,
    port: u16,
    port_valid: bool,
) -> Option<String> {
    let raw = endpoint_url.filter(|url| !url.is_empty())?;
    if !port_valid {
        return Some(raw.to_owned());
    }
    let mut url = url::Url::parse(raw).ok()?;
    url.set_port(Some(port)).ok()?;
    Some(url.to_string().trim_end_matches('/').to_owned())
}

pub fn network_access_description(
    mode: ServerExposureMode,
    endpoint: Option<&str>,
    advertised_host: Option<&str>,
) -> String {
    if !mode.is_network_accessible() {
        return "Limited to this machine.".to_owned();
    }
    match endpoint {
        Some(endpoint) => format!("Reachable at {endpoint}"),
        None => match advertised_host {
            Some(host) => {
                format!("Exposed on all interfaces. Pairing links use {host}.")
            }
            None => "Exposed on all interfaces.".to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_access::endpoints::DirectEndpointKind;

    fn direct(kind: DirectEndpointKind, url: &str) -> ServerDirectEndpoint {
        ServerDirectEndpoint {
            kind,
            http_base_url: url.to_owned(),
        }
    }

    #[test]
    fn network_access_follows_the_auth_policy_and_direct_endpoints() {
        assert!(is_server_network_accessible(Some("remote-reachable"), &[]));
        assert!(!is_server_network_accessible(Some("loopback-browser"), &[]));
        assert!(is_server_network_accessible(
            Some("loopback-browser"),
            &[direct(
                DirectEndpointKind::Tailnet,
                "http://100.64.0.1:3773/"
            )]
        ));
        assert!(!is_server_network_accessible(None, &[]));
    }

    #[test]
    fn tailscale_port_validation_and_preview_match_the_web() {
        assert_eq!(parse_port("443"), Some(443));
        assert_eq!(parse_port(" 8443 "), Some(8443));
        assert_eq!(parse_port("0"), None);
        assert_eq!(parse_port("65536"), None);
        assert_eq!(parse_port("12x"), None);
        assert_eq!(parse_port(""), None);
        assert_eq!(
            tailscale_serve_base_url(Some("https://host.tailnet.ts.net/"), 8443, true).as_deref(),
            Some("https://host.tailnet.ts.net:8443")
        );
        assert_eq!(
            tailscale_serve_base_url(Some("https://host.tailnet.ts.net/"), 443, true).as_deref(),
            Some("https://host.tailnet.ts.net")
        );
        assert_eq!(
            tailscale_serve_base_url(Some("https://host.tailnet.ts.net/"), 0, false).as_deref(),
            Some("https://host.tailnet.ts.net/")
        );
        assert_eq!(tailscale_serve_base_url(None, 443, true), None);
    }
}
