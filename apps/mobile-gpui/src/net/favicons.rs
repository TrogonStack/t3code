use super::{Access, Event, Session, rpc};
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use gpui::{Image, ImageFormat};
use reqwest::{Client, Url};
use resvg::{tiny_skia, usvg};
use serde_json::json;
use std::{collections::HashMap, io::Cursor, time::Duration};
use tokio::time::Instant;

const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;
const SIZE: u32 = 96;

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Request {
    pub epoch: u64,
    pub root: String,
    pub path: Option<String>,
}

pub(crate) struct Reply {
    pub request: Request,
    pub image: Option<Image>,
}

pub(super) struct Calls {
    base: Option<Url>,
    client: Client,
    pending: HashMap<String, (Request, Instant)>,
    downloads: FuturesUnordered<BoxFuture<'static, Reply>>,
}

impl Calls {
    pub(super) fn new(base: &str) -> Self {
        Self {
            base: Url::parse(base).ok(),
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(TIMEOUT)
                .build()
                .expect("static asset client configuration"),
            pending: HashMap::new(),
            downloads: FuturesUnordered::new(),
        }
    }

    pub(super) fn request(
        &mut self,
        rpc: &mut Session,
        access: Access,
        request: Request,
    ) -> Option<String> {
        if !access.read || request.epoch != access.epoch || request.root.trim().is_empty() {
            return None;
        }
        let mut resource = json!({ "_tag": "project-favicon", "cwd": request.root });
        if let Some(path) = &request.path
            && !path.is_empty()
        {
            resource["path"] = json!(path);
        }
        let (id, frame) = rpc
            .request::<rpc::AssetsCreateUrl>(&json!({ "resource": resource }))
            .ok()?;
        self.pending.insert(id, (request, Instant::now() + TIMEOUT));
        Some(frame)
    }

    pub(super) fn expire(&mut self, now: Instant) -> Vec<(String, Reply)> {
        self.pending
            .extract_if(|_, (_, deadline)| *deadline <= now)
            .map(|(id, (request, _))| {
                (
                    id,
                    Reply {
                        request,
                        image: None,
                    },
                )
            })
            .collect()
    }

    pub(super) fn receive(&mut self, event: &Event) -> bool {
        let (id, path) = match event {
            Event::Done { request_id, value } => (request_id, value["relativeUrl"].as_str()),
            Event::Failed { request_id, .. } => (request_id, None),
            _ => return false,
        };
        let Some((request, _)) = self.pending.remove(id) else {
            return false;
        };
        let url = self
            .base
            .as_ref()
            .zip(path)
            .and_then(|(base, path)| resolve(base, path));
        let client = self.client.clone();
        self.downloads.push(Box::pin(async move {
            let image = match url {
                Some(url) => download::<SIZE>(client, url).await,
                None => None,
            };
            Reply { request, image }
        }));
        true
    }

    pub(super) async fn next(&mut self) -> Reply {
        match self.downloads.next().await {
            Some(reply) => reply,
            None => std::future::pending().await,
        }
    }
}

