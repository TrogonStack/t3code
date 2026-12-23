//! Review comments in the thread's draft, as context records the message refers to.
use super::{
    Key, Target,
    patch::{File, excerpt, range_label},
    view::{entry_for, locate},
};
use crate::app::*;
use crate::composer_context as context;
use crate::net::uploads;
use serde_json::{Value, json};
use std::ops::Range;

const KIND: &str = "review-comment";
const MOST_TEXT: usize = 120_000;
const MOST_FILES: usize = 100;

/// A comment that is waiting in the draft.
#[derive(Clone, Debug)]
pub(super) struct Quoted {
    pub id: String,
    pub path: String,
    pub lines: Range<usize>,
    pub diff: String,
    pub label: String,
    pub text: String,
}

impl Quoted {
    fn read(record: &Value) -> Option<Self> {
        let text = |key: &str| record[key].as_str().map(str::to_owned);
        let index = |key: &str| usize::try_from(record[key].as_u64()?).ok();
        Some(Self {
            id: text("contextId")?,
            path: text("filePath")?,
            lines: index("startIndex")?..index("endIndex")?.checked_add(1)?,
            diff: text("diff")?,
            label: text("rangeLabel")?,
            text: text("text")?,
        })
    }
}

fn chip_name(path: &str, range: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    format!("{name} {range}")
}

fn record(target: &Target, id: &str, text: &str) -> Value {
    let lines = target.quoted();
    let range = range_label(lines);
    let title = match &*target.title {
        "" => "Review",
        title => title,
    };
    json!({
        "version": 1,
        "contextId": id,
        "kind": KIND,
        "label": context::label(&chip_name(&target.path, &range), KIND),
        "sectionId": target.section,
        "sectionTitle": title,
        "filePath": target.path,
        "startIndex": target.range.start,
        "endIndex": target.range.end.saturating_sub(1),
        "rangeLabel": range,
        "text": text,
        "diff": excerpt(lines),
        "fenceLanguage": "diff",
    })
}

/// Follows the quoted lines to where the refreshed file has them.
fn moved(record: &Value, files: &[File]) -> Option<Value> {
    let quoted = Quoted::read(record)?;
    let index = entry_for(files.iter().enumerate(), &quoted)?;
    let lines = &files.get(index)?.lines;
    let range = locate(lines, &quoted)?;
    if range == quoted.lines {
        return None;
    }
    let found = lines.get(range.clone())?;
    let label = range_label(found);
    let mut record = record.clone();
    record["label"] = json!(context::label(&chip_name(&quoted.path, &label), KIND));
    record["startIndex"] = json!(range.start);
    record["endIndex"] = json!(range.end - 1);
    record["rangeLabel"] = json!(label);
    record["diff"] = json!(excerpt(found));
    Some(record)
}

impl App {
    fn review_records(&self, cx: &Context<Self>) -> Vec<Value> {
        let options = self.draft.options.as_ref();
        let records = options.map_or(&[][..], |options| &options.context);
        let mut records = context::retained(&self.input.read(cx).text(), records);
        records.retain(|record| {
            let section = record["sectionId"].as_str().unwrap_or_default();
            record["kind"] == KIND && !section.starts_with("pull-request:")
        });
        records
    }

    /// The comments in the draft: how many there are, and those on the given comparison.
    pub(super) fn quoted_in(&self, section: &str, cx: &Context<Self>) -> (usize, Vec<Quoted>) {
        let records = self.review_records(cx);
        let here = records.iter().filter(|one| one["sectionId"] == section);
        (records.len(), here.filter_map(Quoted::read).collect())
    }

    pub(super) fn relocate_comments(&mut self, key: Key, cx: &mut Context<Self>) {
        let section = key.id();
        let Some(slot) = self.review.slots.get(&key) else {
            return;
        };
        let records = self.review_records(cx);
        let here = records.iter().filter(|one| one["sectionId"] == *section);
        let changed: Vec<_> = here.filter_map(|one| moved(one, slot.files())).collect();
        if changed.is_empty() {
            return;
        }
        let known = self.draft.options.iter_mut();
        for known in known.flat_map(|options| &mut options.context) {
            if let Some(new) = changed
                .iter()
                .find(|new| new["contextId"] == known["contextId"])
            {
                *known = new.clone();
            }
        }
        self.input.update(cx, |input, cx| {
            for new in &changed {
                let (Some(id), Some(label)) = (new["contextId"].as_str(), new["label"].as_str())
                else {
                    continue;
                };
                let text = input.text();
                let mut used = context::refs(&text);
                used.retain(|one| one.kind == KIND && one.id == id);
                for one in used.into_iter().rev() {
                    input.amend(one.range, &context::link(label, KIND, id), cx);
                }
            }
        });
        self.save_draft(cx);
    }

