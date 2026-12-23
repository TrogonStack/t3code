use super::{Access, Session, context_file, rpc};
use serde_json::json;

pub enum Request {
    Remote {
        epoch: u64,
        url: String,
        reply: async_channel::Sender<super::uploads::Picked>,
    },
    File(Box<context_file::Request>),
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
