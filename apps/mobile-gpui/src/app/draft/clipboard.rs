use super::App;
use crate::{composer_context as context, net::uploads::Picked};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

const LOCAL: &str = "gpui_local_";
const FAILED: &str = "Could not copy";
const OVERSIZE: &str = "This context selection is too large to copy. Select fewer items.";

struct Cache {
    generation: u64,
    created: Instant,
    environment: String,
    files: HashMap<String, Arc<Picked>>,
}

// Both UIKit and the GPUI paste task run on the main thread. Retain one
// selection, including files a Cut would otherwise immediately unlink.
thread_local! {
    static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) };
    #[cfg(test)]
    static WRITTEN: RefCell<Option<(String, Option<String>)>> = const { RefCell::new(None) };
}

pub(in crate::app) fn forget() {
    CACHE.set(None);
}

extern "C" fn expire(generation: u64) {
    CACHE.with_borrow_mut(|current| {
        if current.as_ref().is_some_and(|c| c.generation == generation) {
            *current = None;
        }
    });
}

#[cfg(test)]
pub(in crate::app) fn last_copy() -> Option<(String, Option<String>)> {
    WRITTEN.with_borrow(Clone::clone)
}

fn write(text: &str, fragment: Option<&str>, generation: u64) -> bool {
    #[cfg(all(target_os = "ios", not(test)))]
    {
        unsafe extern "C" {
            fn t3_write_context(
                text: *const u8,
                size: usize,
                data: *const u8,
                length: usize,
                generation: u64,
                expire: extern "C" fn(u64),
            ) -> bool;
        }
        let data = fragment.unwrap_or_default();
        unsafe {
            t3_write_context(
                text.as_ptr(),
                text.len(),
                data.as_ptr(),
                data.len(),
                generation,
                expire,
            )
        }
    }
    #[cfg(any(not(target_os = "ios"), test))]
    {
        let _ = (text, fragment, generation, expire);
        #[cfg(test)]
        WRITTEN.set(Some((text.to_owned(), fragment.map(str::to_owned))));
        cfg!(test)
    }
}

pub(in crate::app) fn copy(
    text: &str,
    environment: Option<&str>,
    context_records: &[Value],
    files: &[Arc<Picked>],
) -> Result<(), &'static str> {
    if text.is_empty() {
        return Err(FAILED);
    }
    let mut records = context::retained(text, context_records);
    let references = context::refs(text);
    let mut selected = HashMap::new();
    for file in files {
        let Some(id) = file.reference.as_deref() else {
            continue;
        };
        let kind = if file.image() { "image" } else { "file" };
        let direct = references.iter().any(|r| r.id == id && r.kind == kind);
        let screenshot = file.image() && records.iter().any(|v| v["screenshotContextId"] == id);
        if !direct && !screenshot {
            continue;
        }
        let local = format!("{LOCAL}{}", crate::compose::new_id().map_err(|_| FAILED)?);
        records.push(
            json!({"version":1,"kind":kind,"contextId":id,"label":context::label(&file.name,kind),
            "name":file.name,"mimeType":file.mime,"sizeBytes":file.size,"attachmentId":local}),
        );
        selected.insert(local, Arc::clone(file));
    }
    if records.is_empty() {
        if !write(text, None, 0) {
            return Err(FAILED);
        }
        forget();
        return Ok(());
    }
    let environment = environment.filter(|s| !s.is_empty()).ok_or(FAILED)?;
    if records.len() > 200 || selected.len() > 100 {
        return Err(OVERSIZE);
    }
    let fragment = serde_json::to_string(
        &json!({"version":1,"source":{"environmentId":environment},"records":records}),
    )
    .map_err(|_| FAILED)?;
    if fragment.encode_utf16().count() > 16_000_000 {
        return Err(OVERSIZE);
    }
    let generation = if selected.is_empty() {
        0
    } else {
        getrandom::u64().map_err(|_| FAILED)?.max(1)
    };
    if !write(text, Some(&fragment), generation) {
        return Err(FAILED);
    }
    CACHE.set((generation != 0).then(|| Cache {
        generation,
        created: Instant::now(),
        environment: environment.to_owned(),
        files: selected,
    }));
    Ok(())
}

