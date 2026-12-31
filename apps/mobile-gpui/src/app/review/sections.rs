//! One comparison of the review screen, as the server sent it.
use super::patch::{File, Kind, Parsed, Part, parse};
use serde_json::{Value, json};
use std::collections::HashMap;

pub(super) const LOADING: &str = "Loading diff…";
pub(super) const FAILED: &str = "Could not load diff. Select the file to retry.";
const CUT: &str = "This preview exceeds the size limit. Changes shown are incomplete.";
const CUT_COUNTED: &str = "This preview exceeds the size limit. Changes shown are incomplete. Counts include all changes.";
const CUT_FILE: &str = "File preview exceeds the size limit. Counts include all changes.";
const UNREADABLE: &str = "Could not display file preview.";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Key {
    Branch,
    Tree,
    Turn(u32),
}

impl Key {
    pub fn id(self) -> String {
        match self {
            Self::Branch => "git:branch-range".into(),
            Self::Tree => "git:working-tree".into(),
            Self::Turn(ordinal) => format!("turn:{ordinal}"),
        }
    }

    pub fn source_kind(self) -> Option<&'static str> {
        match self {
            Self::Branch => Some("branch-range"),
            Self::Tree => Some("working-tree"),
            Self::Turn(_) => None,
        }
    }
}

/// A changed file the server counted. Its own patch may still have to be read.
#[derive(Clone, Debug)]
struct Listed {
    path: String,
    previous: Option<String>,
    change: Option<String>,
    added: u64,
    deleted: u64,
}

impl Listed {
    fn read(value: &Value) -> Option<Self> {
        let text = |key: &str| value[key].as_str().map(str::to_owned);
        Some(Self {
            path: text("path")?,
            previous: text("previousPath"),
            change: text("changeType"),
            added: value["additions"].as_u64().unwrap_or(0),
            deleted: value["deletions"].as_u64().unwrap_or(0),
        })
    }

