//! What the shell knows about the open thread and the threads below it.
use super::*;
pub(crate) use state::Ask;

/// A subagent's title without the prefixes providers put before its name.
pub fn subagent_title(title: &str) -> String {
    let shown = match title.get(..9) {
        Some(prefix) if prefix.eq_ignore_ascii_case("subagent:") => title[9..].trim_start(),
        _ => title,
    };
    let Some(path) = shown.strip_prefix("/root/") else {
        return shown.into();
    };
    let name = path.strip_suffix('/').unwrap_or(path);
    let mut words = String::new();
    for word in name
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .split(|c: char| c == '_' || c.is_whitespace())
        .filter(|word| !word.is_empty())
    {
        if !words.is_empty() {
            words.push(' ');
        }
        let mut letters = word.chars();
        words.extend(letters.next().into_iter().flat_map(char::to_uppercase));
        words.push_str(letters.as_str());
    }
    if words.is_empty() {
        shown.into()
    } else {
        words
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Child {
    pub id: String,
    pub title: String,
    pub side: bool,
    /// It waits for an approval rather than an answer.
    pub approval: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SideChat {
    pub id: String,
    pub title: String,
    pub ask: Option<Ask>,
}

fn child(thread: &Value) -> Option<Child> {
    Some(Child {
        id: text(thread, "id")?.into(),
        title: subagent_title(text(thread, "title").unwrap_or_default()),
        side: thread["lineage"]["sideChat"] == true,
        approval: state::awaits_approval(thread),
    })
}

impl Shell {
    pub fn thread(&self, id: &str) -> Option<&Value> {
        self.threads.get(id)
    }

    pub fn thread_row(&self, id: &str) -> Option<ThreadRow> {
        let thread = self.threads.get(id)?;
        let requests = state::child_requests(&self.threads);
        Some(state::row(self, thread, requests.get(id).copied()))
    }

    pub fn project(&self, id: &str) -> Option<&Project> {
        self.projects.get(id)
    }

    fn rows_below(&self, id: &str) -> Vec<&Value> {
        let here = self.environment_id();
        let mut children: Vec<_> = self
            .threads
            .values()
            .filter(|thread| {
                let lineage = &thread["lineage"];
                if text(lineage, "parentThreadId").is_some()
                    && (lineage["relationshipToParent"] == "subagent"
                        || lineage["sideChat"] == true)
                {
                    lineage["parentThreadId"] == id
                } else {
                    let from = &thread["delegatedFrom"];
                    from["threadId"] == id && from["environmentId"].as_str() == here
                }
            })
            .filter(|thread| listed(thread))
            .collect();
        children.sort_by_key(|thread| (text(thread, "createdAt"), text(thread, "id")));
        children
    }

    /// Threads at any depth below this one that wait for the person, nearest first.
    pub fn asking_below(&self, id: &str) -> Vec<Child> {
        let mut seen = HashSet::from([id.to_owned()]);
        let mut parents = vec![id.to_owned()];
        let mut asking = Vec::new();
        let mut next = 0;
        while let Some(parent) = parents.get(next).cloned() {
            next += 1;
            for thread in self.rows_below(&parent) {
                let Some(row) = child(thread).filter(|row| seen.insert(row.id.clone())) else {
                    continue;
                };
                parents.push(row.id.clone());
                if state::child_ask(thread).is_some() {
                    asking.push(row);
                }
            }
        }
        asking
    }

    pub fn side_chats(&self, id: &str) -> Vec<SideChat> {
        let chats: Vec<_> = self
            .rows_below(id)
            .into_iter()
            .filter(|thread| thread["lineage"]["sideChat"] == true)
            .collect();
        if chats.is_empty() {
            return vec![];
        }
        let requests = state::child_requests(&self.threads);
        chats
            .into_iter()
            .filter_map(|thread| {
                let id = text(thread, "id")?;
                Some(SideChat {
                    ask: state::own_ask(thread).max(requests.get(id).copied()),
                    id: id.into(),
                    title: text(thread, "title").unwrap_or_default().into(),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn children_that_wait_are_listed_through_quiet_ones_and_provider_subagents_never_are() {
        let thread = |id: &str, parent: &str, extra: Value| {
            let mut thread = json!({"id":id,"title":id,"status":"running","createdAt":id,
                "lineage":{"parentThreadId":parent,"relationshipToParent":"subagent"}});
            for (key, value) in extra.as_object().unwrap() {
                thread[key] = value.clone();
            }
            thread
        };
        let question = json!({"kind":"user_input"});
        let mut shell = Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{"threads":[
            {"id":"top","title":"top","status":"idle"},
            thread("a", "top", json!({})),
            thread("b", "a", json!({"pendingRuntimeRequest":question})),
            thread("c", "top", json!({"creationSource":"provider","pendingRuntimeRequest":question})),
            thread("d", "top", json!({"status":"idle","activityRunStatus":null,
                "pendingRuntimeRequest":{"kind":"command"}})),
            {"id":"e","title":"e","status":"idle","createdAt":"e","pendingRuntimeRequest":{"kind":"command"},
                "lineage":{"parentThreadId":"top","sideChat":true}},
        ]}}));
        let asking: Vec<_> = shell
            .asking_below("top")
            .into_iter()
            .map(|child| (child.id, child.side, child.approval))
            .collect();
        assert_eq!(
            asking,
            [("e".into(), true, true), ("b".into(), false, false)]
        );
        assert_eq!(shell.side_chats("top")[0].ask, Some(Ask::Approval));
    }
}
