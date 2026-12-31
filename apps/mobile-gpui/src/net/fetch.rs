//! Files that a page reads from the machine of its thread while the user waits.
use super::{Access, Session, rpc, uploads::Picked};
use reqwest::{StatusCode, Url, header};
use serde_json::json;
use std::time::Duration;
use tokio::{io::AsyncWriteExt, time::Instant};

/// How long a server may stay silent before a download counts as lost.
const SILENCE: Duration = Duration::from_secs(30);
/// Progress is only drawn this often.
const TICK: Duration = Duration::from_millis(100);

pub enum From {
    Attachment(String),
    Url(Url),
}

#[derive(Clone, Copy)]
pub enum Want {
    /// Only where the file can be loaded from.
    Address,
    /// At most this many bytes from the start.
    Head(u64),
    /// Everything, unless it is larger than the limit.
    Whole(Option<u64>),
}

pub enum Step {
    Address(Url),
    Progress(u64),
    TooLarge(u64),
    Done(Picked),
}

/// Dropping the receiver of `reply` stops the download. A closed channel means that it failed.
pub struct Request {
    pub epoch: u64,
    pub from: From,
    pub name: String,
    pub mime: String,
    pub want: Want,
    pub reply: async_channel::Sender<Step>,
}

impl Request {
    pub(super) fn frame(&self, rpc: &mut Session, access: Access) -> Option<(String, String)> {
        let From::Attachment(id) = &self.from else {
            return None;
        };
        let named = |b: u8| b.is_ascii_alphanumeric() || b"_-".contains(&b);
        if !self.allowed(access)
            || id.is_empty()
            || id.len() > 128
            || !id.bytes().all(named)
            || !self.is_named()
        {
            return None;
        }
        rpc.request::<rpc::AssetsCreateUrl>(
            &json!({"resource":{"_tag":"attachment","attachmentId":id,"fileName":self.name}}),
        )
        .ok()
    }

    /// The address of a file that is already known.
    pub(super) fn url(&self) -> Option<Url> {
        match &self.from {
            From::Url(url) => Some(url.clone()),
            From::Attachment(_) => None,
        }
    }

    fn is_named(&self) -> bool {
        !self.name.is_empty()
            && !self.name.contains(['/', '\\', '\0'])
            && self.name.encode_utf16().count() <= 255
    }

    pub(super) fn allowed(&self, access: Access) -> bool {
        access.read && access.epoch == self.epoch
    }

    pub(super) async fn run(self, url: Url) {
        if let Want::Address = self.want {
            self.reply.try_send(Step::Address(url)).ok();
            return;
        }
        tokio::select! {
            step = self.download(url) => {
                if let Some(step) = step {
                    self.reply.send(step).await.ok();
                }
            }
            () = self.reply.closed() => {}
        }
    }

    async fn download(&self, url: Url) -> Option<Step> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(SILENCE)
            .read_timeout(SILENCE)
            .build()
            .ok()?;
        let mut request = client.get(url);
        if let Want::Head(limit) = self.want {
            request = request.header(
                header::RANGE,
                format!("bytes=0-{}", limit.saturating_sub(1)),
            );
        }
        let mut response = request.send().await.ok()?;
        if !matches!(
            response.status(),
            StatusCode::OK | StatusCode::PARTIAL_CONTENT
        ) {
            return None;
        }
        let total = response.content_length();
        if let (Want::Whole(Some(limit)), Some(total)) = (self.want, total)
            && total > limit
        {
            return Some(Step::TooLarge(total));
        }
        let path = std::env::temp_dir().join(crate::compose::new_id().ok()?);
        let mut to = tokio::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .await
            .ok()?;
        let mut file = Picked {
            reference: None,
            name: self.name.clone(),
            mime: self.mime.clone(),
            path,
            size: 0,
            is_pasted_text: false,
        };
        let mut told = Instant::now();
        while let Some(bytes) = response.chunk().await.ok()? {
            let mut bytes = &bytes[..];
            let received = file.size + bytes.len() as u64;
            match self.want {
                Want::Whole(Some(limit)) if received > limit => {
                    return Some(Step::TooLarge(received));
                }
                Want::Head(limit) if received >= limit => {
                    bytes = &bytes[..(limit - file.size) as usize];
                }
                _ => {}
            }
            to.write_all(bytes).await.ok()?;
            file.size += bytes.len() as u64;
            if matches!(self.want, Want::Head(limit) if file.size == limit) {
                break;
            }
            if told.elapsed() >= TICK {
                told = Instant::now();
                self.reply.try_send(Step::Progress(file.size)).ok();
            }
        }
        to.flush().await.ok()?;
        Some(Step::Done(file))
    }
}
