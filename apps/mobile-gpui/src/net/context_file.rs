use super::{Access, Event, Session, Shell, favicons, media, rpc, uploads::Picked};
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};
use tokio::{io::AsyncWriteExt, time::Instant};

pub struct Request {
    pub epoch: u64,
    pub record: Value,
    pub reply: async_channel::Sender<Picked>,
}
#[derive(Default)]
pub(super) struct Calls {
    pending: HashMap<String, (media::Request, Instant)>,
    active: FuturesUnordered<BoxFuture<'static, ()>>,
}
impl Calls {
    pub fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        req: Request,
    ) -> Option<String> {
        let v = &req.record;
        let id = v["attachmentId"].as_str()?;
        let name = v["name"].as_str()?;
        let limit = if v["kind"] == "image" { 10 } else { 50 } * 1024 * 1024;
        if !access.read
            || access.epoch != req.epoch
            || Some(v["environmentId"].as_str()?) != shell.environment_id()
            || id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            || name.is_empty()
            || name.contains(['/', '\\', '\0'])
            || name.encode_utf16().count() > 255
            || v["sizeBytes"].as_u64()? > limit
        {
            return None;
        }
        let (key, frame) = rpc
            .request::<rpc::AssetsCreateUrl>(
                &json!({"resource":{"_tag":"attachment","attachmentId":id,"fileName":name}}),
            )
            .ok()?;
        self.pending.insert(
            key,
            (
                media::Request::File(Box::new(req)),
                Instant::now() + Duration::from_secs(20),
            ),
        );
        Some(frame)
    }
    pub fn media(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        request: media::Request,
    ) -> Option<String> {
        match request {
            media::Request::Remote { epoch, url, reply } => {
                if access.read && access.epoch == epoch {
                    self.active.push(Box::pin(async move {
                        if !reply.is_closed()
                            && let Some(file) = super::remote_image::fetch(&url).await
                        {
                            let _ = reply.try_send(file);
                        }
                    }));
                }
                None
            }
            media::Request::File(req) => self.start(rpc, access, shell, *req),
            media::Request::Fetch(req) => {
                if let Some((key, frame)) = req.frame(rpc, access) {
                    let until = Instant::now() + Duration::from_secs(20);
                    self.pending
                        .insert(key, (media::Request::Fetch(req), until));
                    return Some(frame);
                }
                if req.allowed(access)
                    && let Some(url) = req.url()
                {
                    self.active.push(Box::pin(req.run(url)));
                }
                None
            }
            media::Request::Lookup(req) => {
                let (key, frame) = req.frame(rpc, access)?;
                let until = Instant::now() + Duration::from_secs(20);
                self.pending
                    .insert(key, (media::Request::Lookup(req), until));
                Some(frame)
            }
            media::Request::Html {
                epoch,
                ref attachment,
                ..
            } => {
                let (key, frame) = media::Request::html_frame(rpc, access, epoch, attachment)?;
                self.pending
                    .insert(key, (request, Instant::now() + Duration::from_secs(20)));
                Some(frame)
            }
            media::Request::Asset {
                epoch,
                ref thread,
                ref asset,
                picture,
                ..
            } => {
                let (key, frame) =
                    media::Request::asset_frame(rpc, access, epoch, thread, asset, picture)?;
                self.pending
                    .insert(key, (request, Instant::now() + Duration::from_secs(20)));
                Some(frame)
            }
            media::Request::Item {
                epoch,
                ref thread,
                ref item,
                ..
            } => {
                let (key, frame) = media::Request::item_frame(rpc, access, epoch, thread, item)?;
                self.pending
                    .insert(key, (request, Instant::now() + Duration::from_secs(20)));
                Some(frame)
            }
        }
    }
    pub fn expire(&mut self) -> Vec<String> {
        self.pending
            .extract_if(|_, (_, until)| Instant::now() >= *until)
            .map(|(id, _)| id)
            .collect()
    }
    pub fn receive(&mut self, event: &Event, base: &str) -> bool {
        let (id, path) = match event {
            Event::Done { request_id, value } => (request_id, value["relativeUrl"].as_str()),
            Event::Failed { request_id, .. } => (request_id, None),
            _ => return false,
        };
        let Some((req, _)) = self.pending.remove(id) else {
            return false;
        };
        let req = match req {
            media::Request::Lookup(req) => {
                if let Event::Done { value, .. } = event {
                    req.answer(value);
                }
                return true;
            }
            req => req,
        };
        if let media::Request::Item { reply, .. } = req {
            let _ = reply.try_send(match event {
                Event::Failed { message, .. } => Err(message.clone()),
                Event::Done { value, .. } => {
                    Ok(super::activity::Activity::read(&value["item"]).map(Box::new))
                }
                _ => Ok(None),
            });
            return true;
        }
        if let Some(url) = reqwest::Url::parse(base)
            .ok()
            .and_then(|base| favicons::resolve(&base, path?))
        {
            self.active.push(Box::pin(async move {
                match req {
                    media::Request::Remote { .. }
                    | media::Request::Lookup(_)
                    | media::Request::Item { .. } => {}
                    media::Request::Fetch(req) => req.run(url).await,
                    media::Request::File(req) => {
                        if !req.reply.is_closed()
                            && let Some(file) = download(req.record, url).await
                        {
                            let _ = req.reply.try_send(file);
                        }
                    }
                    media::Request::Asset {
                        asset,
                        picture,
                        reply,
                        ..
                    } => {
                        if !reply.is_closed()
                            && let Some(file) = media::asset(url, &asset, picture).await
                        {
                            let _ = reply.try_send(file);
                        }
                    }
                    media::Request::Html { reply, .. } => {
                        if !reply.is_closed()
                            && let Some(html) = media::html(url).await
                        {
                            let _ = reply.try_send(html);
                        }
                    }
                }
            }));
        }
        true
    }
    pub async fn next(&mut self) {
        if self.active.next().await.is_none() {
            std::future::pending::<()>().await;
        }
    }
}

async fn download(v: Value, url: reqwest::Url) -> Option<Picked> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()
        .ok()?;
    let mut response = client.get(url).send().await.ok()?;
    let size = v["sizeBytes"].as_u64()?;
    if response.status() != reqwest::StatusCode::OK
        || response.content_length().is_some_and(|n| n != size)
    {
        return None;
    }
    let mut file = Picked {
        path: Default::default(),
        reference: Some(v["contextId"].as_str()?.to_owned()),
        name: v["name"].as_str()?.into(),
        mime: v["mimeType"].as_str()?.into(),
        size,
        is_pasted_text: false,
    };
    if file.image() != (v["kind"] == "image") {
        return None;
    }
    let path = std::env::temp_dir().join(crate::compose::new_id().ok()?);
    let mut dst = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
        .await
        .ok()?;
    file.path = path;
    let mut remaining = size;
    while let Some(bytes) = response.chunk().await.ok()? {
        remaining = remaining.checked_sub(bytes.len() as u64)?;
        dst.write_all(&bytes).await.ok()?;
    }
    dst.flush().await.ok()?;
    (remaining == 0).then_some(file)
}
