//! Advertised endpoints for Sharing & access (`ConnectionsSettings.tsx`,
//! `AuthorizedClientsSettings.tsx`): the selected environment's own route plus the direct
//! endpoints its server reports. Pairing URLs always stay on the selected endpoint's origin.

use crate::environment_presentation::{self, RouteKind};
use crate::settings_labs::Environment;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AdvertisedEndpointProviderKind {
    Core,
    PrivateNetwork,
    Tunnel,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvertisedEndpointProvider {
    pub id: String,
    pub label: String,
    pub kind: AdvertisedEndpointProviderKind,
    pub is_addon: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostedHttpsCompatibility {
    Compatible,
    MixedContentBlocked,
    RequiresConfiguration,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DesktopAppCompatibility {
    Compatible,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvertisedEndpointCompatibility {
    pub hosted_https_app: HostedHttpsCompatibility,
    pub desktop_app: DesktopAppCompatibility,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EndpointReachability {
    Loopback,
    Lan,
    PrivateNetwork,
    Public,
}

impl EndpointReachability {
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Loopback => "loopback",
            Self::Lan => "lan",
            Self::PrivateNetwork => "private-network",
            Self::Public => "public",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EndpointSource {
    DesktopCore,
    DesktopAddon,
    Server,
    User,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EndpointStatus {
    Available,
    Unavailable,
    Unknown,
}

/// The `AdvertisedEndpoint` contract from `packages/contracts/src/remoteAccess.ts`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvertisedEndpoint {
    pub id: String,
    pub label: String,
    pub provider: AdvertisedEndpointProvider,
    pub http_base_url: String,
    pub ws_base_url: String,
    pub reachability: EndpointReachability,
    pub compatibility: AdvertisedEndpointCompatibility,
    pub source: EndpointSource,
    pub status: EndpointStatus,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub description: Option<String>,
}

impl AdvertisedEndpoint {
    pub fn is_tailscale_https(&self) -> bool {
        self.id.starts_with("tailscale-magicdns:")
    }

    /// `isQrShareableEndpoint`: unavailable endpoints are omitted; loopback would make a
    /// scanning device dial itself.
    pub fn qr_shareable(&self) -> bool {
        self.status != EndpointStatus::Unavailable
            && self.reachability != EndpointReachability::Loopback
    }

    /// `endpointDefaultPreferenceKey`. Native server-direct endpoints use their full id so two
    /// addresses of the same kind remain distinct preferences.
    pub fn preference_key(&self) -> String {
        if self.id.starts_with("desktop-loopback:") {
            return "desktop-core:loopback:http".to_owned();
        }
        if self.id.starts_with("desktop-lan:") {
            return "desktop-core:lan:http".to_owned();
        }
        if self.id.starts_with("tailscale-ip:") {
            return "tailscale:ip:http".to_owned();
        }
        if self.id.starts_with("vpn-ip:") {
            return self.id.clone();
        }
        if self.id.starts_with("tailscale-magicdns:") {
            return "tailscale:magicdns:https".to_owned();
        }
        if self.id.starts_with("server-direct-") || self.id.starts_with("server-route:") {
            return self.id.clone();
        }
        let scheme = url::Url::parse(&self.http_base_url)
            .ok()
            .map(|url| url.scheme().to_owned())
            .unwrap_or_else(|| "unknown".to_owned());
        format!(
            "{}:{}:{}:{}",
            self.provider.id,
            self.reachability.as_wire(),
            scheme,
            self.label
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DirectEndpointKind {
    Lan,
    Tailnet,
}

/// `ServerDirectEndpoint` from `packages/contracts/src/server.ts`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDirectEndpoint {
    pub kind: DirectEndpointKind,
    pub http_base_url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EndpointInventory {
    /// Every usable endpoint for the Share selector, including loopback.
    pub all: Vec<AdvertisedEndpoint>,
    /// The web's network-access list: loopback is listed once another device can reach an
    /// endpoint, so a local-only server stays collapsed to its loopback route.
    pub network: Vec<AdvertisedEndpoint>,
}

fn core_provider() -> AdvertisedEndpointProvider {
    AdvertisedEndpointProvider {
        id: "desktop-core".to_owned(),
        label: "Desktop".to_owned(),
        kind: AdvertisedEndpointProviderKind::Core,
        is_addon: false,
    }
}

fn tailscale_provider() -> AdvertisedEndpointProvider {
    AdvertisedEndpointProvider {
        id: "tailscale".to_owned(),
        label: "Tailscale".to_owned(),
        kind: AdvertisedEndpointProviderKind::PrivateNetwork,
        is_addon: true,
    }
}

fn vpn_provider() -> AdvertisedEndpointProvider {
    AdvertisedEndpointProvider {
        id: "vpn".to_owned(),
        label: "VPN".to_owned(),
        kind: AdvertisedEndpointProviderKind::PrivateNetwork,
        is_addon: true,
    }
}

fn server_provider() -> AdvertisedEndpointProvider {
    AdvertisedEndpointProvider {
        id: "server".to_owned(),
        label: "Server".to_owned(),
        kind: AdvertisedEndpointProviderKind::Core,
        is_addon: false,
    }
}

fn normalize_http_base_url(raw: &str) -> Option<String> {
    let mut url = url::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_path("/");
    url.set_query(None);
    url.set_fragment(None);
    Some(url.to_string())
}

fn endpoint_url_key(url: &str) -> String {
    url.trim_end_matches('/').to_ascii_lowercase()
}

fn ws_base_url(http_base_url: &str) -> Option<String> {
    let mut url = url::Url::parse(http_base_url).ok()?;
    url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
        .ok()?;
    Some(url.to_string())
}

pub fn is_loopback_url(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(host)) => {
            let host = host.trim_end_matches('.').to_ascii_lowercase();
            host == "localhost" || host.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

fn compatibility(http_base_url: &str) -> AdvertisedEndpointCompatibility {
    let https = url::Url::parse(http_base_url).is_ok_and(|url| url.scheme() == "https");
    AdvertisedEndpointCompatibility {
        hosted_https_app: if https {
            HostedHttpsCompatibility::Compatible
        } else {
            HostedHttpsCompatibility::MixedContentBlocked
        },
        desktop_app: DesktopAppCompatibility::Compatible,
    }
}

fn endpoint(
    id: String,
    label: String,
    http_base_url: String,
    reachability: EndpointReachability,
    provider: AdvertisedEndpointProvider,
    source: EndpointSource,
    is_default: bool,
) -> Option<AdvertisedEndpoint> {
    let http_base_url = normalize_http_base_url(&http_base_url)?;
    Some(AdvertisedEndpoint {
        id,
        label,
        provider,
        ws_base_url: ws_base_url(&http_base_url)?,
        compatibility: compatibility(&http_base_url),
        http_base_url,
        reachability,
        source,
        status: EndpointStatus::Available,
        is_default,
        description: None,
    })
}

fn connected_endpoint(raw: &str) -> Option<AdvertisedEndpoint> {
    let normalized = normalize_http_base_url(raw)?;
    let parsed = url::Url::parse(&normalized).ok()?;
    let loopback = is_loopback_url(&parsed);
    let host = parsed.host_str()?.to_owned();
    if loopback {
        let port = parsed.port_or_known_default().unwrap_or_default();
        return endpoint(
            format!("desktop-loopback:{port}"),
            "This machine".to_owned(),
            normalized,
            EndpointReachability::Loopback,
            core_provider(),
            EndpointSource::DesktopCore,
            false,
        );
    }
    match environment_presentation::classify_host(&host) {
        RouteKind::Loopback => unreachable!("loopback was handled above"),
        RouteKind::Lan => endpoint(
            format!("desktop-lan:{normalized}"),
            "Local network".to_owned(),
            normalized,
            EndpointReachability::Lan,
            core_provider(),
            EndpointSource::Server,
            false,
        ),
        RouteKind::Tailnet => {
            let ip = host.parse::<std::net::IpAddr>().is_ok();
            endpoint(
                if ip {
                    format!("tailscale-ip:{normalized}")
                } else {
                    format!("tailscale-magicdns:{normalized}")
                },
                if ip {
                    "Tailscale IP"
                } else {
                    "Tailscale HTTPS"
                }
                .to_owned(),
                normalized,
                EndpointReachability::PrivateNetwork,
                tailscale_provider(),
                EndpointSource::DesktopAddon,
                false,
            )
        }
        RouteKind::Vpn => endpoint(
            format!("vpn-ip:{normalized}"),
            "VPN IP".to_owned(),
            normalized,
            EndpointReachability::PrivateNetwork,
            vpn_provider(),
            EndpointSource::DesktopAddon,
            false,
        ),
        RouteKind::Public => endpoint(
            format!("server-route:{normalized}"),
            host,
            normalized,
            EndpointReachability::Public,
            server_provider(),
            EndpointSource::Server,
            false,
        ),
        RouteKind::Relay => endpoint(
            format!("server-route:{normalized}"),
            "T3 Connect".to_owned(),
            normalized,
            EndpointReachability::Public,
            server_provider(),
            EndpointSource::Server,
            false,
        ),
    }
}

fn direct_endpoint(
    direct: &ServerDirectEndpoint,
    first_lan: &mut bool,
) -> Option<AdvertisedEndpoint> {
    let normalized = normalize_http_base_url(&direct.http_base_url)?;
    match direct.kind {
        DirectEndpointKind::Lan => {
            let is_default = !*first_lan;
            *first_lan = true;
            endpoint(
                format!("server-direct-lan:{normalized}"),
                "Local network".to_owned(),
                normalized,
                EndpointReachability::Lan,
                server_provider(),
                EndpointSource::Server,
                is_default,
            )
        }
        DirectEndpointKind::Tailnet => {
            let host = url::Url::parse(&normalized)
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or_default();
            let ip = host.parse::<std::net::IpAddr>().is_ok();
            endpoint(
                if ip {
                    format!("tailscale-ip:{normalized}")
                } else {
                    format!("tailscale-magicdns:{normalized}")
                },
                if ip {
                    "Tailscale IP"
                } else {
                    "Tailscale HTTPS"
                }
                .to_owned(),
                normalized,
                EndpointReachability::PrivateNetwork,
                tailscale_provider(),
                EndpointSource::Server,
                false,
            )
        }
    }
}

/// Builds the endpoint inventory from one environment only. It never reads the app's current
/// origin or another environment's config, so a selected linked environment cannot inherit the
/// primary's URLs.
pub fn inventory(environment: &Environment, direct: &[ServerDirectEndpoint]) -> EndpointInventory {
    let mut endpoints = Vec::new();
    if !environment.connected {
        return EndpointInventory::default();
    }
    if let Some(current) = connected_endpoint(&environment.display_url) {
        endpoints.push(current);
    }
    let mut first_lan = false;
    for direct in direct {
        if let Some(endpoint) = direct_endpoint(direct, &mut first_lan) {
            if !endpoints.iter().any(|existing| {
                endpoint_url_key(&existing.http_base_url)
                    == endpoint_url_key(&endpoint.http_base_url)
            }) {
                endpoints.push(endpoint);
            }
        }
    }
    let network_accessible = endpoints
        .iter()
        .any(|endpoint| endpoint.reachability != EndpointReachability::Loopback);
    let network = if network_accessible {
        endpoints.clone()
    } else {
        Vec::new()
    };
    EndpointInventory {
        all: endpoints,
        network,
    }
}

/// The Tailscale HTTPS row the desktop shows even before Serve answers. A tailnet address means
/// Tailscale is running; the MagicDNS endpoint is only available once Serve answers the probe.
pub fn tailscale_https_endpoint(
    direct: &[ServerDirectEndpoint],
    serve_enabled: bool,
    network_accessible: bool,
    magic_dns_host: Option<&str>,
) -> Option<AdvertisedEndpoint> {
    let magic = direct.iter().find_map(|direct| {
        let normalized = normalize_http_base_url(&direct.http_base_url)?;
        let url = url::Url::parse(&normalized).ok()?;
        (direct.kind == DirectEndpointKind::Tailnet && url.scheme() == "https").then(|| {
            endpoint(
                format!("tailscale-magicdns:{normalized}"),
                "Tailscale HTTPS".to_owned(),
                normalized,
                EndpointReachability::PrivateNetwork,
                tailscale_provider(),
                EndpointSource::Server,
                false,
            )
        })
    });
    if let Some(magic) = magic {
        return magic;
    }
    let tailnet_running = direct
        .iter()
        .any(|direct| direct.kind == DirectEndpointKind::Tailnet)
        || (network_accessible && magic_dns_host.is_some());
    if !tailnet_running && !serve_enabled {
        return None;
    }
    let http_base_url = magic_dns_host
        .and_then(|host| {
            let host = host.trim().trim_end_matches('.');
            (!host.is_empty()
                && host
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-')))
            .then(|| normalize_http_base_url(&format!("https://{host}")))
            .flatten()
        })
        .unwrap_or_default();
    Some(AdvertisedEndpoint {
        id: if http_base_url.is_empty() {
            "tailscale-magicdns:pending".to_owned()
        } else {
            format!("tailscale-magicdns:{http_base_url}")
        },
        label: "Tailscale HTTPS".to_owned(),
        provider: tailscale_provider(),
        ws_base_url: if http_base_url.is_empty() {
            String::new()
        } else {
            ws_base_url(&http_base_url).unwrap_or_default()
        },
        http_base_url,
        reachability: EndpointReachability::PrivateNetwork,
        compatibility: AdvertisedEndpointCompatibility {
            hosted_https_app: HostedHttpsCompatibility::Unknown,
            desktop_app: DesktopAppCompatibility::Compatible,
        },
        source: EndpointSource::DesktopAddon,
        status: EndpointStatus::Unavailable,
        is_default: false,
        description: None,
    })
}

/// `selectPairingEndpoint`: an explicit preference, then the advertised default, then a
/// non-loopback endpoint, then an HTTPS-hosted-app-compatible endpoint.
pub fn select_pairing_endpoint<'a>(
    endpoints: &'a [AdvertisedEndpoint],
    default_key: Option<&str>,
) -> Option<&'a AdvertisedEndpoint> {
    let mut available = endpoints
        .iter()
        .filter(|endpoint| endpoint.status != EndpointStatus::Unavailable);
    if let Some(selected) = default_key.and_then(|key| {
        available
            .clone()
            .find(|endpoint| endpoint.preference_key() == key)
    }) {
        return Some(selected);
    }
    available
        .clone()
        .find(|endpoint| endpoint.is_default)
        .or_else(|| {
            available
                .clone()
                .find(|endpoint| endpoint.reachability != EndpointReachability::Loopback)
        })
        .or_else(|| {
            available.find(|endpoint| {
                endpoint.compatibility.hosted_https_app == HostedHttpsCompatibility::Compatible
            })
        })
}

/// `selectQrEndpointOption`: the row's explicit choice, then the preferred endpoint, then the
/// first QR-shareable option, then the first option at all.
pub fn select_share_endpoint<'a>(
    endpoints: &'a [AdvertisedEndpoint],
    selected_id: Option<&str>,
    default_key: Option<&str>,
) -> Option<&'a AdvertisedEndpoint> {
    let options = endpoints
        .iter()
        .filter(|endpoint| endpoint.status != EndpointStatus::Unavailable)
        .collect::<Vec<_>>();
    selected_id
        .and_then(|id| options.iter().copied().find(|endpoint| endpoint.id == id))
        .or_else(|| {
            default_key.and_then(|key| {
                options
                    .iter()
                    .copied()
                    .find(|endpoint| endpoint.preference_key() == key)
            })
        })
        .or_else(|| {
            options
                .iter()
                .copied()
                .find(|endpoint| endpoint.qr_shareable())
        })
        .or_else(|| options.first().copied())
}

pub fn endpoint_share_hint(endpoint: &AdvertisedEndpoint) -> &'static str {
    match endpoint.reachability {
        EndpointReachability::Lan => "Devices on the same network",
        EndpointReachability::PrivateNetwork => "Devices on your private network",
        EndpointReachability::Public => "Reachable from anywhere",
        EndpointReachability::Loopback => "Use the pairing code on this machine",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::PermissionState;
    use crate::projects::MachineKind;

    fn environment(display_url: &str) -> Environment {
        Environment {
            id: "primary".to_owned(),
            label: "Primary".to_owned(),
            address: String::new(),
            display_url: display_url.to_owned(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: true,
            permission: PermissionState::Unknown,
        }
    }

    fn direct(kind: DirectEndpointKind, url: &str) -> ServerDirectEndpoint {
        ServerDirectEndpoint {
            kind,
            http_base_url: url.to_owned(),
        }
    }

    #[test]
    fn tailscale_https_uses_the_server_remote_open_target_host() {
        let direct = [direct(
            DirectEndpointKind::Tailnet,
            "http://100.84.12.7:3773/",
        )];
        let endpoint = tailscale_https_endpoint(&direct, false, true, Some("host.tailnet.ts.net"))
            .expect("endpoint");
        assert_eq!(endpoint.http_base_url, "https://host.tailnet.ts.net/");
        assert_eq!(endpoint.ws_base_url, "wss://host.tailnet.ts.net/");
        assert_eq!(
            endpoint.id,
            "tailscale-magicdns:https://host.tailnet.ts.net/"
        );
        assert_eq!(endpoint.status, EndpointStatus::Unavailable);
        assert_eq!(
            tailscale_https_endpoint(&direct, false, true, Some("bad host/path"))
                .expect("pending endpoint")
                .id,
            "tailscale-magicdns:pending"
        );
        assert!(tailscale_https_endpoint(&direct, false, true, None).is_some());
        assert!(
            tailscale_https_endpoint(&[], false, false, Some("host.tailnet.ts.net")).is_none(),
            "a local-only server does not show a Tailscale endpoint"
        );
        assert!(
            tailscale_https_endpoint(&[], false, true, Some("host.tailnet.ts.net")).is_some(),
            "network access lets the saved server config supply the MagicDNS host"
        );
        assert!(
            tailscale_https_endpoint(&[], true, false, Some("host.tailnet.ts.net")).is_some(),
            "a saved Serve setting still needs the setup row"
        );
    }

    #[test]
    fn synthetic_advertised_endpoints_match_the_web_contract_shape() {
        let endpoint: AdvertisedEndpoint = serde_json::from_value(serde_json::json!({
            "id": "desktop-lan:http://192.168.1.42:3773",
            "label": "Local network",
            "provider": {
                "id": "desktop-core",
                "label": "Desktop",
                "kind": "core",
                "isAddon": false
            },
            "httpBaseUrl": "http://192.168.1.42:3773/",
            "wsBaseUrl": "ws://192.168.1.42:3773/",
            "reachability": "lan",
            "compatibility": {
                "hostedHttpsApp": "mixed-content-blocked",
                "desktopApp": "compatible"
            },
            "source": "desktop-core",
            "status": "available",
            "isDefault": true,
            "description": "Reachable from devices on the same network."
        }))
        .expect("advertised endpoint fixture");
        assert_eq!(endpoint.preference_key(), "desktop-core:lan:http");
        assert!(endpoint.qr_shareable());
    }

    #[test]
    fn endpoint_inventory_uses_only_the_selected_environment_and_its_direct_endpoints() {
        let mut primary = environment("http://127.0.0.1:3773");
        let endpoint_inventory = inventory(
            &primary,
            &[
                direct(DirectEndpointKind::Lan, "http://192.168.1.42:3773/"),
                direct(DirectEndpointKind::Tailnet, "http://100.84.12.7:3773/"),
            ],
        );
        assert_eq!(
            endpoint_inventory
                .all
                .iter()
                .map(|endpoint| endpoint.http_base_url.as_str())
                .collect::<Vec<_>>(),
            [
                "http://127.0.0.1:3773/",
                "http://192.168.1.42:3773/",
                "http://100.84.12.7:3773/",
            ]
        );
        assert_eq!(
            endpoint_inventory
                .network
                .iter()
                .map(|endpoint| endpoint.http_base_url.as_str())
                .collect::<Vec<_>>(),
            [
                "http://127.0.0.1:3773/",
                "http://192.168.1.42:3773/",
                "http://100.84.12.7:3773/",
            ]
        );
        let selected = select_pairing_endpoint(&endpoint_inventory.network, None).expect("default");
        assert_eq!(selected.http_base_url, "http://192.168.1.42:3773/");
        assert_eq!(
            super::super::shareable_pairing_url(&selected.http_base_url, "FIXTURE-CODE").as_deref(),
            Some("http://192.168.1.42:3773/pair#token=FIXTURE-CODE")
        );

        primary.display_url = "https://linked.example".to_owned();
        let linked = inventory(&primary, &[]);
        assert_eq!(linked.all.len(), 1);
        assert_eq!(linked.all[0].http_base_url, "https://linked.example/");
        assert_eq!(linked.network.len(), 1);
    }

    #[test]
    fn ipv4_ipv6_and_localhost_loopback_endpoints_are_code_only() {
        for base in [
            "http://127.0.0.1:3773",
            "http://127.8.9.10:3773",
            "http://[::1]:3773",
            "http://localhost:3773",
        ] {
            let inventory = inventory(&environment(base), &[]);
            assert_eq!(inventory.all.len(), 1, "{base}");
            assert_eq!(
                inventory.all[0].reachability,
                EndpointReachability::Loopback,
                "{base}"
            );
            assert!(!inventory.all[0].qr_shareable(), "{base}");
            assert!(inventory.network.is_empty(), "{base}");
            assert_eq!(
                super::super::shareable_pairing_url(base, "FIXTURE-CODE"),
                None,
                "{base}"
            );
        }
    }

    #[test]
    fn share_selection_prefers_the_saved_endpoint_and_skips_loopback_by_default() {
        let endpoints = inventory(
            &environment("http://[::1]:3773"),
            &[direct(DirectEndpointKind::Lan, "http://192.168.1.42:3773/")],
        );
        let default = select_pairing_endpoint(&endpoints.network, None).expect("default");
        let saved = default.preference_key();
        assert_eq!(
            select_share_endpoint(&endpoints.all, None, Some(&saved))
                .map(|endpoint| endpoint.id.as_str()),
            Some(default.id.as_str())
        );
        assert_eq!(
            select_share_endpoint(&endpoints.all, Some(&endpoints.all[0].id), Some(&saved))
                .map(|endpoint| endpoint.reachability),
            Some(EndpointReachability::Loopback)
        );
        let loopback = inventory(&environment("http://127.0.0.1:3773"), &[]);
        assert_eq!(
            select_share_endpoint(&loopback.all, None, None).map(|endpoint| endpoint.id.as_str()),
            Some(loopback.all[0].id.as_str())
        );
    }

    #[test]
    fn unavailable_endpoints_never_win_pairing_selection() {
        let mut endpoints = inventory(
            &environment("http://127.0.0.1:3773"),
            &[direct(DirectEndpointKind::Lan, "http://192.168.1.42:3773/")],
        );
        let unavailable = endpoints.network[1].id.clone();
        for endpoint in endpoints
            .all
            .iter_mut()
            .chain(endpoints.network.iter_mut())
            .filter(|endpoint| endpoint.id == unavailable)
        {
            endpoint.status = EndpointStatus::Unavailable;
        }
        assert!(select_pairing_endpoint(&endpoints.network, None).is_none());
        assert!(
            select_share_endpoint(&endpoints.all, None, None)
                .is_some_and(|endpoint| endpoint.reachability == EndpointReachability::Loopback)
        );
    }
}
