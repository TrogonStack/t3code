//! Reading the comparisons that the open review shows, and keeping them current.
use super::{
    Key,
    patch::{File, Parsed},
    sections::{FAILED, Source},
};
use crate::app::*;
use crate::net::review::{Ask, OFFLINE, Request};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

const FRESH: Duration = Duration::from_secs(5);
/// File patches read at the same time, and how many are read ahead.
const AT_ONCE: usize = 4;
const AHEAD: usize = 3;

#[derive(Default)]
pub(super) struct Slot {
    pub source: Option<Arc<Source>>,
    pub shown: Parsed,
    pub error: Option<String>,
    call: Option<gpui::Task<()>>,
    /// What the server compared, to notice when it changed.
    revision: Option<u64>,
    read: Option<Instant>,
    patches: BTreeMap<usize, Patch>,
}

enum Patch {
    Waiting,
    Reading(#[allow(dead_code)] gpui::Task<()>),
    Read,
    Failed,
}

struct Answer {
    incomplete: bool,
    content: Option<(Source, Parsed)>,
}

impl Slot {
    pub fn loading(&self) -> bool {
        self.call.is_some()
    }

    /// Whether the comparison is one that the menu can offer.
    pub fn listed(&self) -> bool {
        self.source.is_some() || self.error.is_some() || self.loading()
    }

    pub fn files(&self) -> &[File] {
        self.shown.files()
    }

    /// Asks for this comparison again, although nothing says that it changed.
    fn expire(&mut self) {
        self.read = None;
        self.call = None;
    }

    fn accept(&mut self, (source, mut shown): (Source, Parsed)) {
        self.patches.clear();
        if let (Parsed::Files { files, .. }, true) = (&mut shown, source.lazy()) {
            let old: HashMap<&str, &File> = self
                .shown
                .files()
                .iter()
                .filter(|file| !file.lines.is_empty())
                .map(|file| (file.path.as_str(), file))
                .collect();
            for (index, file) in files.iter_mut().enumerate() {
                if let Some(old) = old.get(file.path.as_str()) {
                    *file = File {
                        added: file.added,
                        deleted: file.deleted,
                        ..(*old).clone()
                    };
                    self.patches.insert(index, Patch::Waiting);
                }
            }
        }
        self.source = Some(Arc::new(source));
        self.shown = shown;
    }
}

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn read(key: Key, value: &Value) -> Answer {
    Answer {
        incomplete: value["incomplete"] == true,
        content: match key {
            Key::Turn(_) => Some(Source::turn(value)),
            _ => Source::preview(value, key),
        },
    }
}

impl App {
    /// Reads what the open review needs and does not have. Called on every change around the
    /// thread, so it does nothing while the review is closed.
    pub(in crate::app) fn follow_review(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.reviewed_thread() else {
            return;
        };
        if self.review.thread.as_ref() != Some(&thread) {
            self.review.changed_thread(thread);
        }
        let Some(access) = self.thread_env().map(|env| env.access) else {
            return;
        };
        let mut wanted = vec![];
        if access.files_read && self.thread_folder().is_some() {
            let tree = self.review_tree();
            wanted.extend([(Key::Branch, 0), (Key::Tree, tree)]);
        }
        for (key, revision) in wanted {
            self.want_review(key, revision, cx);
        }
        if let Some(key @ Key::Turn(ordinal)) = self.review_key()
            && let Some(turn) = self.review_turns().iter().find(|t| t.ordinal == ordinal)
        {
            let revision = hash((&turn.status, turn.files));
            self.want_review(key, revision, cx);
        }
        self.read_patches(cx);
    }

    fn want_review(&mut self, key: Key, revision: u64, cx: &mut Context<Self>) {
        let slot = self.review.slots.entry(key).or_default();
        if slot.loading() || (slot.read.is_some() && slot.revision == Some(revision)) {
            return;
        }
        let ask = match (key, &self.review.thread) {
            (Key::Turn(ordinal), Some((_, thread))) => Ask::Turn {
                thread: thread.clone(),
                ordinal,
            },
            (_, thread) => {
                let mut input = json!({
                    "cwd": self.thread_folder(),
                    "sourceKind": key.source_kind(),
                });
                if let Some((_, thread)) = thread {
                    input["threadId"] = json!(thread);
                }
                Ask::Preview(input)
            }
        };
        let answer = self.ask_review(ask);
        let call = cx.spawn(async move |this, cx| {
            let answer = match answer.recv().await {
                Ok(Ok(value)) => {
                    let work = async move { read(key, &value) };
                    Ok(cx.background_executor().spawn(work).await)
                }
                Ok(Err(message)) => Err(message),
                Err(_) => Err(OFFLINE.to_owned()),
            };
            let _ = this.update(cx, |app, cx| app.receive_review(key, answer, cx));
        });
        if let Some(slot) = self.review.slots.get_mut(&key) {
            slot.revision = Some(revision);
            slot.call = Some(call);
        }
        cx.notify();
    }

