//! What each turn of the open thread changed, from its checkpoints.
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    pub name: String,
    /// The repository's folder from the thread's own one, when both share a root.
    pub folder: Option<String>,
    /// The turn changed this repository, but nothing was recorded before it to compare with.
    pub unlisted: bool,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    pub ordinal: u32,
    /// The checkpoint's status, `ready`, `missing` or `error`.
    pub status: String,
    pub files: u64,
    /// Whether the thread's own folder changed.
    pub root: bool,
    pub repositories: Vec<Repository>,
}

#[derive(Default)]
pub(super) struct Checkpoints {
    scopes: Vec<Value>,
    items: Vec<Value>,
    turns: Option<Arc<[Turn]>>,
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key].as_str()
}

fn has_files(checkpoint: &Value) -> bool {
    checkpoint["files"]
        .as_array()
        .is_some_and(|files| !files.is_empty())
}

fn count(checkpoint: &Value) -> u64 {
    let listed = checkpoint["files"].as_array().map_or(0, Vec::len) as u64;
    checkpoint["filesTotal"]["count"].as_u64().unwrap_or(listed)
}

impl Checkpoints {
    pub fn load(projection: &Value) -> Self {
        let list = |key: &str| projection[key].as_array().cloned().unwrap_or_default();
        Self {
            scopes: list("checkpointScopes"),
            items: list("checkpoints"),
            turns: None,
        }
    }

    /// Whether the event was about a checkpoint.
    pub fn apply(&mut self, kind: &str, payload: &Value) -> bool {
        let items = match kind {
            "checkpoint.captured" => &mut self.items,
            "checkpoint-scope.created" => &mut self.scopes,
            _ => return false,
        };
        match items.iter_mut().find(|known| known["id"] == payload["id"]) {
            Some(known) => *known = payload.clone(),
            None => items.push(payload.clone()),
        }
        self.turns = None;
        true
    }

    /// The turns that can be reviewed, newest first.
    pub fn turns(&mut self) -> Arc<[Turn]> {
        if let Some(turns) = &self.turns {
            return turns.clone();
        }
        let turns = self.derive();
        self.turns = Some(turns.clone());
        turns
    }

    fn scope(&self, id: &Value) -> Option<&Value> {
        self.scopes.iter().find(|scope| scope["id"] == *id)
    }

    fn repository(&self, checkpoint: &Value) -> Option<Repository> {
        let scope = self.scope(&checkpoint["scopeId"])?;
        let path = text(scope, "repositoryPath")?;
        if checkpoint["status"] != "ready" {
            return None;
        }
        let before = checkpoint["ordinalWithinScope"].as_u64()?.checked_sub(1);
        let unlisted = !has_files(checkpoint)
            && self.items.iter().any(|other| {
                other["scopeId"] == checkpoint["scopeId"]
                    && other["status"] == "missing"
                    && before.is_some()
                    && other["ordinalWithinScope"].as_u64() == before
            });
        if !has_files(checkpoint) && !unlisted {
            return None;
        }
        let cwd = text(scope, "cwd").unwrap_or_default();
        let base = |path: &str| {
            let name = path
                .trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .next();
            name.unwrap_or_default().to_owned()
        };
        let parent = self.scope(&scope["parentScopeId"]);
        Some(Repository {
            name: text(scope, "label").map_or_else(|| base(cwd), str::to_owned),
            folder: parent
                .and_then(|parent| text(parent, "cwd"))
                .and_then(|from| relative(from, cwd)),
            unlisted,
            path: path.to_owned(),
        })
    }

