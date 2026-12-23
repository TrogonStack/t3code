use url::{Url, form_urlencoded};

pub struct Pairing {
    pub base: String,
    pub token: String,
}

pub type Scan = Result<Option<Pairing>, &'static str>;

fn link(text: &str) -> Option<Url> {
    let text = text.trim();
    if text.contains(['\\', '\r', '\n', '\t']) || !text.contains("://") {
        return None;
    }
    let url = Url::parse(text).ok()?;
    (url.has_host() && url.username().is_empty() && url.password().is_none()).then_some(url)
}

// Match the CLI, hosted /pair page and mobile app links in packages/shared/src/remote.ts.
fn pairing(text: &str) -> Option<Pairing> {
    let mut url = link(text)?;
    if url.scheme() == "t3code"
        || url.scheme().strip_prefix("t3code-").is_some_and(|channel| {
            !channel.is_empty() && channel.bytes().all(|b| b.is_ascii_lowercase())
        })
    {
        if url.host_str() != Some("pair") || url.port().is_some() || !matches!(url.path(), "" | "/")
        {
            return None;
        }
        let (_, inner) = url.query_pairs().find(|(key, _)| key == "pairingUrl")?;
        url = link(&inner)?;
    }
    if !matches!(url.scheme(), "http" | "https" | "ws" | "wss")
        || !matches!(url.path(), "/" | "/pair" | "/pair/")
    {
        return None;
    }
    let token = form_urlencoded::parse(url.fragment().unwrap_or_default().as_bytes())
        .chain(url.query_pairs())
        .find(|(key, value)| key == "token" && !value.trim().is_empty())?
        .1
        .trim()
        .to_owned();
    if token.contains(char::is_control) {
        return None;
    }
    let mut hosts = url.query_pairs().filter(|(key, _)| key == "host");
    if let Some((_, host)) = hosts.next() {
        if hosts.next().is_some() {
            return None;
        }
        let host = host.trim();
        let server = if host.contains("://") {
            link(host)?
        } else {
            link(&format!("https://{host}"))?
        };
        if server.query().is_some() || server.fragment().is_some() {
            return None;
        }
        url = server;
    }
    let scheme = match url.scheme() {
        "https" | "wss" => "https",
        "http" | "ws" => "http",
        _ => return None,
    };
    url.set_scheme(scheme).ok()?;
    Some(Pairing {
        base: url.origin().ascii_serialization(),
        token,
    })
}

pub fn result(status: i32, text: Option<&str>) -> Scan {
    match status {
        0 => text
            .and_then(pairing)
            .map(Some)
            .ok_or("Scan a T3 Code pairing QR code or enter the server details below."),
        1 => Ok(None),
        2 => Err(
            "Allow camera access in iPhone Settings to scan a QR code, or enter the server details below.",
        ),
        _ => Err("Camera unavailable. Try again or enter the server details below."),
    }
}

#[cfg(all(target_os = "ios", not(test)))]
pub fn scan(sender: async_channel::Sender<Scan>) {
    use std::ffi::{CStr, c_char, c_void};

    unsafe extern "C" {
        fn t3_scan_qr(context: *mut c_void, finish: extern "C" fn(*mut c_void, i32, *const c_char));
    }

    extern "C" fn finish(context: *mut c_void, status: i32, text: *const c_char) {
        // The camera returns the boxed sender exactly once. Its UTF-8 buffer lives only for this call.
        let sender = unsafe { Box::from_raw(context.cast::<async_channel::Sender<Scan>>()) };
        let text = if text.is_null() {
            None
        } else {
            unsafe { CStr::from_ptr(text) }.to_str().ok()
        };
        let _ = sender.try_send(result(status, text));
    }

    unsafe { t3_scan_qr(Box::into_raw(Box::new(sender)).cast(), finish) };
}

#[cfg(all(not(target_os = "ios"), not(test)))]
pub fn scan(sender: async_channel::Sender<Scan>) {
    let _ = sender.try_send(result(3, None));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cli_hosted_and_mobile_pairing_codes() {
        for (text, base) in [
            (
                "http://192.0.2.1:3773/pair#token=fixture%2Bcode",
                "http://192.0.2.1:3773",
            ),
            (
                "https://app.t3.codes/pair?host=https%3A%2F%2Fremote.test%2F&label=Desktop#token=fixture%2Bcode",
                "https://remote.test",
            ),
            (
                "t3code://pair?pairingUrl=https%3A%2F%2Fremote.test%2Fpair%23token%3Dfixture%252Bcode",
                "https://remote.test",
            ),
            (
                "t3code-nightly://pair?pairingUrl=wss%3A%2F%2Fremote.test%2Fpair%3Ftoken%3Dfixture%252Bcode",
                "https://remote.test",
            ),
            (
                "https://remote.test/?token=other#token=fixture%2Bcode",
                "https://remote.test",
            ),
        ] {
            let scan = pairing(text).unwrap();
            assert_eq!(scan.base, base);
            assert!(scan.token == "fixture+code");
        }
    }

    #[test]
    fn refuses_unrelated_and_ambiguous_codes_without_echoing_them() {
        for text in [
            "not a link",
            "https://remote.test/pair",
            "https://remote.test/sign-in?token=fixture",
            "https://remote.test/pair#token=%0A",
            "https://user@remote.test/pair#token=fixture",
            "t3code://open?pairingUrl=https%3A%2F%2Fremote.test%2Fpair%23token%3Dfixture",
            "https://app.t3.codes/pair?host=file:///local#token=fixture",
            "https://app.t3.codes/pair?host=one.test&host=two.test#token=fixture",
            "https://app.t3.codes/pair?host=https://user@remote.test#token=fixture",
        ] {
            assert!(matches!(result(0, Some(text)), Err(message) if !message.contains("fixture")));
        }
    }
}