    fn ask_review(&self, ask: Ask) -> async_channel::Receiver<Result<Value, String>> {
        let (reply, answer) = async_channel::bounded(1);
        if let Some(env) = self.thread_env() {
            let epoch = env.access.epoch;
            let request = Box::new(Request { epoch, ask, reply });
            let _ = self.commands.try_send((env.id, Command::Review(request)));
        }
        answer
    }

    fn receive_review(&mut self, key: Key, answer: Result<Answer, String>, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(slot) = self.review.slots.get_mut(&key) else {
            return;
        };
        slot.call = None;
        slot.read = Some(now);
        slot.error = None;
        match answer {
            Err(message) => slot.error = Some(message),
            Ok(answer) if answer.incomplete => {}
            Ok(Answer {
                content: Some(content),
                ..
            }) => slot.accept(content),
            Ok(_) => {
                *slot = Slot {
                    read: slot.read,
                    revision: slot.revision,
                    ..Default::default()
                }
            }
        }
        self.relocate_comments(key, cx);
        self.arrange_review(cx);
        self.follow_review(cx);
    }

    /// Reads the selected comparison again, on the user's request.
    pub(super) fn refresh_review(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.review_key()
            && let Some(slot) = self.review.slots.get_mut(&key)
        {
            slot.expire();
        }
        self.follow_review(cx);
    }

    /// Reads again what may have changed while nothing was watching.
    pub(in crate::app) fn refresh_stale_review(&mut self, all: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        for slot in self.review.slots.values_mut() {
            if all
                || slot.error.is_some()
                || slot
                    .read
                    .is_some_and(|read| now.duration_since(read) > FRESH)
            {
                slot.expire();
            }
        }
        self.follow_review(cx);
    }

    /// Reads the patch of a file that comes into view, and of those after it. `retry` also
    /// asks again for one that failed.
    pub(super) fn reach_review_file(
        &mut self,
        index: Option<usize>,
        retry: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.review_key() else {
            return;
        };
        let shown: Vec<_> = self.review.view.indexes().collect();
        let Some(slot) = self.review.slots.get_mut(&key) else {
            return;
        };
        if !slot.source.as_ref().is_some_and(|source| source.lazy()) {
            return;
        }
        if let Some(index) = index.filter(|_| retry)
            && matches!(slot.patches.get(&index), Some(Patch::Failed))
        {
            slot.patches.remove(&index);
        }
        let from = match index {
            None => 0,
            Some(index) => match shown.iter().position(|one| *one == index) {
                Some(from) => from,
                None => return,
            },
        };
        for index in shown.into_iter().skip(from).take(AHEAD) {
            slot.patches.entry(index).or_insert(Patch::Waiting);
        }
        self.read_patches(cx);
    }

    fn read_patches(&mut self, cx: &mut Context<Self>) {
        let (Some(key), Some(cwd)) = (self.review_key(), self.thread_folder().map(str::to_owned))
        else {
            return;
        };
        loop {
            let Some(slot) = self.review.slots.get(&key) else {
                return;
            };
            let reading = |patch: &&Patch| matches!(patch, Patch::Reading(_));
            if slot.patches.values().filter(reading).count() >= AT_ONCE {
                return;
            }
            let next = slot
                .patches
                .iter()
                .find(|(_, patch)| matches!(patch, Patch::Waiting));
            let (Some((&index, _)), Some(source)) = (next, slot.source.clone()) else {
                return;
            };
            let Some(input) = source.file_input(key, &cwd, index) else {
                return;
            };
            let answer = self.ask_review(Ask::Preview(input));
            let task = cx.spawn(async move |this, cx| {
                let file = match answer.recv().await {
                    Ok(Ok(value)) => {
                        let work = async move { source.file(key, index, &value) };
                        cx.background_executor().spawn(work).await
                    }
                    _ => None,
                };
                let _ = this.update(cx, |app, cx| app.receive_patch(key, index, file, cx));
            });
            if let Some(slot) = self.review.slots.get_mut(&key) {
                slot.patches.insert(index, Patch::Reading(task));
            }
        }
    }

    fn receive_patch(
        &mut self,
        key: Key,
        index: usize,
        file: Option<File>,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.review.slots.get_mut(&key) else {
            return;
        };
        let patch = match file {
            Some(_) => Patch::Read,
            None => Patch::Failed,
        };
        slot.patches.insert(index, patch);
        let file = file.or_else(|| slot.source.as_ref()?.unread(index, FAILED));
        if let (Some(file), Parsed::Files { files, .. }) = (file, &mut slot.shown)
            && let Some(known) = files.get_mut(index)
        {
            *known = file;
        }
        self.relocate_comments(key, cx);
        self.arrange_review(cx);
        self.read_patches(cx);
    }
}
