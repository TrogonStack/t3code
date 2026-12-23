//! A queued launch is recoverable until dispatch. After that point a broken
//! connection is ambiguous, so only a matching thread or an explicit edit resolves it.
use crate::{
    compose::{self, LaunchOptions, Model, Plan},
    net::uploads::{Files, Picked},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

static STORE: Mutex<()> = Mutex::new(());
const FAILURE: &str = "Could not save the draft on this device.";

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Slot(PathBuf);

pub struct Entry {
    pub slot: Slot,
    pub title: String,
    pub queued: Option<String>,
    pub dispatched: bool,
    modified: SystemTime,
    generation: String,
}

#[derive(Clone)]
pub struct Ticket {
    slot: Slot,
    pub thread: String,
}

#[derive(Serialize, Deserialize)]
struct Attachment {
    name: String,
    mime: String,
    size: u64,
    is_pasted_text: bool,
    #[serde(default)]
    reference: Option<String>,
}

// The server answers a repeated command id with the first result, so unlike a
// launch, a reply can be sent again under its id after an uncertain delivery.
#[derive(Clone, Serialize, Deserialize)]
pub struct Reply {
    pub environment: String,
    pub thread: String,
    pub queue: bool,
    #[serde(default)]
    pub fresh: bool,
    #[serde(default)]
    pub compact: bool,
    pub created_ms: i64,
    /// The permission mode chosen on this device with the message.
    #[serde(default)]
    pub runtime: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    generation: String,
    text: String,
    options: LaunchOptions,
    model: Option<Model>,
    attachments: Vec<Attachment>,
    queued: Option<String>,
    dispatched: bool,
    #[serde(default)]
    reply: Option<Reply>,
}

pub struct Snapshot {
    pub text: String,
    pub options: LaunchOptions,
    pub model: Option<Model>,
    pub files: Files,
}

pub struct Restored {
    pub draft: Snapshot,
    pub ticket: Option<Ticket>,
    pub dispatched: bool,
    pub reply: Option<Reply>,
}

#[cfg(target_os = "ios")]
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    unsafe extern "C" {
        fn t3_outbox_write(path: *const libc::c_char, bytes: *const u8, count: usize) -> bool;
    }
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    if unsafe { t3_outbox_write(path.as_ptr(), bytes.as_ptr(), bytes.len()) } {
        Ok(())
    } else {
        Err(io::Error::other(FAILURE))
    }
}

#[cfg(not(target_os = "ios"))]
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::write(path.with_extension("tmp"), bytes)?;
    fs::rename(path.with_extension("tmp"), path)
}

fn id() -> io::Result<String> {
    compose::new_id().map_err(io::Error::other)
}

