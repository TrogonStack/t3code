//! External Markdown images are anonymous. Never reuse the environment's authenticated client.
use super::uploads::Picked;
use std::{net::IpAddr, time::Duration};
use tokio::io::AsyncWriteExt;
use url::{Host, Url};

pub(super) const LIMIT: usize = 10 * 1024 * 1024;

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => !matches!(
            v.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(v) => {
            matches!(v.segments(), [0x2000..=0x3fff, ..])
                && !matches!(
                    v.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002 | 0x3fff, ..]
                )
        }
    }
}

pub(crate) fn allowed(url: &Url) -> bool {
    matches!(url.scheme(), "https" | "http")
        && url.username().is_empty()
        && url.password().is_none()
        && match url.host() {
            Some(Host::Domain(name)) => {
                let name = name.trim_end_matches('.');
                name.contains('.') && !name.ends_with(".local") && !name.ends_with(".localhost")
            }
            Some(Host::Ipv4(ip)) => public(ip.into()),
            Some(Host::Ipv6(ip)) => public(ip.into()),
            None => false,
        }
}

async fn download(mut url: Url) -> Option<Vec<u8>> {
    for _ in 0..=3 {
        if !allowed(&url) {
            return None;
        }
        let mut client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
        // Pin the checked answers so a second DNS lookup cannot redirect to a private address.
        if let Some(name) = url.domain() {
            let addresses: Vec<_> = tokio::net::lookup_host((name, url.port_or_known_default()?))
                .await
                .ok()?
                .collect();
            if addresses.is_empty() || !addresses.iter().all(|addr| public(addr.ip())) {
                return None;
            }
            client = client.resolve_to_addrs(name, &addresses);
        }
        let mut response = client.build().ok()?.get(url.clone()).send().await.ok()?;
        if response.status().is_redirection() {
            url = url
                .join(
                    response
                        .headers()
                        .get(reqwest::header::LOCATION)?
                        .to_str()
                        .ok()?,
                )
                .ok()?;
            continue;
        }
        if response.status() != reqwest::StatusCode::OK
            || response.content_length().is_some_and(|n| n > LIMIT as u64)
        {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if chunk.len() > LIMIT - bytes.len() {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        return Some(bytes);
    }
    None
}

fn format(bytes: &[u8]) -> Option<&'static str> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let kind = match reader.format()? {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpeg",
        image::ImageFormat::Gif => "gif",
        image::ImageFormat::WebP => "webp",
        _ => return None,
    };
    let (w, h) = reader.into_dimensions().ok()?;
    (w > 0 && h > 0 && w.max(h) <= 16384 && w.checked_mul(h)? <= 16_777_216).then_some(kind)
}

/// Websites still serve their icon in the Windows format.
fn icon(bytes: &[u8]) -> Option<Vec<u8>> {
    if !bytes.starts_with(&[0, 0, 1, 0]) {
        return None;
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image::load_from_memory_with_format(bytes, image::ImageFormat::Ico)
        .ok()?
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    Some(png.into_inner())
}

/// The bytes of a picture that is written out in its own address.
fn written(url: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let (kind, data) = url.strip_prefix("data:")?.split_once(',')?;
    let mut bytes = Vec::with_capacity(data.len());
    let mut rest = data.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(if byte == b'%' {
            let pair = [rest.next()?, rest.next()?];
            u8::from_str_radix(std::str::from_utf8(&pair).ok()?, 16).ok()?
        } else {
            byte
        });
    }
    if kind.ends_with(";base64") {
        base64::engine::general_purpose::STANDARD.decode(bytes).ok()
    } else {
        Some(bytes)
    }
}

fn prepare(bytes: Vec<u8>) -> Option<(&'static str, Vec<u8>)> {
    if let Some(kind) = format(&bytes) {
        return Some((kind, bytes));
    }
    if let Some(icon) = icon(&bytes) {
        return Some(("png", icon));
    }
    if bytes.len() > 256 * 1024 {
        return None;
    }
    use resvg::{tiny_skia, usvg};
    // Render SVG as inert pixels. Embedded images must not initiate further reads.
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _| None),
            resolve_data: Box::new(|_, _, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(std::str::from_utf8(&bytes).ok()?, &options).ok()?;
    let size = tree.size();
    let scale = (2048. / size.width().max(size.height())).min(2.);
    let mut canvas = tiny_skia::Pixmap::new(
        (size.width() * scale).ceil() as u32,
        (size.height() * scale).ceil() as u32,
    )?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut canvas.as_mut(),
    );
    let png = canvas.encode_png().ok()?;
    (png.len() <= LIMIT).then_some(("png", png))
}

pub(crate) async fn fetch(url: &str) -> Option<Picked> {
    if let Some(bytes) = written(url) {
        return save(bytes).await;
    }
    let bytes = tokio::time::timeout(Duration::from_secs(20), download(Url::parse(url).ok()?))
        .await
        .ok()??;
    save(bytes).await
}

pub(super) async fn save(bytes: Vec<u8>) -> Option<Picked> {
    let (kind, bytes) = tokio::task::spawn_blocking(move || prepare(bytes))
        .await
        .ok()??;
    let path = std::env::temp_dir().join(crate::compose::new_id().ok()?);
    let mut dst = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
        .await
        .ok()?;
    let file = Picked {
        path,
        reference: None,
        name: format!("image.{kind}"),
        mime: format!("image/{kind}"),
        size: bytes.len() as u64,
        is_pasted_text: false,
    };
    dst.write_all(&bytes).await.ok()?;
    dst.flush().await.ok()?;
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn images_only_use_public_web_destinations_and_recognized_formats() {
        for addr in [
            "http://127.1",
            "https://[::ffff:127.0.0.1]",
            "http://169.254.169.254",
            "https://192.168.0.1",
            "http://[fd00::1]",
            "https://name@example.com",
            "file:///test",
            "https://example.local",
        ] {
            assert!(!allowed(&Url::parse(addr).unwrap()), "{addr}");
        }
        assert!(allowed(&Url::parse("https://example.com/photo").unwrap()));
        assert!(public("2606:4700:4700::1111".parse().unwrap()));
        assert_eq!(format(b"<html>error</html>"), None);
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(2, 3)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        assert_eq!(format(png.get_ref()), Some("png"));
        let (_, svg) = prepare(br#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40"/></svg>"#.to_vec()).unwrap();
        assert_eq!(format(&svg), Some("png"));
    }
}
