use crate::rpc::Method;
use crate::shell_model::ThreadRow;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

mod ranking;
pub use ranking::{
    Opens, PullRequest, Query, Subject, Use, match_terms, match_threads, order, project_path,
};

const MATCH_LIMIT: usize = 50;
const QUERY_UNITS: usize = 200;
const HALF_LIFE_MS: f64 = 14.0 * 86_400_000.0;

pub struct SearchThreads;

impl Method for SearchThreads {
    const TAG: &'static str = "orchestration.searchThreads";
    type Payload = Value;
    type Success = Value;
}

// The shared schema counts UTF-16 units. Cut on a character boundary.
fn bounded(query: &str) -> &str {
    let query = query.trim();
    let mut units = 0;
    for (index, ch) in query.char_indices() {
        units += ch.len_utf16();
        if units > QUERY_UNITS {
            return query[..index].trim_end();
        }
    }
    query
}

fn words(query: &str) -> &str {
    query.trim_matches(|ch: char| ch.is_whitespace() || "\"'`“”‘’".contains(ch))
}

fn searchable(token: &str) -> bool {
    match token.chars().count() {
        0 | 1 => false,
        2 => token.chars().any(|ch| {
            matches!(ch as u32, 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff
                | 0xf900..=0xfaff | 0xac00..=0xd7af)
        }),
        _ => true,
    }
}

pub fn payload(query: &str) -> Option<Value> {
    let query = bounded(query);
    words(query)
        .split_whitespace()
        .any(searchable)
        .then(|| json!({"query": query, "limit": MATCH_LIMIT}))
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Source {
    Assistant,
    User,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hit {
    thread_id: String,
    project_id: String,
    source: Source,
    snippet: String,
    message_created_at: Option<String>,
    quality: Option<f64>,
    hits: Option<u32>,
}

impl Hit {
    fn tier(&self) -> u8 {
        match self.quality.unwrap_or(1.0) {
            q if q >= 1.25 => 2,
            q if q >= 0.8 => 1,
            _ => 0,
        }
    }

    // rankMessageMatches without picks, which the shell does not list.
    fn weight(&self, row: &ThreadRow, now_ms: i64) -> f64 {
        let source = match self.source {
            Source::User => 1.35,
            Source::Assistant => 1.0,
        };
        let count = f64::from(self.hits.unwrap_or(1));
        (1.0 + (1.0 + count).log2()) * row.usage().boost(now_ms) * source
    }
}

#[derive(Default, Clone)]
pub struct Results {
    hits: HashMap<String, Hit>,
    query: String,
}

impl std::fmt::Debug for Results {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Results")
            .field("count", &self.hits.len())
            .finish()
    }
}

impl Results {
    pub fn decode(value: &Value) -> Result<Self, String> {
        const INVALID: &str = "Invalid thread search response.";
        let matches = value["matches"].as_array().ok_or(INVALID)?;
        if matches.len() > MATCH_LIMIT {
            return Err(INVALID.into());
        }
        let mut hits = HashMap::with_capacity(matches.len());
        for value in matches {
            let hit = Hit::deserialize(value).map_err(|_| INVALID)?;
            if hit.thread_id.trim().is_empty()
                || hit.project_id.trim().is_empty()
                || hit.snippet.encode_utf16().count() > 240
            {
                return Err(INVALID.into());
            }
            if hits.insert(hit.thread_id.clone(), hit).is_some() {
                return Err(INVALID.into());
            }
        }
        Ok(Self {
            hits,
            query: String::new(),
        })
    }

    pub fn answering(mut self, query: &str) -> Self {
        self.query = query.to_lowercase();
        self
    }

    /// Refining or widening a query keeps its matches on screen until the new ones arrive.
    pub fn stands_in_for(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        !self.query.is_empty() && (query.starts_with(&self.query) || self.query.starts_with(&query))
    }

    fn hit(&self, row: &ThreadRow) -> Option<&Hit> {
        self.hits
            .get(&row.id)
            .filter(|hit| hit.project_id == row.project_id)
    }

    pub fn snippet(&self, row: &ThreadRow) -> Option<&str> {
        self.hit(row).map(|hit| hit.snippet.as_str())
    }

    #[cfg(test)]
    pub fn ranked<'a>(
        &self,
        rows: impl IntoIterator<Item = &'a ThreadRow>,
        query: &str,
        now_ms: i64,
    ) -> Vec<&'a ThreadRow> {
        let rows = rows.into_iter().map(|thread| Candidate {
            item: thread,
            thread,
            results: self,
            environment: None,
        });
        Self::rank_scoped(rows, query, now_ms)
    }

    // Rank all scopes together so a message match on one server never displaces
    // a title match on another. Only look up hits in the row's own environment.
    pub fn rank_scoped<'a, T>(
        rows: impl IntoIterator<Item = Candidate<'a, T>>,
        query: &str,
        now_ms: i64,
    ) -> Vec<T> {
        let query = Query::new(query);
        let rows: Vec<_> = rows.into_iter().collect();
        if query.is_empty() {
            return rows.into_iter().map(|row| row.item).collect();
        }
        let subjects = rows.iter().map(|row| row.thread.subject(row.environment));
        let matched = ranking::match_threads(subjects, &query, now_ms);
        let mut titles = Vec::new();
        let mut messages = Vec::new();
        for (row, matched) in rows.into_iter().zip(matched) {
            if matched.is_some() {
                titles.push((row.item, matched));
            } else if let Some(hit) = row.results.hit(row.thread) {
                messages.push((hit, hit.weight(row.thread, now_ms), row.item));
            }
        }
        messages.sort_by(|(a, aw, _), (b, bw, _)| {
            let quality = |hit: &Hit| hit.quality.unwrap_or(1.0);
            b.tier()
                .cmp(&a.tier())
                .then_with(|| quality(b).total_cmp(&quality(a)))
                .then_with(|| bw.total_cmp(aw))
                .then_with(|| b.message_created_at.cmp(&a.message_created_at))
        });
        let mut found = ranking::order(titles);
        found.extend(messages.into_iter().map(|(_, _, item)| item));
        found
    }
}