impl Slot {
    fn base_dir(base: &str) -> Option<PathBuf> {
        #[cfg(test)]
        if base.starts_with("outbox-test:") {
            return Some(std::env::temp_dir().join(hex::encode(Sha256::digest(base.as_bytes()))));
        }
        if !cfg!(all(target_os = "ios", not(test))) {
            return None;
        }
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library/Application Support/ThreadDrafts")
                .join(hex::encode(Sha256::digest(base.as_bytes()))),
        )
    }

    pub fn forget(base: &str) {
        if let Some(dir) = Self::base_dir(base) {
            let _lock = STORE.lock().unwrap();
            let _ = fs::remove_dir_all(dir);
        }
    }

    pub fn for_project(base: &str, environment: &str, project: &str, root: &str) -> Option<Self> {
        if environment.is_empty() {
            return None;
        }
        let key = serde_json::to_vec(&(base, environment, project, root)).ok()?;
        Some(Self(
            Self::base_dir(base)?.join(hex::encode(Sha256::digest(key))),
        ))
    }

    // Keep replies below a separate directory. The launch outbox enumerates its
    // immediate children and must never discover a reply as a launch candidate.
    pub fn for_reply(base: &str, environment: &str, thread: &str) -> Option<Self> {
        if environment.is_empty() || thread.is_empty() {
            return None;
        }
        let key = serde_json::to_vec(&(environment, thread)).ok()?;
        Some(Self(
            Self::base_dir(base)?
                .join("replies")
                .join(hex::encode(Sha256::digest(key))),
        ))
    }

    pub fn for_queued_reply(base: &str) -> io::Result<Option<Self>> {
        let Some(dir) = Self::base_dir(base) else {
            return Ok(None);
        };
        Ok(Some(Self(dir.join("queued-replies").join(id()?))))
    }

    pub fn queued_replies(base: &str) -> io::Result<Vec<Self>> {
        let Some(dir) = Self::base_dir(base) else {
            return Ok(vec![]);
        };
        let entries = Self::entries(&dir.join("queued-replies"))?;
        Ok(entries.into_iter().map(|entry| entry.slot).collect())
    }

    pub fn requeue(&self) -> io::Result<Ticket> {
        let _lock = STORE.lock().unwrap();
        let mut record = self.read()?;
        let thread = id()?;
        record.queued = Some(thread.clone());
        record.dispatched = false;
        self.commit(&record)?;
        Ok(Ticket {
            slot: self.clone(),
            thread,
        })
    }

    pub fn fresh(&self) -> io::Result<Self> {
        Ok(Self(self.0.with_extension(id()?)))
    }

    // Build 35 stored a single draft at the extensionless project key.
    pub fn belongs_to(&self, project: &Self) -> bool {
        self == project
            || (self
                .0
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
                && self.0.with_extension("") == project.0)
    }

    pub fn list(base: &str) -> io::Result<Vec<Entry>> {
        let Some(dir) = Self::base_dir(base) else {
            return Ok(vec![]);
        };
        Self::entries(&dir)
    }

    fn entries(dir: &Path) -> io::Result<Vec<Entry>> {
        let _lock = STORE.lock().unwrap();
        let mut entries = vec![];
        if !dir.try_exists()? {
            return Ok(entries);
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let slot = Self(entry.path());
            let Ok(r) = slot.read() else {
                continue;
            };
            let modified = fs::metadata(slot.0.join("draft.json"))?.modified()?;
            let title = if r.text.trim().is_empty() {
                r.attachments
                    .first()
                    .map(|file| file.name.clone())
                    .unwrap_or_default()
            } else {
                r.text
                    .trim()
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(100)
                    .collect()
            };
            entries.push(Entry {
                slot,
                title,
                queued: r.queued,
                dispatched: r.dispatched,
                modified,
                generation: r.generation,
            });
        }
        entries.sort_by(|a, b| {
            a.modified
                .cmp(&b.modified)
                .then_with(|| a.slot.0.cmp(&b.slot.0))
        });
        Ok(entries)
    }

    pub fn delete(&self, expected: &Entry) -> io::Result<()> {
        let _lock = STORE.lock().unwrap();
        let r = self.read()?;
        if self != &expected.slot
            || r.generation != expected.generation
            || r.queued != expected.queued
            || r.dispatched != expected.dispatched
        {
            return Err(io::Error::other(FAILURE));
        }
        fs::remove_dir_all(&self.0)
    }

    pub fn remove_moved_draft(&self) -> io::Result<()> {
        let _lock = STORE.lock().unwrap();
        if self.0.try_exists()? && self.read()?.queued.is_none() {
            fs::remove_dir_all(&self.0)?;
        }
        Ok(())
    }

    fn read(&self) -> io::Result<Record> {
        let bytes = fs::read(self.0.join("draft.json"))?;
        let record: Record = serde_json::from_slice(&bytes)?;
        if record.generation.len() != 32
            || !record.generation.bytes().all(|x| x.is_ascii_hexdigit())
            || record.attachments.len() > 100
        {
            return Err(io::Error::other(FAILURE));
        }
        Ok(record)
    }

    fn commit(&self, record: &Record) -> io::Result<()> {
        write(&self.0.join("draft.json"), &serde_json::to_vec(record)?)
    }

    pub fn save(&self, snapshot: Snapshot, queue: bool) -> io::Result<Option<Ticket>> {
        self.store(snapshot, queue, None)
    }

    pub fn queue_reply(&self, snapshot: Snapshot, reply: Reply) -> io::Result<Option<Ticket>> {
        self.store(snapshot, true, Some(reply))
    }

    fn store(
        &self,
        snapshot: Snapshot,
        queue: bool,
        reply: Option<Reply>,
    ) -> io::Result<Option<Ticket>> {
        let _lock = STORE.lock().unwrap();
        if snapshot.text.is_empty() && snapshot.files.is_empty() && !queue {
            if self.0.try_exists()? {
                fs::remove_dir_all(&self.0)?;
            }
            return Ok(None);
        }
        let generation = id()?;
        let dir = self.0.join(&generation);
        fs::create_dir_all(&dir)?;
        let result = (|| {
            let mut attachments = Vec::new();
            for (i, file) in snapshot.files.iter().enumerate() {
                fs::hard_link(&file.path, dir.join(i.to_string()))?;
                attachments.push(Attachment {
                    name: file.name.clone(),
                    mime: file.mime.clone(),
                    size: file.size,
                    is_pasted_text: file.is_pasted_text,
                    reference: file.reference.clone(),
                });
            }
            let queued = queue.then(id).transpose()?;
            self.commit(&Record {
                generation,
                text: snapshot.text,
                options: snapshot.options,
                model: snapshot.model,
                attachments,
                queued: queued.clone(),
                dispatched: false,
                reply,
            })?;
            Ok(queued.map(|thread| Ticket {
                slot: self.clone(),
                thread,
            }))
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(dir);
        } else if let Ok(entries) = fs::read_dir(&self.0) {
            for entry in entries.flatten() {
                if entry.path() != dir && entry.file_type().is_ok_and(|ty| ty.is_dir()) {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        result
    }

    pub fn restore(&self) -> io::Result<Option<Restored>> {
        let _lock = STORE.lock().unwrap();
        let record = match self.read() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        let mut files = Vec::new();
        for (i, file) in record.attachments.into_iter().enumerate() {
            let source = self.0.join(&record.generation).join(i.to_string());
            let meta = fs::symlink_metadata(&source)?;
            if !meta.is_file() || meta.len() != file.size {
                return Err(io::Error::other(FAILURE));
            }
            let path = std::env::temp_dir().join(id()?);
            fs::hard_link(source, &path)?;
            files.push(Arc::new(Picked {
                path,
                name: file.name,
                mime: file.mime,
                size: file.size,
                is_pasted_text: file.is_pasted_text,
                reference: file.reference,
            }));
        }
        Ok(Some(Restored {
            draft: Snapshot {
                text: record.text,
                options: record.options,
                model: record.model,
                files,
            },
            ticket: record.queued.map(|thread| Ticket {
                slot: self.clone(),
                thread,
            }),
            dispatched: record.dispatched,
            reply: record.reply,
        }))
    }
}

impl Ticket {
    pub fn dispatch(&self, plan: &mut Plan) -> Result<(), String> {
        let _lock = STORE.lock().unwrap();
        let mut record = self.slot.read().map_err(|_| FAILURE)?;
        if record.queued.as_ref() != Some(&self.thread)
            || (record.dispatched && record.reply.is_none())
        {
            return Err("Check the thread before retrying.".into());
        }
        record.dispatched = true;
        self.slot.commit(&record).map_err(|_| FAILURE)?;
        plan.payload["commandId"] = self.derived("command").into();
        if record.reply.is_some() {
            plan.payload["messageId"] = self.message_id().into();
        } else {
            plan.thread_id = self.thread.clone();
            plan.payload["threadId"] = self.thread.clone().into();
            plan.payload["initialMessage"]["messageId"] = self.message_id().into();
        }
        Ok(())
    }

    fn derived(&self, key: &str) -> String {
        hex::encode(Sha256::digest(format!("{key}:{}", self.thread)))[..32].to_owned()
    }

    pub fn message_id(&self) -> String {
        self.derived("message")
    }

    pub fn slot(&self) -> &Slot {
        &self.slot
    }

    pub fn finish(&self, success: bool) {
        let _lock = STORE.lock().unwrap();
        if let Ok(mut record) = self.slot.read()
            && record.queued.as_ref() == Some(&self.thread)
        {
            if success {
                let _ = fs::remove_dir_all(&self.slot.0);
            } else {
                record.queued = None;
                record.dispatched = false;
                let _ = self.slot.commit(&record);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(text: &str) -> Snapshot {
        Snapshot {
            text: text.into(),
            options: LaunchOptions::default(),
            model: None,
            files: vec![],
        }
    }

    #[test]
    fn independent_drafts_keep_legacy_and_occupied_slots_and_reject_stale_delete() {
        let dir = std::env::temp_dir().join(id().unwrap());
        let legacy = Slot(dir.join("source"));
        let dest = Slot(dir.join("dest"));
        let first = legacy.fresh().unwrap();
        let second = dest.fresh().unwrap();
        legacy.save(snapshot("legacy"), false).unwrap();
        first.save(snapshot("draft"), false).unwrap();
        second.save(snapshot("occupied"), false).unwrap();
        let list = Slot::entries(&dir).unwrap();
        assert_eq!(
            list.iter().filter(|e| e.slot.belongs_to(&legacy)).count(),
            2
        );
        let old = list.iter().find(|e| e.slot == first).unwrap();
        first.save(snapshot("changed"), false).unwrap();
        assert!(first.delete(old).is_err());
        let moved = dest.fresh().unwrap();
        moved
            .save(first.restore().unwrap().unwrap().draft, false)
            .unwrap();
        first.remove_moved_draft().unwrap();
        assert_eq!(moved.restore().unwrap().unwrap().draft.text, "changed");
        assert_eq!(second.restore().unwrap().unwrap().draft.text, "occupied");
        assert_eq!(legacy.restore().unwrap().unwrap().draft.text, "legacy");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn queued_send_keeps_attachment_and_never_replays_an_uncertain_launch() {
        let dir = std::env::temp_dir().join(id().unwrap());
        fs::create_dir(&dir).unwrap();
        let slot = Slot(dir.join("project"));
        let mut draft = snapshot("hello");
        let path = dir.join("temp");
        fs::write(&path, b"xyz").unwrap();
        draft.files.push(Arc::new(Picked {
            path,
            name: "paste.txt".into(),
            mime: "text/plain".into(),
            size: 3,
            is_pasted_text: true,
            reference: Some("paste".into()),
        }));
        let first = slot.save(draft, true).unwrap().unwrap();
        let restored = slot.restore().unwrap().unwrap();
        assert!(!restored.dispatched);
        assert_eq!(restored.draft.text, "hello");
        assert_eq!(fs::read(&restored.draft.files[0].path).unwrap(), b"xyz");
        assert!(restored.draft.files[0].is_pasted_text);
        let mut plan = Plan {
            thread_id: String::new(),
            payload: serde_json::json!({"initialMessage":{}}),
        };
        restored.ticket.unwrap().dispatch(&mut plan).unwrap();
        assert_eq!(plan.thread_id, first.thread);
        assert_eq!(plan.payload["threadId"], first.thread);
        assert!(slot.restore().unwrap().unwrap().dispatched);
        assert!(first.dispatch(&mut plan).is_err());
        first.finish(true);
        assert!(slot.restore().unwrap().is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn obsolete_acknowledgement_and_dispatch_cannot_replace_a_newer_draft() {
        let slot = Slot(std::env::temp_dir().join(id().unwrap()));
        let ticket = slot.save(snapshot("first"), true).unwrap().unwrap();
        slot.save(snapshot("second"), false).unwrap();
        ticket.finish(true);
        assert!(
            ticket
                .dispatch(&mut Plan {
                    thread_id: String::new(),
                    payload: serde_json::json!({})
                })
                .is_err()
        );
        let restored = slot.restore().unwrap().unwrap();
        assert_eq!(restored.draft.text, "second");
        assert!(restored.ticket.is_none());
        slot.save(snapshot(""), false).unwrap();
        assert!(slot.restore().unwrap().is_none());
    }
}
