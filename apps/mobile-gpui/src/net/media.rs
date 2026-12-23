use super::{Access, Session, context_file, rpc};
use serde_json::json;

pub enum Request {
    Remote {
        epoch: u64,
        url: String,
        reply: async_channel::Sender<super::uploads::Picked>,
    },
    File(Box<context_file::Request>),
    Fetch(Box<super::fetch::Request>),
    Lookup(Box<super::lookup::Request>),
    /// `picture` turns the file into an image GPUI draws.
    Asset {
        epoch: u64,
        thread: String,
        asset: Asset,
        picture: bool,
        reply: async_channel::Sender<super::uploads::Picked>,
    },
    Html {
        epoch: u64,
        attachment: String,
        reply: async_channel::Sender<String>,
    },
    /// The full item, with the output that thread events leave out.
    Item {
        epoch: u64,
        thread: String,
        item: String,
        reply: async_channel::Sender<Result<Option<Box<super::activity::Activity>>, String>>,
    },
}

/// Something that the machine of a thread serves.
#[derive(Clone, PartialEq, Debug)]
pub enum Asset {
    File(String),
    /// A picture in the output of a tool, by its place among them.
    Output {
        item: String,
        index: usize,
    },
    /// The icon of an app on that machine.
    App {
        by_name: bool,
        app: String,
    },
}

impl Asset {
    pub fn name(&self) -> &str {
        match self {
            Self::File(path) => file_name(path),
            Self::Output { .. } => "Image",
            Self::App { app, .. } => app,
        }
    }

    pub fn key(&self) -> String {
        match self {
            Self::File(path) => format!("workspace:{path}"),
            Self::Output { item, index } => format!("tool-output:{index}:{item}"),
            Self::App { by_name, app } => format!("app-icon:{by_name}:{app}"),
        }
    }

    pub fn read(key: &str) -> Option<Self> {
        if let Some(path) = key.strip_prefix("workspace:") {
            return Some(Self::File(path.to_owned()));
        }
        if let Some(rest) = key.strip_prefix("app-icon:") {
            let (by_name, app) = rest.split_once(':')?;
            return Some(Self::App {
                by_name: by_name == "true",
                app: app.to_owned(),
            });
        }
        let (index, item) = key.strip_prefix("tool-output:")?.split_once(':')?;
        Some(Self::Output {
            item: item.to_owned(),
            index: index.parse().ok()?,
        })
    }

    pub fn is_file(&self) -> bool {
        matches!(self, Self::File(_))
    }
}

struct GetTurnItem;
impl rpc::Method for GetTurnItem {
    const TAG: &'static str = "orchestration.getTurnItem";
    type Payload = serde_json::Value;
    type Success = serde_json::Value;
}

impl Request {
    pub(super) fn item_frame(
        rpc: &mut Session,
        access: Access,
        epoch: u64,
        thread: &str,
        item: &str,
    ) -> Option<(String, String)> {
        if !access.read || access.epoch != epoch {
            return None;
        }
        rpc.request::<GetTurnItem>(&json!({"threadId":thread,"itemId":item}))
            .ok()
    }

    pub(super) fn asset_frame(
        rpc: &mut Session,
        access: Access,
        epoch: u64,
        thread: &str,
        asset: &Asset,
        picture: bool,
    ) -> Option<(String, String)> {
        if !access.read || access.epoch != epoch {
            return None;
        }
        let resource = match asset {
            Asset::File(path) => {
                if !access.files_read || path.len() > 4096 {
                    return None;
                }
                let mut resource = json!({"_tag":"media-file","threadId":thread,"path":path});
                if !picture {
                    resource["disposition"] = "attachment".into();
                }
                resource
            }
            Asset::Output { item, index } => {
                json!({"_tag":"tool-output-image","threadId":thread,"itemId":item,"index":index})
            }
            Asset::App { by_name, app } => {
                let app = if *by_name {
                    json!({"_tag":"display-name","displayName":app})
                } else {
                    json!({"_tag":"app-id","appId":app})
                };
                json!({"_tag":"native-app-icon","app":app})
            }
        };
        rpc.request::<rpc::AssetsCreateUrl>(&json!({"resource":resource}))
            .ok()
    }

