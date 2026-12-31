use super::*;
use crate::composer_context::{refs, thread_link};
use crate::net::transcript::Mention;
use crate::net::uploads::Picked;

fn escaped(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    for c in label.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The address of a chip for a skill, which ends with its place among those of the thread.
const SKILL: &str = "t3-context://v1/skill/$";

/// A thread read through a link names files, skills and context of a machine that this app cannot
/// open them on.
pub(super) fn points_elsewhere(row: &str, url: &str) -> bool {
    thread_panels::is_linked_row(row)
        && thread_link(url).is_none()
        && (url.starts_with("t3-") || transcript::linked_file(url).is_some())
}

impl App {
    /// The text with every chip named and typed after what it refers to.
    pub(super) fn with_mentions(&self, text: &str, mentions: &[Mention]) -> Option<String> {
        let found = refs(text);
        if found.is_empty() {
            return None;
        }
        let mut shown = text.to_owned();
        for item in found.iter().rev() {
            let (look, label) = match mentions.iter().find(|own| own.id == item.id) {
                Some(Mention {
                    look,
                    label,
                    size: Some(size),
                    ..
                }) => {
                    let size = message_files::readable_size(*size);
                    (look.as_str(), format!("{label} · {size}"))
                }
                Some(own) => (own.look.as_str(), item.label.to_owned()),
                None => {
                    let label = self.local("{label} (unavailable)");
                    ("missing", label.replace("{label}", item.label))
                }
            };
            let chip = format!("[{}](t3-context://v1/{look}/{})", escaped(&label), item.id);
            shown.replace_range(item.range.clone(), &chip);
        }
        Some(shown)
    }

    pub(super) fn named_entry(&self, entry: &Entry) -> Entry {
        let mentions = self.media.rows.get(&entry.id).map(|row| &row.mentions[..]);
        let named = self.with_mentions(&entry.text, mentions.unwrap_or_default());
        let text = named.map_or_else(|| entry.text.clone(), Into::into);
        self.linked_entry(&Entry {
            text,
            ..entry.clone()
        })
    }

    /// The skills that the agent of the open thread offers in its folder.
    pub(super) fn thread_skills(&self) -> &[crate::provider_commands::Skill] {
        let known = self.media_scope().and_then(|(env, _)| {
            let (instance, _) = self.open_row()?.model.as_ref()?;
            let providers = &env.info.as_ref()?.providers;
            providers.iter().find(|own| own.instance == *instance)
        });
        known.map_or(&[], |provider| {
            let folder = self.workspace_folder();
            provider.offer.at(folder.as_deref()).every_skill()
        })
    }

    /// The skill that a chip in a message stands for.
    pub(super) fn chip_skill(&self, url: &str) -> Option<&crate::provider_commands::Skill> {
        let at: usize = url.strip_prefix(SKILL)?.parse().ok()?;
        self.thread_skills().get(at)
    }

    /// The entry with every link to a thread written with the current title of that thread.
    pub(super) fn linked_entry(&self, entry: &Entry) -> Entry {
        use pulldown_cmark::{Event, Parser, Tag};
        let mut entry = entry.clone();
        if entry.text.contains('$') {
            let skills = self.thread_skills();
            let mut shown = entry.text.to_string();
            for (span, skill) in crate::skills::named(&entry.text, skills).into_iter().rev() {
                let at = skills
                    .iter()
                    .position(|own| own == skill)
                    .unwrap_or_default();
                shown.replace_range(span, &format!("[{}]({SKILL}{at})", escaped(skill.title())));
            }
            entry.text = shown.into();
        }
        if !crate::composer_context::links_threads(&entry.text) {
            return entry;
        }
        let mut shown = entry.text.to_string();
        let links: Vec<_> = Parser::new(&entry.text)
            .into_offset_iter()
            .filter_map(|(event, span)| match event {
                Event::Start(Tag::Link { dest_url, .. }) => Some((dest_url, span)),
                _ => None,
            })
            .collect();
        for (url, span) in links.into_iter().rev() {
            let Some((environment, thread)) = thread_link(&url) else {
                continue;
            };
            let known = self.known_thread(environment.as_deref(), &thread);
            if let Some((_, title)) = known
                && !title.trim().is_empty()
            {
                shown.replace_range(span, &format!("[{}]({url})", escaped(title.trim())));
            }
        }
        entry.text = shown.into();
        entry
    }

    pub(super) fn waiting_blocks(
        &self,
        text: &str,
        context: &[serde_json::Value],
        files: &[std::sync::Arc<Picked>],
    ) -> std::rc::Rc<[transcript::Block]> {
        let own = files.iter().filter_map(|file| {
            Some(Mention {
                id: file.reference.clone()?,
                look: match file.mime.split('/').next() {
                    Some(kind @ ("image" | "video")) => kind.into(),
                    _ => "file".into(),
                },
                label: file.name.clone(),
                size: Some(file.size),
                record: Default::default(),
                file: None,
                thread: None,
            })
        });
        let known = context.iter().filter_map(Mention::read);
        let mentions: Vec<_> = own.chain(known).collect();
        let named = self.with_mentions(text, &mentions);
        transcript::blocks(named.as_deref().unwrap_or(text))
    }

    pub(super) fn follow_link(
        &mut self,
        url: &str,
        row: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if points_elsewhere(row, url) {
            return;
        }
        if let Some(skill) = self.chip_skill(url) {
            if let Some(path) = skill.path.clone() {
                crate::phone::selection_tick();
                self.open_file(&path, None, window, cx);
            }
            return;
        }
        if let Some((environment, thread)) = thread_link(url) {
            let mut known = self.open_known_thread(environment.as_deref(), &thread, cx);
            if let Some(machine) = environment.filter(|machine| !known && self.reads_far(machine)) {
                self.open_far((machine, thread), String::new(), window, cx);
                known = true;
            }
            if !known && !url.starts_with("t3-") {
                cx.open_url(url);
            }
            return;
        }
        if let Some((path, line)) = transcript::linked_file(url) {
            crate::phone::selection_tick();
            self.open_linked_file(&path, line, row, window, cx);
            return;
        }
        if let Some(url) = self.local_address(url) {
            self.open_local(url, window, cx);
            return;
        }
        if !url.starts_with("t3-") {
            cx.open_url(url);
            return;
        }
        if let Some(quote) = crate::quote::Quote::parse(url) {
            self.open_quote(quote, None, window, cx);
            return;
        }
        let Some((_, id)) = url
            .strip_prefix("t3-context://v1/")
            .and_then(|rest| rest.split_once('/'))
        else {
            return;
        };
        let Some(extras) = self.media.rows.get(row.as_ref()) else {
            return;
        };
        let Some(own) = extras.mentions.iter().find(|own| own.id == id) else {
            let entry = self.transcript.iter().flat_map(|entries| entries.iter());
            let label = entry
                .filter(|entry| entry.id == row.as_ref())
                .find_map(|entry| {
                    let found = refs(&entry.text);
                    Some(found.iter().find(|item| item.id == id)?.label.to_owned())
                });
            self.open_context(label.unwrap_or_default(), None, window, cx);
            return;
        };
        let file = extras
            .files
            .iter()
            .find(|file| Some(&file.id) == own.file.as_ref());
        if let Some(file) = file.cloned() {
            self.open_media(file, row, window, cx);
        } else if let Some((environment, thread)) = own.thread.clone() {
            self.open_known_thread(Some(&environment), &thread, cx);
        } else {
            let (label, record) = (own.label.clone(), own.record.clone());
            self.open_context(label, Some(&record), window, cx);
        }
    }

    pub(super) fn open_known_thread(
        &mut self,
        environment: Option<&str>,
        thread: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let known = self.known_thread(environment, thread);
        if let Some((owner, title)) = known.clone() {
            self.open(owner, thread.to_owned(), title, cx);
        }
        known.is_some()
    }
}