    /// Adds a finished comment to the draft of the open thread.
    pub(super) fn add_review_comment(
        &mut self,
        target: &Target,
        text: &str,
        files: uploads::Files,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Ok(id) = crate::compose::new_id() else {
            return false;
        };
        let record = record(target, &id, text);
        let label = record["label"].as_str().unwrap_or(KIND);
        let mut link = context::link(label, KIND, &id);
        let (mut draft, place) = {
            let input = self.input.read(cx);
            (input.text(), input.selection())
        };
        let spaced = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace());
        if spaced(draft.get(..place.start).and_then(|t| t.chars().next_back())) {
            link.insert(0, ' ');
        }
        let limit = self
            .thread_env()
            .and_then(|env| env.info.as_ref())
            .map_or(0, |info| info.file_limit);
        let (mut attached, mut rejected) = (self.draft.attachments.clone(), 0);
        for file in files {
            let Some(reference) = file.reference.clone() else {
                rejected += 1;
                continue;
            };
            let kind = if file.image() { "image" } else { "file" };
            let token = context::link(&file.name, kind, &reference);
            attached.push(file);
            if attached.len() > MOST_FILES || uploads::validate(&attached, limit).is_err() {
                attached.pop();
                rejected += 1;
            } else {
                link.push(' ');
                link.push_str(&token);
            }
        }
        let after = draft.get(place.end..).and_then(|t| t.chars().next());
        if after.is_none() || spaced(after) {
            link.push(' ');
        }
        draft.replace_range(place.clone(), &link);
        let fits = draft.encode_utf16().count() <= MOST_TEXT;
        let before = self.draft_frame(cx);
        if !fits || !self.attach_record(record, cx) {
            self.alert(
                "Too many context items",
                "Remove some context from the draft and try again.",
                window,
                cx,
            );
            return false;
        }
        if attached.len() > self.draft.attachments.len() {
            self.draft.attachments = attached;
            self.sync_draft_uploads();
        }
        self.replace_trigger(&place, &link, window, cx);
        self.record_draft_action(before);
        self.save_draft(cx);
        if rejected > 0 {
            let note = self.local_count(
                "{count} comment attachments were not added. Messages can contain at most {max} attachments.",
                rejected,
            );
            self.send_error = Some(note.replace("{max}", &MOST_FILES.to_string()));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::Line;
    use super::*;

    #[test]
    fn a_comment_keeps_its_wire_form_and_follows_its_lines() {
        let lines: Vec<_> = (1..=4)
            .map(|n| Line::plain(n, &format!("line {n}")))
            .collect();
        let target = Target {
            path: "src/main.rs".into(),
            section: "git:working-tree".into(),
            title: String::new(),
            range: 1..3,
            lines: lines.into(),
        };
        let sent = record(&target, "id", "Rename this");
        assert_eq!(sent["label"], "main.rs 2 to 3");
        assert_eq!(sent["sectionTitle"], "Review");
        assert_eq!(
            (&sent["startIndex"], &sent["endIndex"]),
            (&json!(1), &json!(2))
        );
        assert_eq!(sent["diff"], "@@ -2,2 +2,2 @@\n line 2\n line 3");

        let shifted: Vec<_> = [(1, "new"), (2, "line 1"), (3, "line 2"), (4, "line 3")]
            .map(|(n, text)| Line::plain(n, text))
            .into();
        let file = File {
            path: "src/main.rs".into(),
            lines: shifted.into(),
            ..Default::default()
        };
        let moved_to = moved(&sent, std::slice::from_ref(&file)).unwrap();
        assert_eq!(moved_to["label"], "main.rs 3 to 4");
        assert_eq!(moved_to["startIndex"], 2);
        assert!(moved(&moved_to, &[file]).is_none());
    }
}