    pub(super) fn html_frame(
        rpc: &mut Session,
        access: Access,
        epoch: u64,
        id: &str,
    ) -> Option<(String, String)> {
        if !access.read
            || access.epoch != epoch
            || !id.ends_with("-html")
            || id.len() > 256
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return None;
        }
        rpc.request::<rpc::AssetsCreateUrl>(&json!({"resource":{"_tag":"attachment", "attachmentId":id, "fileName":"Page.html", "mimeType":"text/html","disposition":"inline"}})).ok()
    }
}

/// Downloads a file whose size is not known before.
pub(super) async fn asset(
    url: reqwest::Url,
    asset: &Asset,
    picture: bool,
) -> Option<super::uploads::Picked> {
    use tokio::io::AsyncWriteExt;
    let limit = if picture {
        super::remote_image::LIMIT
    } else {
        100 * 1024 * 1024
    };
    let mut response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .ok()?
        .get(url)
        .send()
        .await
        .ok()?;
    if response.status() != reqwest::StatusCode::OK
        || response.content_length().is_some_and(|n| n > limit as u64)
    {
        return None;
    }
    if picture {
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if chunk.len() > limit - bytes.len() {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        let mut file = super::remote_image::save(bytes).await?;
        file.name = asset.name().to_owned();
        return Some(file);
    }
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map_or("application/octet-stream", str::trim)
        .to_owned();
    let target = std::env::temp_dir().join(crate::compose::new_id().ok()?);
    let mut output = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&target)
        .await
        .ok()?;
    let mut file = super::uploads::Picked {
        path: target,
        reference: None,
        name: asset.name().to_owned(),
        mime,
        size: 0,
        is_pasted_text: false,
    };
    while let Some(chunk) = response.chunk().await.ok()? {
        file.size += chunk.len() as u64;
        if file.size > limit as u64 {
            return None;
        }
        output.write_all(&chunk).await.ok()?;
    }
    output.flush().await.ok()?;
    Some(file)
}

pub fn file_name(path: &str) -> &str {
    let end = path.trim_end_matches(['/', '\\']);
    end.rsplit(['/', '\\']).next().unwrap_or(end)
}

pub(super) async fn html(url: reqwest::Url) -> Option<String> {
    const LIMIT: usize = 4 * 1024 * 1024;
    let mut response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .ok()?
        .get(url)
        .header(reqwest::header::ACCEPT, "text/html")
        .send()
        .await
        .ok()?;
    if response.status() != reqwest::StatusCode::OK
        || response.content_length().is_some_and(|n| n > LIMIT as u64)
        || !response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)?
            .to_str()
            .ok()?
            .split(';')
            .next()?
            .trim()
            .eq_ignore_ascii_case("text/html")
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
    String::from_utf8(bytes)
        .ok()
        .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn artifact_requests_only_sign_in_scope_html() {
        let mut rpc = Session::new();
        let access = Access {
            read: true,
            epoch: 4,
            ..Default::default()
        };
        for (epoch, id) in [
            (3, "saved-html"),
            (4, "../bad-html"),
            (4, "asset"),
            (4, "bad?x-html"),
        ] {
            assert!(Request::html_frame(&mut rpc, access, epoch, id).is_none());
        }
        assert!(Request::html_frame(&mut rpc, Access::default(), 0, "saved-html").is_none());
        let (_, frame) = Request::html_frame(&mut rpc, access, 4, "saved-html").unwrap();
        let frame: serde_json::Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(
            frame["payload"]["resource"],
            json!({"_tag":"attachment","attachmentId":"saved-html","fileName":"Page.html","mimeType":"text/html","disposition":"inline"})
        );
    }
}
