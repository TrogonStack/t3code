use crate::rpc::Method;
use crate::shell_model::ThreadRow;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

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
    // rankMessageMatches with picks disabled and the activity data in the mobile shell.
    fn weight(&self, row: &ThreadRow, now_ms: i64) -> f64 {
        let recency = row.updated_ms.map_or(0.0, |then| {
            let age = now_ms.saturating_sub(then).max(0);
            (-(age as f64) / HALF_LIFE_MS).exp2()
        });
        let usage = 1.0 + recency + if row.pinned { 0.15 } else { 0.0 };
        let source = match self.source {
            Source::User => 1.35,
            Source::Assistant => 1.0,
        };
        let count = f64::from(self.hits.unwrap_or(1));
        (1.0 + (1.0 + count).log2()) * usage * source
    }
}

#[derive(Default, Clone)]
pub struct Results {
    hits: HashMap<String, Hit>,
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
        Ok(Self { hits })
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
        Self::rank_scoped(rows.into_iter().map(|row| (row, row, self)), query, now_ms)
    }

    // Rank all scopes together so a message match on one server never displaces
    // a title match on another. Only look up hits in the row's own environment.
    pub fn rank_scoped<'a, T>(
        rows: impl IntoIterator<Item = (T, &'a ThreadRow, &'a Results)>,
        query: &str,
        now_ms: i64,
    ) -> Vec<T> {
        let query = words(bounded(query)).to_lowercase();
        if query.is_empty() {
            return rows.into_iter().map(|(item, _, _)| item).collect();
        }
        let mut titles = Vec::new();
        let mut messages = Vec::new();
        for (item, row, results) in rows {
            let title = row.title.to_lowercase();
            let rank = if title == query {
                0
            } else if title.starts_with(&query) {
                1
            } else if title.contains(&query) {
                2
            } else if row.project.to_lowercase().contains(&query) {
                3
            } else {
                if let Some(hit) = results.hit(row) {
                    messages.push((hit, hit.weight(row, now_ms), item));
                }
                continue;
            };
            titles.push((rank, item));
        }
        titles.sort_by_key(|(rank, _)| *rank);
        messages.sort_by(|(a, aw, _), (b, bw, _)| {
            b.quality
                .unwrap_or(1.0)
                .total_cmp(&a.quality.unwrap_or(1.0))
                .then_with(|| bw.total_cmp(aw))
                .then_with(|| b.message_created_at.cmp(&a.message_created_at))
        });
        titles
            .into_iter()
            .map(|(_, row)| row)
            .chain(messages.into_iter().map(|(_, _, row)| row))
            .collect()
    }
}

#[derive(Default)]
pub struct History(Vec<String>);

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
        history.clear();
        assert!(history.entries().is_empty());
    }
}
