//! Questions about which files the machine of a thread has.
use super::{Access, Session, rpc};
use serde_json::{Value, json};

const LIMIT: usize = 25;

struct GetMetadata;
impl rpc::Method for GetMetadata {
    const TAG: &'static str = "filesystem.getMetadata";
    type Payload = Value;
    type Success = Value;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found {
    Missing,
    File,
    Directory,
}

/// A closed channel means that the machine did not answer.
pub enum Request {
    Search {
        epoch: u64,
        root: String,
        query: String,
        reply: async_channel::Sender<Vec<String>>,
    },
    Metadata {
        epoch: u64,
        path: String,
        reply: async_channel::Sender<Found>,
    },
}

impl Request {
    pub(super) fn frame(&self, rpc: &mut Session, access: Access) -> Option<(String, String)> {
        let (Self::Search { epoch, .. } | Self::Metadata { epoch, .. }) = self;
        if !access.read || !access.files_read || access.epoch != *epoch {
            return None;
        }
        match self {
            Self::Search { root, query, .. } if query.encode_utf16().count() <= 256 => {
                rpc.request::<rpc::ProjectsSearchEntries>(
                    &json!({"cwd":root,"query":query,"kind":"file","limit":LIMIT}),
                )
            }
            Self::Search { .. } => return None,
            Self::Metadata { path, .. } => rpc.request::<GetMetadata>(&json!({"paths":[path]})),
        }
        .ok()
    }

    pub(super) fn answer(self, value: &Value) {
        match self {
            Self::Search { reply, .. } => {
                let entries = value["entries"].as_array().into_iter().flatten();
                let files = entries
                    .filter(|entry| entry["kind"] == "file")
                    .filter_map(|entry| entry["path"].as_str().map(str::to_owned));
                reply.try_send(files.collect()).ok();
            }
            Self::Metadata { reply, .. } => {
                let found = match value["entries"].get(0) {
                    Some(Value::Null) => Found::Missing,
                    Some(entry) if entry["kind"] == "directory" => Found::Directory,
                    Some(_) => Found::File,
                    None => return,
                };
                reply.try_send(found).ok();
            }
        }
    }
}