    fn derive(&self) -> Arc<[Turn]> {
        let mut turns: Vec<Turn> = vec![];
        for checkpoint in &self.items {
            let ordinal = checkpoint["appRunOrdinal"].as_u64();
            let (Some(ordinal), Some(run), Some(status)) = (
                ordinal.and_then(|ordinal| u32::try_from(ordinal).ok()),
                text(checkpoint, "runId"),
                text(checkpoint, "status").filter(|status| *status != "stale"),
            ) else {
                continue;
            };
            let scope = self.scope(&checkpoint["scopeId"]);
            if scope.is_some_and(|scope| scope["repositoryPath"].is_string()) {
                continue;
            }
            let mut files = count(checkpoint);
            let mut repositories = vec![];
            for other in &self.items {
                if text(other, "runId") == Some(run)
                    && let Some(repository) = self.repository(other)
                {
                    files += count(other);
                    repositories.push(repository);
                }
            }
            repositories.sort_by(|a, b| {
                let key = |r: &Repository| (r.name.to_lowercase(), r.path.clone());
                key(a).cmp(&key(b))
            });
            let root = has_files(checkpoint);
            if status == "ready" || root || !repositories.is_empty() {
                turns.push(Turn {
                    ordinal,
                    status: status.to_owned(),
                    files,
                    root,
                    repositories,
                });
            }
        }
        turns.sort_by_key(|turn| std::cmp::Reverse(turn.ordinal));
        turns.into()
    }
}

fn segments(path: &str) -> Option<(String, Vec<String>)> {
    let split = |path: &str| {
        let parts = path.split('/').filter(|part| !part.is_empty());
        parts.map(str::to_owned).collect::<Vec<_>>()
    };
    if path.starts_with('/') {
        return Some(("/".into(), split(path)));
    }
    let mut parts = split(&path.replace('\\', "/"));
    if path.starts_with('\\') {
        return Some(("\\".into(), parts));
    }
    let drive = parts
        .first()
        .filter(|drive| matches!(drive.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic()));
    let drive = drive?.to_lowercase();
    Some((drive, parts.split_off(1)))
}

fn relative(from: &str, to: &str) -> Option<String> {
    let ((root, from), (other, to)) = (segments(from)?, segments(to)?);
    if root != other {
        return None;
    }
    let same = |(a, b): &(&String, &String)| {
        if root == "/" {
            a == b
        } else {
            a.to_lowercase() == b.to_lowercase()
        }
    };
    let shared = from.iter().zip(&to).take_while(same).count();
    let up = from.iter().skip(shared).map(|_| "..");
    let down = to.iter().skip(shared).map(String::as_str);
    Some(up.chain(down).collect::<Vec<_>>().join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn turns_join_the_thread_and_its_repositories_newest_first() {
        let file = json!([{"path":"a","kind":"modified","additions":1,"deletions":0}]);
        let item = |id: &str,
                    scope: &str,
                    run: Value,
                    ordinal: Value,
                    at: u64,
                    status: &str,
                    files: &Value| json!({"id":id,"scopeId":scope,"runId":run,"appRunOrdinal":ordinal,"ordinalWithinScope":at,"status":status,"files":files});
        let none = json!([]);
        let mut checkpoints = Checkpoints::load(&json!({
            "checkpointScopes":[
                {"id":"root","parentScopeId":null,"cwd":"/work/app"},
                {"id":"lib","parentScopeId":"root","cwd":"/work/lib","repositoryPath":"/work/lib"},
            ],
            "checkpoints":[
                item("a", "root", json!("r1"), json!(1), 1, "ready", &file),
                item("b", "root", json!("r2"), json!(2), 2, "missing", &none),
                item("c", "root", json!("r3"), json!(3), 3, "missing", &none),
                item("d", "lib", json!(null), json!(null), 1, "missing", &none),
                item("e", "lib", json!("r2"), json!(null), 2, "ready", &none),
            ],
        }));
        let turns = checkpoints.turns();
        let shown: Vec<_> = turns.iter().map(|t| (t.ordinal, t.files, t.root)).collect();
        assert_eq!(shown, [(2, 0, false), (1, 1, true)]);
        let repository = &turns[0].repositories[0];
        assert_eq!(repository.name, "lib");
        assert_eq!(repository.folder.as_deref(), Some("../lib"));
        assert!(repository.unlisted);
        let late = item("c", "root", json!("r3"), json!(3), 3, "ready", &file);
        assert!(checkpoints.apply("checkpoint.captured", &late));
        assert_eq!(checkpoints.turns()[0].ordinal, 3);
    }
}