    fn file(&self, notice: Option<&'static str>, loaded: Option<File>) -> File {
        let named = self.change.as_deref().and_then(Kind::named);
        let kind = loaded.as_ref().map(|file| file.kind).or(named);
        File {
            path: self.path.clone(),
            previous: self.previous.clone(),
            kind: kind.unwrap_or_default(),
            added: self.added,
            deleted: self.deleted,
            notice,
            ..loaded.unwrap_or_default()
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Source {
    pub title: Option<String>,
    base: Option<String>,
    head: Option<String>,
    merge_base: Option<String>,
    /// The changes the server counted, which a shortened diff does not cover.
    pub totals: Option<(u64, u64)>,
    /// The files whose patches come one by one.
    listed: Option<Vec<Listed>>,
}

impl Source {
    /// A preview's changes, or nothing when the folder has no such comparison.
    pub fn preview(value: &Value, key: Key) -> Option<(Self, Parsed)> {
        let source = source(value, key.source_kind()?)?;
        let text = |key: &str| source[key].as_str().map(str::to_owned);
        let files = source["files"]
            .as_array()
            .map(|files| files.iter().filter_map(Listed::read).collect::<Vec<_>>());
        let truncated = source["truncated"] == true;
        let totals = files.as_ref().map(|files| {
            files.iter().fold((0, 0), |(added, deleted), file| {
                (added + file.added, deleted + file.deleted)
            })
        });
        let (parsed, listed) = match files {
            Some(files) if truncated && !files.is_empty() => {
                let shown = files.iter().map(|file| file.file(Some(LOADING), None));
                let parsed = Parsed::Files {
                    files: shown.collect(),
                    notice: None,
                };
                (parsed, Some(files))
            }
            files => {
                let diff = text("diff").unwrap_or_default();
                let mut read = parse(&[Part {
                    folder: String::new(),
                    diff,
                }]);
                if let Parsed::Files {
                    files: shown,
                    notice,
                } = &mut read
                {
                    if truncated {
                        *notice = Some(if files.is_some() { CUT_COUNTED } else { CUT });
                    }
                    count(shown, files.as_deref().unwrap_or_default());
                }
                (read, None)
            }
        };
        let source = Self {
            title: text("title"),
            base: text("baseRef"),
            head: text("headRef"),
            merge_base: text("mergeBase"),
            totals,
            listed,
        };
        Some((source, parsed))
    }

    pub fn turn(value: &Value) -> (Self, Parsed) {
        let part = |folder: &Value, diff: &Value| Part {
            folder: folder.as_str().unwrap_or_default().to_owned(),
            diff: diff.as_str().unwrap_or_default().to_owned(),
        };
        let mut parts = vec![part(&Value::Null, &value["diff"])];
        let repositories = value["repositories"].as_array().into_iter().flatten();
        parts.extend(repositories.map(|one| part(&one["relativePath"], &one["diff"])));
        (Self::default(), parse(&parts))
    }

    pub fn lazy(&self) -> bool {
        self.listed.is_some()
    }

    /// What a branch comparison stands between.
    pub fn range(&self) -> Option<String> {
        let head = self.head.as_deref().unwrap_or("HEAD");
        let base = self.base.as_deref().filter(|base| !base.is_empty())?;
        Some(format!("{base} ... {head}"))
    }

    /// The request for one file's patch.
    pub fn file_input(&self, key: Key, cwd: &str, index: usize) -> Option<Value> {
        let file = self.listed.as_ref()?.get(index)?;
        let mut one = json!({
            "path": file.path,
            "previousPath": file.previous,
            "sourceKind": key.source_kind()?,
        });
        if let Some(change) = &file.change {
            one["changeType"] = json!(change);
        }
        let mut input = json!({ "cwd": cwd, "file": one });
        for (name, value) in [("baseRef", &self.base), ("mergeBase", &self.merge_base)] {
            if let Some(value) = value {
                input[name] = json!(value);
            }
        }
        Some(input)
    }

    /// The file as its own patch shows it, `None` when the answer no longer has it.
    pub fn file(&self, key: Key, index: usize, value: &Value) -> Option<File> {
        let listed = self.listed.as_ref()?.get(index)?;
        let source = source(value, key.source_kind()?)?;
        let parsed = parse(&[Part {
            folder: String::new(),
            diff: source["diff"].as_str().unwrap_or_default().to_owned(),
        }]);
        let mut files = match parsed {
            Parsed::Files { files, .. } => files,
            _ => vec![],
        };
        let only = files.len() == 1
            && source["files"]
                .as_array()
                .is_some_and(|files| matches!(&files[..], [one] if one["path"] == *listed.path));
        let at = files.iter().position(|file| file.path == listed.path);
        let loaded = at.or(only.then_some(0)).map(|at| files.swap_remove(at));
        let notice = match &loaded {
            None => Some(UNREADABLE),
            Some(_) if source["truncated"] == true => Some(CUT_FILE),
            Some(file) => file.notice,
        };
        Some(listed.file(notice, loaded))
    }

    pub fn unread(&self, index: usize, notice: &'static str) -> Option<File> {
        Some(self.listed.as_ref()?.get(index)?.file(Some(notice), None))
    }
}

fn source<'a>(value: &'a Value, kind: &str) -> Option<&'a Value> {
    let sources = value["sources"].as_array()?;
    sources.iter().find(|source| source["kind"] == kind)
}

fn count(shown: &mut [File], listed: &[Listed]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for file in shown.iter() {
        *seen.entry(file.path.clone()).or_default() += 1;
    }
    let listed: HashMap<_, _> = listed.iter().map(|file| (&file.path, file)).collect();
    for file in shown {
        if let Some(known) = listed.get(&file.path).filter(|_| seen[&file.path] == 1) {
            (file.added, file.deleted) = (known.added, known.deleted);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_too_long_to_send_is_read_file_by_file() {
        let listed = |path: &str| json!({"path": path, "previousPath": null, "additions": 900, "deletions": 1});
        let value = json!({"sources": [{
            "kind": "branch-range", "baseRef": "main", "headRef": null, "truncated": true,
            "diff": "diff --git a/a b/a\n", "files": [listed("a"), listed("b")],
        }]});
        assert!(Source::preview(&value, Key::Tree).is_none());
        let (source, _) = Source::preview(&value, Key::Branch).unwrap();
        assert!(source.lazy());
        assert_eq!(source.totals, Some((1800, 2)));
        assert_eq!(source.range().as_deref(), Some("main ... HEAD"));
        let input = source.file_input(Key::Branch, "/w", 1).unwrap();
        let file = json!({"path": "b", "previousPath": null, "sourceKind": "branch-range"});
        assert_eq!(input, json!({"cwd": "/w", "baseRef": "main", "file": file}));
        let answer = |diff: &str| json!({"sources": [{"kind": "branch-range", "truncated": true, "diff": diff}]});
        let patch = "diff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1 @@\n-x\n+y\n";
        let file = source.file(Key::Branch, 1, &answer(patch)).unwrap();
        assert_eq!((file.added, file.lines.len()), (900, 2));
        assert_eq!(file.notice, Some(CUT_FILE));
        let file = source.file(Key::Branch, 1, &answer("")).unwrap();
        assert_eq!(file.notice, Some(UNREADABLE));
        let gone = json!({"sources": []});
        assert!(source.file(Key::Branch, 1, &gone).is_none());
    }
}