// A signed asset belongs to one paired route. Never forward it across redirects
// or let URL normalization turn a filename into another endpoint.
pub(super) fn resolve(base: &Url, path: &str) -> Option<Url> {
    let (ticket, file) = path.strip_prefix("/api/assets/")?.split_once('/')?;
    if path.len() > 8192
        || ticket.is_empty()
        || !ticket
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        || file.is_empty()
        || file.contains(['/', '\\'])
        || file == "project-favicon-missing"
        || !matches!(base.scheme(), "http" | "https")
        || !base.username().is_empty()
        || base.password().is_some()
    {
        return None;
    }
    let url = base.join(path).ok()?;
    (url.origin() == base.origin()
        && url.path() == path
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

pub(super) async fn download<const SIDE: u32>(client: Client, url: Url) -> Option<Image> {
    let mut response = client.get(url).send().await.ok()?;
    if response.status() != reqwest::StatusCode::OK
        || response
            .content_length()
            .is_some_and(|n| n > MAX_SOURCE_BYTES as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > MAX_SOURCE_BYTES - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    tokio::task::spawn_blocking(move || thumbnail::<SIDE>(&bytes))
        .await
        .ok()?
}

fn thumbnail<const SIDE: u32>(bytes: &[u8]) -> Option<Image> {
    let png = if let Ok(format) = image::guess_format(bytes) {
        use image::ImageFormat::*;
        if !matches!(format, Png | Jpeg | Ico | WebP | Bmp | Gif) {
            return None;
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(32 * 1024 * 1024);
        let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
        reader.limits(limits);
        let bitmap = reader.decode().ok()?.thumbnail(SIDE, SIDE);
        let mut output = Cursor::new(Vec::new());
        bitmap.write_to(&mut output, Png).ok()?;
        output.into_inner()
    } else {
        // The source comes from a remote checkout. Do not resolve local or
        // embedded images, and bound the target regardless of the SVG viewport.
        if bytes.len() > 256 * 1024 {
            return None;
        }
        let options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_string: Box::new(|_, _| None),
                resolve_data: Box::new(|_, _, _| None),
            },
            ..Default::default()
        };
        let tree = usvg::Tree::from_str(std::str::from_utf8(bytes).ok()?, &options).ok()?;
        let size = tree.size();
        let scale = SIDE as f32 / size.width().max(size.height());
        let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(
            (SIDE as f32 - size.width() * scale) / 2.,
            (SIDE as f32 - size.height() * scale) / 2.,
        );
        let mut canvas = tiny_skia::Pixmap::new(SIDE, SIDE)?;
        resvg::render(&tree, transform, &mut canvas.as_mut());
        if canvas.pixels().iter().all(|p| p.alpha() == 0) {
            return None;
        }
        canvas.encode_png().ok()?
    };
    Some(Image::from_bytes(ImageFormat::Png, png))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_the_current_readable_connection_can_mint_a_project_favicon() {
        let mut rpc = Session::new();
        let mut calls = Calls::new("https://one.test");
        let mut access = Access {
            epoch: 2,
            ..Default::default()
        };
        let request = Request {
            epoch: 2,
            root: "/project".into(),
            path: Some("logo.png".into()),
        };
        assert!(calls.request(&mut rpc, access, request.clone()).is_none());
        access.read = true;
        access.epoch = 3;
        assert!(calls.request(&mut rpc, access, request.clone()).is_none());
        access.epoch = 2;
        let frame = calls.request(&mut rpc, access, request.clone()).unwrap();
        let frame: serde_json::Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(frame["tag"], "assets.createUrl");
        assert_eq!(
            frame["payload"]["resource"],
            json!({
                "_tag":"project-favicon", "cwd":"/project", "path":"logo.png"
            })
        );
        assert!(calls.receive(&Event::Done {
            request_id: frame["id"].as_str().unwrap().to_owned(),
            value: json!({"relativeUrl":"/api/assets/synthetic/project-favicon-missing"}),
        }));
        let reply = calls.next().await;
        assert!(reply.request == request && reply.image.is_none());
    }

    #[test]
    fn only_an_asset_on_the_paired_route_can_load() {
        let base = Url::parse("https://one.test").unwrap();
        let path = "/api/assets/synthetic.example/v1-logo%20icon.png";
        assert_eq!(resolve(&base, path).unwrap().path(), path);
        for path in [
            "//two.test/api/assets/synthetic/a",
            "https://two.test/api/assets/synthetic/a",
            "/api/assets/synthetic/%2e%2e",
            "/api/assets/synthetic/project-favicon-missing",
            "/api/assets/synthetic/a#b",
            "/api/assets/synthetic/a/b",
        ] {
            assert!(resolve(&base, path).is_none());
        }
    }

    #[test]
    fn a_remote_icon_is_a_bounded_static_image_without_external_resources() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="20000"><rect width="100%" height="100%"/></svg>"#;
        let png = thumbnail::<SIZE>(svg).unwrap();
        let raster = image::load_from_memory(png.bytes()).unwrap();
        assert_eq!((raster.width(), raster.height()), (SIZE, SIZE));
        assert!(thumbnail::<SIZE>(png.bytes()).is_some());
        let external = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><image href="missing.png" width="16" height="16"/></svg>"#;
        assert!(thumbnail::<SIZE>(external).is_none());
    }
}