pub struct Candidate<'a, T> {
    pub item: T,
    pub thread: &'a ThreadRow,
    pub results: &'a Results,
    /// Only set when several environments are connected.
    pub environment: Option<&'a str>,
}

/// Late results keep the rows already on screen in place and join below them.
pub fn hold_order<T, K: PartialEq + Eq + std::hash::Hash>(
    items: Vec<T>,
    shown: &[K],
    key: impl Fn(&T) -> K,
) -> Vec<T> {
    let places: HashMap<_, _> = shown
        .iter()
        .enumerate()
        .map(|(at, key)| (key, at))
        .collect();
    let mut items: Vec<_> = items
        .into_iter()
        .map(|item| (places.get(&key(&item)).copied().unwrap_or(usize::MAX), item))
        .collect();
    items.sort_by_key(|(at, _)| *at);
    items.into_iter().map(|(_, item)| item).collect()
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(from = "Vec<String>")]
pub struct History(Vec<String>);

impl From<Vec<String>> for History {
    fn from(saved: Vec<String>) -> Self {
        let mut history = Self::default();
        for query in saved.iter().rev() {
            history.remember(query);
        }
        history
    }
}

impl History {
    pub fn remember(&mut self, query: &str) {
        let query = bounded(query);
        if !query.is_empty() {
            self.0.retain(|previous| previous != query);
            self.0.insert(0, query.to_owned());
            self.0.truncate(10);
        }
    }

    pub fn entries(&self) -> &[String] {
        &self.0
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell_model::Shell;

    #[test]
    fn search_payload_respects_the_index_and_wire_limits() {
        assert!(payload("  \"an ox\" ").is_none());
        assert_eq!(payload("  東京  ").unwrap()["query"], "東京");
        let query = "a".repeat(199);
        let payload = payload(&format!("{query}🙂")).unwrap();
        let (_, frame) = crate::rpc::Session::new()
            .request::<SearchThreads>(&payload)
            .unwrap();
        let frame: Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(frame["tag"], "orchestration.searchThreads");
        assert_eq!(frame["payload"], json!({"query":query, "limit":50}));
    }

    #[test]
    fn content_hits_rank_below_local_matches_and_stay_in_their_project() {
        let mut shell = Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{"threads":[
            {"id":"a","projectId":"p","title":"First"},
            {"id":"b","projectId":"p","title":"Second"},
            {"id":"c","projectId":"p","title":"Third"},
            {"id":"d","projectId":"p","title":"Design"},
            {"id":"e","projectId":"other","title":"Moved"}
        ]}}));
        let rows = shell.rows();
        let results = Results::decode(&json!({"matches":[
            {"threadId":"a","projectId":"p","source":"assistant","snippet":"design 1"},
            {"threadId":"b","projectId":"p","source":"user","snippet":"design 2"},
            {"threadId":"c","projectId":"p","source":"assistant","snippet":"design 3","quality":1.25},
            {"threadId":"d","projectId":"p","source":"user","snippet":"design 4"},
            {"threadId":"e","projectId":"p","source":"user","snippet":"design 5"},
            {"threadId":"gone","projectId":"p","source":"user","snippet":"design 6"}
        ]})).unwrap();
        let ranked = results.ranked(&rows, "design", 0);
        assert_eq!(
            ranked.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["d", "c", "b", "a"]
        );
        assert_eq!(results.snippet(ranked[1]), Some("design 3"));
        assert_eq!(
            results.snippet(rows.iter().find(|row| row.id == "e").unwrap()),
            None
        );
    }

    #[test]
    fn recent_queries_are_bounded_unique_and_clearable() {
        let mut history = History::default();
        for n in 0..11 {
            history.remember(&format!("query {n}"));
        }
        history.remember("  query 1 ");
        history.remember(" ");
        assert_eq!(history.entries().len(), 10);
        assert_eq!(history.entries()[0], "query 1");
        assert_eq!(history.entries()[9], "query 2");
        let saved = serde_json::to_string(&history).unwrap();
        let restored: History = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.entries(), history.entries());
        history.clear();
        assert!(history.entries().is_empty());
    }

    #[test]
    fn late_results_join_below_rows_already_on_screen() {
        let held = hold_order(vec!["late", "a", "b", "later"], &["b", "gone", "a"], |id| {
            *id
        });
        assert_eq!(held, ["b", "a", "late", "later"]);
    }
}
