//! Reads of one file, by its path in the folder or anywhere an open thread may look.
use super::*;
use tokio::io::AsyncWriteExt;
use uploads::Picked;

struct GetMetadata;
impl rpc::Method for GetMetadata {
    const TAG: &'static str = "filesystem.getMetadata";
    type Payload = Value;
    type Success = Value;
}

/// A file cut short by the server is downloaded whole up to this size.
pub const WHOLE_LIMIT: u64 = 8 * 1024 * 1024;
const DOWNLOAD_LIMIT: u64 = 1024 * 1024 * 1024;
const DOWNLOAD_TIME: Duration = Duration::from_secs(30 * 60);

pub fn absolute(path: &str) -> bool {
    let drive = path.as_bytes();
    path.starts_with(['/', '\\'])
        || drive.first().is_some_and(u8::is_ascii_alphabetic)
            && drive.get(1) == Some(&b':')
            && matches!(drive.get(2), Some(b'/' | b'\\'))
}

/// A path in the folder `root`, as the computer it is on writes it.
pub fn join(root: &str, path: &str) -> String {
    if absolute(path) {
        return path.to_owned();
    }
    if absolute(root) && !root.starts_with('/') {
        return format!(
            "{}\\{}",
            root.trim_end_matches(['/', '\\']),
            path.replace('/', "\\")
        );
    }
    format!("{}/{path}", root.trim_end_matches('/'))
}

fn plays(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        document(path)
            && !matches!(
                ext.to_ascii_lowercase().as_str(),
                "pdf" | "zip" | "epub" | "heic" | "heif" | "tif" | "tiff" | "jfif" | "avif"
            )
    })
}

impl Request {
    /// The folder the call reads in.
    pub fn cwd(&self) -> &str {
        self.folder
            .as_deref()
            .filter(|_| self.thread.is_some())
            .or(self.worktree.as_deref())
            .unwrap_or(&self.root)
    }

    pub(super) fn payload(&self, mut fields: Value) -> Value {
        if let Some(thread) = &self.thread {
            fields["threadId"] = json!(thread);
        }
        fields
    }

    /// Only a thread's calls may leave its folder. The server checks where they may go.
    fn may_open(&self, path: &str) -> bool {
        relative(path)
            || self.thread.is_some() && absolute(path) && !path.contains(['\0', '\n', '\r'])
    }

    fn asset(&self, path: &str, download: bool) -> Value {
        let whole = join(self.cwd(), path);
        let mut resource = match &self.thread {
            None => json!({"_tag":"draft-workspace-file","cwd":self.cwd(),"path":path}),
            Some(thread) if download || absolute(path) || plays(path) => {
                json!({"_tag":"media-file","threadId":thread,"path":whole})
            }
            Some(thread) => json!({"_tag":"workspace-file","threadId":thread,"path":whole}),
        };
        if download {
            resource["disposition"] = json!("attachment");
        }
        json!({"resource":resource})
    }

    pub(super) fn read(&self, rpc: &mut Session) -> Option<Result<(String, String), String>> {
        let cwd = self.cwd();
        Some(match &self.operation {
            Operation::Read(path) if self.may_open(path) => rpc.request::<rpc::ProjectsReadFile>(
                &self.payload(json!({"cwd":cwd,"relativePath":path})),
            ),
            Operation::Metadata(path) if self.may_open(path) => {
                rpc.request::<GetMetadata>(&self.payload(json!({"paths":[join(cwd, path)]})))
            }
            Operation::Archive(path) | Operation::Whole(path) | Operation::Download(path)
                if self.may_open(path) =>
            {
                rpc.request::<rpc::AssetsCreateUrl>(&self.asset(path, true))
            }
            Operation::Asset(path) if self.may_open(path) => {
                rpc.request::<rpc::AssetsCreateUrl>(&self.asset(path, false))
            }
            _ => return None,
        })
    }
}

pub(super) fn contents(value: &Value) -> Option<Data> {
    let text: Arc<str> = value["contents"].as_str()?.into();
    let size = value["byteLength"].as_u64().unwrap_or(text.len() as u64);
    Some(Data::Contents {
        truncated: value["truncated"] == true,
        text,
        size,
    })
}

pub(super) async fn whole(client: reqwest::Client, url: reqwest::Url) -> Option<Data> {
    let mut response = client.get(url).send().await.ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    let limit = WHOLE_LIMIT as usize;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > limit - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = String::from_utf8(bytes).ok()?;
    Some(Data::Contents {
        size: text.len() as u64,
        text: text.into(),
        truncated: false,
    })
}

pub fn mime(path: &str) -> &'static str {
    let extension = path
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    match extension.as_deref().unwrap_or_default() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "ico" => "image/ico",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "avif" => "image/avif",
        "mp4" => "video/mp4",
        "m4v" => "video/x-m4v",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Puts the file on the phone, where it stays until the reply is dropped.
pub(super) async fn download(
    client: reqwest::Client,
    url: reqwest::Url,
    path: &str,
) -> Option<Picked> {
    let mut response = client.get(url).timeout(DOWNLOAD_TIME).send().await.ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    let target = std::env::temp_dir().join(compose::new_id().ok()?);
    let mut opened = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&target)
        .await
        .ok()?;
    let mut file = Picked {
        reference: None,
        name: path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned(),
        mime: mime(path).into(),
        path: target,
        size: 0,
        is_pasted_text: false,
    };
    while let Some(bytes) = response.chunk().await.ok()? {
        file.size += bytes.len() as u64;
        if file.size > DOWNLOAD_LIMIT {
            return None;
        }
        opened.write_all(&bytes).await.ok()?;
    }
    opened.flush().await.ok()?;
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(thread: Option<&str>, operation: Operation) -> Request {
        Request {
            project: "p".into(),
            root: "/repo/".into(),
            worktree: None,
            thread: thread.map(Into::into),
            folder: None,
            epoch: 0,
            generation: 0,
            sequence: 0,
            operation,
        }
    }

    #[test]
    fn only_a_thread_reads_outside_its_folder() {
        let mut rpc = Session::new();
        let mut payload = |thread, operation| {
            let (_, frame) = request(thread, operation).read(&mut rpc)?.ok()?;
            let mut frame: Value = serde_json::from_str(&frame).ok()?;
            Some(frame["payload"].take())
        };
        let outside = || Operation::Read("/etc/hosts".into());
        assert_eq!(payload(None, outside()), None);
        assert_eq!(
            payload(Some("t"), outside()),
            Some(json!({"cwd":"/repo/","relativePath":"/etc/hosts","threadId":"t"}))
        );
        assert_eq!(payload(Some("t"), Operation::Read("../a".into())), None);
        let resource = |thread, path: &str, download| {
            request(thread, Operation::Status).asset(path, download)["resource"].take()
        };
        assert_eq!(
            resource(Some("t"), "a/b.png", false),
            json!({"_tag":"workspace-file","threadId":"t","path":"/repo/a/b.png"})
        );
        assert_eq!(
            resource(Some("t"), "a/b.mp4", false),
            json!({"_tag":"media-file","threadId":"t","path":"/repo/a/b.mp4"})
        );
        assert_eq!(
            resource(None, "a/b.mp4", true),
            json!({"_tag":"draft-workspace-file","cwd":"/repo/","path":"a/b.mp4","disposition":"attachment"})
        );
    }
}