impl App {
    pub(in crate::app) fn copy_draft_text(&self, text: &str) -> Result<(), &'static str> {
        let environment = self
            .composer_env()
            .and_then(|(env, _)| env.info.as_ref()?.environment_id.as_deref());
        let records = self
            .draft
            .options
            .as_ref()
            .map_or(&[][..], |options| options.context.as_slice());
        copy(text, environment, records, &self.draft.attachments)
    }
}

// A cache miss for a local id must never turn into a server request.
// Only trusted cached metadata and paths are used for the new file.
pub(super) fn local(record: &Value) -> Result<Option<Picked>, ()> {
    let Some(id) = record["attachmentId"]
        .as_str()
        .filter(|id| id.starts_with(LOCAL))
    else {
        return Ok(None);
    };
    CACHE.with_borrow_mut(|current| {
        if current
            .as_ref()
            .is_some_and(|c| c.created.elapsed() >= Duration::from_secs(3600))
        {
            *current = None;
        }
        let cache = current.as_ref().ok_or(())?;
        let file = cache.files.get(id).ok_or(())?;
        let kind = if file.image() { "image" } else { "file" };
        if record["environmentId"] != cache.environment
            || record["name"] != file.name
            || record["mimeType"] != file.mime
            || record["sizeBytes"] != file.size
            || record["kind"] != kind
        {
            return Err(());
        }
        let reference = Some(record["contextId"].as_str().ok_or(())?.to_owned());
        let path = std::env::temp_dir().join(crate::compose::new_id().map_err(|_| ())?);
        std::fs::hard_link(&file.path, &path).map_err(|_| ())?;
        Ok(Some(Picked {
            reference,
            path,
            name: file.name.clone(),
            mime: file.mime.clone(),
            size: file.size,
            is_pasted_text: file.is_pasted_text,
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_keeps_only_the_selected_screenshot_and_reuses_bytes_under_new_ids() {
        let path = std::env::temp_dir().join(crate::compose::new_id().unwrap());
        std::fs::write(&path, b"pic").unwrap();
        let files = vec![Arc::new(Picked {
            path: path.clone(),
            reference: Some("image-1".into()),
            name: "shot.png".into(),
            mime: "image/png".into(),
            size: 3,
            is_pasted_text: false,
        })];
        let records = vec![
            json!({"version":1,"kind":"preview-annotation","contextId":"selected","label":"Button","screenshotContextId":"image-1"}),
            json!({"version":1,"kind":"terminal","contextId":"other","label":"Log","text":"outside selection"}),
        ];
        let text = "[Button](t3-context://v1/preview-annotation/selected)";
        copy(text, Some("origin"), &records, &files).unwrap();
        let old = CACHE.with_borrow(|c| c.as_ref().unwrap().generation);
        copy(text, Some("origin"), &records, &files).unwrap();
        expire(old);
        drop(files);
        let (plain, fragment) = last_copy().unwrap();
        assert_eq!(plain, text);
        let encoded = fragment.unwrap();
        assert!(!encoded.contains("outside selection"));
        assert!(!encoded.contains(path.to_str().unwrap()));
        let fragment: Value = serde_json::from_str(&encoded).unwrap();
        let records = fragment["records"].as_array().unwrap();
        assert_eq!(records.len(), 2);
        let mut image = records[1].clone();
        image["contextId"] = json!("rekeyed");
        image["environmentId"] = json!("other");
        assert!(local(&image).is_err());
        image["environmentId"] = fragment["source"]["environmentId"].clone();
        let pasted = local(&image).unwrap().unwrap();
        assert_eq!(pasted.reference.as_deref(), Some("rekeyed"));
        assert_ne!(pasted.path, path);
        let current = CACHE.with_borrow(|c| c.as_ref().unwrap().generation);
        expire(current);
        assert!(!path.exists());
        assert_eq!(std::fs::read(&pasted.path).unwrap(), b"pic");
        assert!(local(&image).is_err());
        image["attachmentId"] = json!("server-id");
        assert!(local(&image).unwrap().is_none());
        copy("ordinary text", None, records, &[]).unwrap();
        assert_eq!(last_copy().unwrap(), ("ordinary text".into(), None));
    }
}
