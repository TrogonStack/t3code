//! Reading the addresses people type and pages report.
use regex::Regex;
use std::sync::LazyLock;
use url::{Host, Url};

const NOT_WEB: [&str; 14] = [
    "about",
    "blob",
    "chrome",
    "data",
    "file",
    "ftp",
    "javascript",
    "mailto",
    "sms",
    "ssh",
    "tel",
    "view-source",
    "ws",
    "wss",
];

macro_rules! pattern {
    ($name:ident, $source:literal) => {
        static $name: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new($source).ok());
    };
}
pattern!(
    LOOPBACK,
    r"(?i)^(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1?\])(?::|/|$)"
);
pattern!(SCHEME, r"^([A-Za-z][A-Za-z\d+.-]*):");
pattern!(BARE_PORT, r"^[^/?#:@]+:\d+(?:[/?#]|$)");
pattern!(AUTHORITY, r"(?i)^(?:[a-z][a-z\d+.-]*://|https?:/)");

fn matches(pattern: &LazyLock<Option<Regex>>, text: &str) -> bool {
    pattern
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(text))
}

fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.');
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        None => false,
    }
}

/// The address a browser opens for what was typed, or nothing when it is not a web address.
pub fn normalize(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    let scheme = SCHEME
        .as_ref()?
        .captures(typed)
        .and_then(|found| Some(found.get(1)?.as_str().to_ascii_lowercase()));
    if scheme.as_deref().is_some_and(|s| NOT_WEB.contains(&s)) {
        return None;
    }
    let plain = matches(&LOOPBACK, typed);
    let explicit = matches(&AUTHORITY, typed)
        || matches!(scheme.as_deref(), Some("http" | "https")) && !matches(&BARE_PORT, typed);
    let candidate = match (explicit, plain) {
        (true, _) => typed.to_owned(),
        (false, true) => format!("http://{typed}"),
        (false, false) => format!("https://{typed}"),
    };
    let url = Url::parse(&candidate).ok().filter(is_web)?;
    if !explicit && !plain && is_loopback(&url) {
        return Url::parse(&format!("http://{typed}"))
            .ok()
            .map(String::from);
    }
    Some(url.into())
}

/// The host of an address with its port, or the address itself when it has none.
pub fn host(address: &str) -> String {
    let Some(url) = Url::parse(address).ok() else {
        return address.to_owned();
    };
    match (url.host_str(), url.port()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_owned(),
        _ => address.to_owned(),
    }
}

pub fn port(address: &str) -> String {
    Url::parse(address)
        .ok()
        .and_then(|url| url.port_or_known_default())
        .map_or_else(|| "?".into(), |port| port.to_string())
}

/// The address of one of the environment's own pages, for this device's tunnel to reach.
pub fn loopback(address: &str) -> Option<String> {
    let mut url = Url::parse(address).ok().filter(is_web)?;
    let unspecified = match url.host()? {
        Host::Domain(name) => {
            if name != "localhost" {
                return None;
            }
            false
        }
        Host::Ipv4(ip) if ip.is_unspecified() => true,
        Host::Ipv4(ip) => {
            if ip != std::net::Ipv4Addr::LOCALHOST {
                return None;
            }
            false
        }
        Host::Ipv6(ip) if ip.is_unspecified() => true,
        Host::Ipv6(ip) => {
            if !ip.is_loopback() {
                return None;
            }
            false
        }
    };
    if unspecified {
        url.set_host(Some("localhost")).ok()?;
    }
    Some(url.into())
}

/// Any web address as this device opens it. Empty for anything else, ready for one to be typed.
pub fn for_device(address: &str) -> String {
    loopback(address)
        .or_else(|| Url::parse(address).ok().filter(is_web).map(String::from))
        .unwrap_or_default()
}

/// Where this device reads a PDF that the streamed tab shows from the environment's own files.
///
/// Any site can serve a page at such a path, so only this environment's own address or its
/// loopback name count.
pub fn pdf(address: &str, base: &str) -> Option<String> {
    let url = Url::parse(address).ok().filter(is_web)?;
    let base = Url::parse(base).ok()?;
    let path = url.path();
    let own = url.origin() == base.origin() || is_loopback(&url);
    if !own || !path.starts_with("/api/assets/") || !path.to_ascii_lowercase().ends_with(".pdf") {
        return None;
    }
    let mut target = base;
    target.set_path(path);
    target.set_query(url.query());
    target.set_fragment(url.fragment());
    Some(target.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_addresses_open_like_in_the_other_clients() {
        for (typed, opened) in [
            (" localhost:3000/a ", Some("http://localhost:3000/a")),
            ("app.localhost:5173", Some("http://app.localhost:5173/")),
            ("[::1]:80", Some("http://[::1]/")),
            ("example.com", Some("https://example.com/")),
            ("example.com:8080/x", Some("https://example.com:8080/x")),
            ("HTTP://example.com", Some("http://example.com/")),
            ("mailto:a@b.c", None),
            ("javascript:alert(1)", None),
            ("custom://thing", None),
            ("", None),
        ] {
            assert_eq!(normalize(typed).as_deref(), opened, "{typed}");
        }
    }

    #[test]
    fn only_the_environments_own_pages_and_files_leave_the_stream() {
        let own = |address| loopback(address);
        assert_eq!(
            own("http://0.0.0.0:3000/a?b").as_deref(),
            Some("http://localhost:3000/a?b")
        );
        assert_eq!(own("https://example.com"), None);
        assert_eq!(own("ftp://localhost"), None);
        let base = "https://box.example:8443";
        assert_eq!(
            pdf("http://127.0.0.1:3773/api/assets/t/Plan.PDF?x=1", base).as_deref(),
            Some("https://box.example:8443/api/assets/t/Plan.PDF?x=1")
        );
        assert_eq!(pdf("https://evil.example/api/assets/t/a.pdf", base), None);
        assert_eq!(pdf("http://localhost/other/a.pdf", base), None);
    }
}
