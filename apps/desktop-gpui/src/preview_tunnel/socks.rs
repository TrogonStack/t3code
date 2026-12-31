use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, lookup_host},
};
use url::Host;

pub(super) const SUCCEEDED: u8 = 0;
pub(super) const FAILURE: u8 = 1;
const NOT_ALLOWED: u8 = 2;
const COMMAND_NOT_SUPPORTED: u8 = 7;
const ADDRESS_NOT_SUPPORTED: u8 = 8;

#[derive(Debug, PartialEq)]
pub(super) enum Route {
    Tunnel(u16),
    Public(Vec<SocketAddr>),
}

pub(super) async fn reply(client: &mut TcpStream, code: u8) -> io::Result<()> {
    client.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

pub(super) async fn request(client: &mut TcpStream) -> io::Result<Option<Route>> {
    let version = client.read_u8().await?;
    let count = client.read_u8().await?;
    let mut methods = vec![0; count as usize];
    client.read_exact(&mut methods).await?;
    if version != 5 || !methods.contains(&0) {
        client.write_all(&[5, 0xff]).await?;
        return Ok(None);
    }
    client.write_all(&[5, 0]).await?;
    let mut header = [0; 4];
    client.read_exact(&mut header).await?;
    let [5, 1, 0, kind] = header else {
        reply(client, COMMAND_NOT_SUPPORTED).await?;
        return Ok(None);
    };
    let host = match kind {
        1 => Some(Host::Ipv4(Ipv4Addr::from(client.read_u32().await?))),
        4 => Some(Host::Ipv6(Ipv6Addr::from(client.read_u128().await?))),
        3 => {
            let len = client.read_u8().await?;
            let mut name = vec![0; len as usize];
            client.read_exact(&mut name).await?;
            std::str::from_utf8(&name).ok().and_then(parse_name)
        }
        _ => None,
    };
    let Some(host) = host else {
        reply(client, ADDRESS_NOT_SUPPORTED).await?;
        return Ok(None);
    };
    let route = route(host, client.read_u16().await?).await;
    if route.is_none() {
        reply(client, NOT_ALLOWED).await?;
    }
    Ok(route)
}

// Chromium also sends IP literals as SOCKS names, including unbracketed IPv6.
fn parse_name(name: &str) -> Option<Host> {
    let name = name.strip_suffix('.').unwrap_or(name);
    if let Ok(ip) = name.parse::<Ipv6Addr>() {
        return Some(Host::Ipv6(ip));
    }
    Host::parse(name).ok()
}

async fn route(host: Host, port: u16) -> Option<Route> {
    if port == 0 {
        return None;
    }
    let ip = match host {
        Host::Domain(name) => {
            if name == "localhost" || name.ends_with(".localhost") {
                return Some(Route::Tunnel(port));
            }
            if !name.contains('.') {
                return None;
            }
            let answers = lookup_host((name.as_str(), port)).await.ok()?;
            return public_route(answers);
        }
        Host::Ipv4(ip) => IpAddr::V4(ip),
        Host::Ipv6(ip) => IpAddr::V6(ip).to_canonical(),
    };
    if ip.is_loopback() {
        return Some(Route::Tunnel(port));
    }
    public_route([SocketAddr::new(ip, port)])
}

// A DNS answer never grants access to either machine's loopback. Connect only
// to the checked addresses, without a second lookup.
fn public_route(answers: impl IntoIterator<Item = SocketAddr>) -> Option<Route> {
    let addresses: Vec<_> = answers
        .into_iter()
        .filter(|addr| is_public(addr.ip().to_canonical()))
        .collect();
    (!addresses.is_empty()).then_some(Route::Public(addresses))
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !ip.is_loopback()
                && !ip.is_private()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && !matches!(
                    ip.octets(),
                    [0 | 224..=255, ..]
                        | [100, 64..=127, ..]
                        | [192, 0, 0, _]
                        | [192, 88, 99, _]
                        | [198, 18..=19, ..]
                )
        }
        // Global unicast, excluding protocol assignments, documentation and 6to4.
        IpAddr::V6(ip) => {
            matches!(ip.segments(), [0x2000..=0x3fff, ..])
                && !matches!(
                    ip.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..]
                )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn chromium_loopback_literals_and_names_always_use_the_tunnel() {
        for name in [
            "LOCALHOST.",
            "app.localhost",
            "127.9.8.7",
            "127.1",
            "[::1]",
            "::1",
            "::ffff:127.0.0.1",
        ] {
            assert_eq!(
                route(parse_name(name).unwrap(), 443).await,
                Some(Route::Tunnel(443)),
                "{name}"
            );
        }
    }

    #[test]
    fn public_assets_can_only_connect_to_checked_global_addresses() {
        let blocked = [
            "127.0.0.1",
            "0.0.0.0",
            "169.254.1.1",
            "192.168.1.1",
            "10.1.1.1",
            "100.64.0.1",
            "::1",
            "::",
            "fe80::1",
            "::ffff:127.0.0.1",
            "fd00::1",
            "2002:7f00:1::1",
        ]
        .map(|ip| SocketAddr::new(ip.parse().unwrap(), 443));
        assert_eq!(public_route(blocked), None);
        let public =
            ["1.1.1.1", "2606:4700:4700::1111"].map(|ip| SocketAddr::new(ip.parse().unwrap(), 443));
        assert_eq!(
            public_route(blocked.into_iter().chain(public)),
            Some(Route::Public(public.to_vec()))
        );
    }
}
