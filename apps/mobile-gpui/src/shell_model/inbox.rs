//! Cross-environment shelf order. A metadata edit changes neither a pin's
//! position nor the creation anchor of an unarranged active thread.
use super::{ThreadRow, state::Ask};
use crate::net::Owner;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Section {
    Pinned,
    Active,
    Working,
    Snoozed,
    Settled,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Placement {
    pub environment: Option<Arc<str>>,
    pub parent_request: Option<Ask>,
    pub parent_work: bool,
    pub delegated: Option<(String, String)>,
    pub departed: Option<(String, String)>,
    pub group: Option<String>,
    pub group_origin_ms: Option<i64>,
    pub pin_order: Option<String>,
    pub active_order: Option<String>,
    pub ordered_at: Option<i64>,
    pub created_ms: Option<i64>,
    pub unsettled_ms: Option<i64>,
    pub requested_ms: Option<i64>,
    pub sent_ms: Option<i64>,
    pub snoozed_at: Option<i64>,
    pub early_wake: Option<i64>,
    pub settled: bool,
    pub working: bool,
    pub actionable: bool,
    pub failure_ms: Option<i64>,
    pub returned_ms: Option<i64>,
}

impl ThreadRow {
    pub fn mark_visited(&mut self, now_ms: i64) {
        self.last_visited_ms = self.last_visited_ms.max(Some(now_ms));
        let edge = match self.state {
            Some("Done") => self.completed_ms,
            Some("Failed") => self.placement.failure_ms,
            _ => None,
        };
        if edge.is_some_and(|t| t <= now_ms) {
            self.state = None;
        }
    }

    pub fn woke_ms(&self, now_ms: i64) -> Option<i64> {
        let due = self.snoozed_until_ms?;
        if !self.tracks_visits || self.placement.settled {
            return None;
        }
        self.placement
            .early_wake
            .or_else(|| (due <= now_ms).then_some(due))
    }

    pub fn shows_woke(&self, now_ms: i64) -> bool {
        self.woke_ms(now_ms) > self.last_visited_ms
    }

    pub(crate) fn snoozed(&self, now_ms: i64) -> bool {
        self.placement.early_wake.is_none() && self.snoozed_until_ms.is_some_and(|t| t > now_ms)
    }

    // A continuation can start immediately after its predecessor completes.
    // Hold only the placement during that gap, never the run status or a new request.
    pub fn observe(&mut self, previous: &Self, now_ms: i64) {
        let old = &previous.placement;
        // The shell replaces the previous run on the next start. Preserve
        // the return that placed the group while we still have its timestamp.
        if old.group.is_some() && old.group == self.placement.group {
            self.placement.group_origin_ms = old.group_origin_ms.or_else(|| {
                Some(
                    old.requested_ms
                        .max(previous.completed_ms)
                        .unwrap_or_default(),
                )
            });
        }
        let p = &self.placement;
        if p.ordered_at == old.ordered_at {
            let moved = p.active_order != old.active_order
                || self.pinned != previous.pinned
                || p.settled != old.settled
                || self.settled_ms != previous.settled_ms
                || self.snoozed_until_ms != previous.snoozed_until_ms
                || p.snoozed_at != old.snoozed_at;
            let was_working = old.working || previous.working_until_ms.is_some_and(|t| t > now_ms);
            let mut returned = old.returned_ms;
            if was_working && !p.working {
                let ended = self
                    .completed_ms
                    .filter(|_| self.completed_ms != previous.completed_ms);
                if !p.actionable
                    && !self.pinned
                    && !p.settled
                    && !moved
                    && !self.snoozed(now_ms)
                    && ended.is_none_or(|t| t > now_ms - 60_000)
                {
                    self.working_until_ms = previous.working_until_ms.or(Some(now_ms + 2_000));
                }
                if previous.working_until_ms.is_none() || ended.is_some() {
                    returned = ended.or(self.working_until_ms).or(Some(now_ms));
                }
            }
            self.placement.returned_ms = returned;
        }
    }

    fn created(&self) -> i64 {
        self.placement
            .created_ms
            .or(self.updated_ms)
            .unwrap_or_default()
    }

    fn section(&self, now: i64, working: bool) -> Section {
        if self.snoozed(now) {
            Section::Snoozed
        } else if self.placement.settled {
            Section::Settled
        } else if self.pinned {
            Section::Pinned
        } else if working
            && self.placement.group.is_none()
            && (self.placement.working || self.working_until_ms.is_some_and(|t| t > now))
        {
            Section::Working
        } else {
            Section::Active
        }
    }
}

// Same leading tier and base-26 midpoint space as threadSort.activeOrderKeyAt.
fn implied_key(ms: i64) -> String {
    const MAX: i64 = 26_i64.pow(10) - 1;
    let mut value = MAX - ms.clamp(0, MAX);
    let mut key = *b"0aaaaaaaaaan";
    for digit in key[1..11].iter_mut().rev() {
        *digit += (value % 26) as u8;
        value /= 26;
    }
    String::from_utf8(key.to_vec()).expect("base-26 order key")
}

fn active_key(row: &ThreadRow, working: bool, formed: Option<i64>) -> Option<String> {
    let p = &row.placement;
    let mut at = row.created().max(p.unsettled_ms.unwrap_or_default());
    let mut key = p.active_order.clone();
    if working {
        let returned = p.requested_ms.max(row.completed_ms).unwrap_or_default();
        match formed {
            Some(formed) if returned > formed => {
                at = at.max(p.group_origin_ms.unwrap_or(formed).min(formed));
            }
            Some(_) => at = at.max(returned),
            None if p.group.is_none() => {
                at = at.max(returned);
                if let Some(observed) = p.returned_ms {
                    at = at.max(observed);
                    key = None;
                }
            }
            _ => {}
        }
        key = key.and_then(|k| {
            let moved = p.ordered_at.filter(|&stamp| stamp >= at)?;
            Some(k.max(implied_key(moved + 60_000)))
        });
    }
    key.or_else(|| (formed.is_some() || p.group.is_none()).then(|| implied_key(at)))
}

type Item<'a> = (Section, Owner, &'a ThreadRow);

fn identity<'a>((_, owner, row): &Item<'a>) -> (&'a str, &'a str, Owner) {
    (
        &row.id,
        row.placement.environment.as_deref().unwrap_or_default(),
        *owner,
    )
}

// A group stays at its first member's position as children join or settle.
// Members that have been arranged retain their individual order keys.
fn group_keys<'a>(
    items: &[Item<'a>],
    working: bool,
    pinned: bool,
) -> HashMap<(Owner, &'a str), (Option<String>, i64)> {
    let mut groups: HashMap<&str, Vec<Item>> = HashMap::new();
    for &item in items {
        if let Some(group) = item.2.placement.group.as_deref()
            && (!pinned || item.0 == Section::Pinned)
        {
            groups.entry(group).or_default().push(item);
        }
    }
    let mut result = HashMap::new();
    for mut group in groups.into_values() {
        group.sort_by(|a, b| (a.2.created(), identity(a)).cmp(&(b.2.created(), identity(b))));
        let formed = group.get(1).map_or(i64::MAX, |m| m.2.created());
        let created = group[0].2.created();
        let own = group
            .iter()
            .enumerate()
            .map(|(i, (_, _, row))| {
                if pinned {
                    row.placement.pin_order.clone()
                } else {
                    active_key(row, working, (i == 0).then_some(formed))
                }
            })
            .collect::<Vec<_>>();
        let mut floor = own[0]
            .as_ref()
            .and_then(|_| own.iter().flatten().min())
            .cloned();
        for (i, &(_, owner, row)) in group.iter().enumerate() {
            let key = own[i].clone().or_else(|| {
                let greatest = own
                    .iter()
                    .zip(&group)
                    .filter_map(|(key, (_, _, member))| {
                        if pinned
                            || member
                                .placement
                                .ordered_at
                                .is_none_or(|t| t < row.created())
                        {
                            key.as_ref()
                        } else {
                            None
                        }
                    })
                    .max();
                let mut key = floor.as_ref().max(greatest)?.clone();
                key.push('n');
                floor = Some(key.clone());
                Some(key)
            });
            result.insert((owner, row.id.as_str()), (key, created));
        }
    }
    result
}

type Key<'a> = (&'a str, &'a str);

// Resolve parents before applying the machine and project pickers. A change
// of scope must neither orphan a linked task nor hide its approval request.
#[derive(Default)]
pub struct Delegations<'a> {
    parents: HashSet<Key<'a>>,
    changes: HashMap<Key<'a>, ThreadRow>,
    hides_tags: bool,
}

impl<'a> Delegations<'a> {
    pub fn new(rows: impl Iterator<Item = &'a ThreadRow> + Clone, hides_tags: bool) -> Self {
        let mut result = Self {
            hides_tags,
            ..Default::default()
        };
        if !rows.clone().any(|r| r.placement.delegated.is_some()) {
            return result;
        }
        let index: HashMap<_, _> = rows
            .clone()
            .filter_map(|r| Some(((r.placement.environment.as_deref()?, r.id.as_str()), r)))
            .collect();
        for child in rows {
            let mut node = child;
            while let Some((env, id)) = &node.placement.delegated {
                let key = (env.as_str(), id.as_str());
                let Some(&parent) = index.get(&key) else {
                    break;
                };
                result.parents.insert(key);
                if let Some(request) = child.placement.parent_request {
                    let row = result.changes.entry(key).or_insert_with(|| parent.clone());
                    if row.state == Some("Approval")
                        || row.placement.parent_request >= Some(request)
                    {
                        break;
                    }
                    row.state = Some(if request == Ask::Approval {
                        "Approval"
                    } else {
                        "Input"
                    });
                    row.placement.parent_request = Some(request);
                    row.placement.actionable = true;
                    row.placement.working = false;
                    row.working_until_ms = None;
                    row.placement.early_wake = row.visit_ms.or(Some(0));
                    row.error = None;
                    node = parent;
                } else {
                    if child.placement.parent_work
                        && matches!(parent.state, None | Some("Done"))
                        && parent.status != "failed"
                    {
                        result.changes.entry(key).or_insert_with(|| {
                            let mut row = parent.clone();
                            row.state = Some("Working");
                            row.placement.working = true;
                            row
                        });
                    }
                    break;
                }
            }
        }
        result
    }

    pub fn listed<'b>(&'b self, row: &'b ThreadRow) -> Option<&'b ThreadRow> {
        if let Some((env, id)) = &row.placement.delegated
            && (self.hides_tags || self.parents.contains(&(env.as_str(), id.as_str())))
        {
            return None;
        }
        let key = (
            row.placement.environment.as_deref().unwrap_or_default(),
            row.id.as_str(),
        );
        Some(self.changes.get(&key).unwrap_or(row))
    }
}

pub fn partition<'a>(
    rows: impl IntoIterator<Item = (Owner, &'a ThreadRow)>,
    now_ms: i64,
    working_shelf: bool,
) -> Vec<Item<'a>> {
    let mut items: Vec<_> = rows
        .into_iter()
        .map(|(owner, row)| (row.section(now_ms, working_shelf), owner, row))
        .collect();
    if items
        .iter()
        .any(|(_, _, row)| row.placement.departed.is_some())
    {
        let ids = |items: &[Item<'a>]| {
            items
                .iter()
                .filter_map(|(_, _, r)| Some((r.placement.environment.as_deref()?, r.id.as_str())))
                .collect::<HashSet<_>>()
        };
        let listed = ids(&items);
        items.retain(|(_, _, row)| {
            row.placement
                .departed
                .as_ref()
                .is_none_or(|(e, id)| !listed.contains(&(e.as_str(), id.as_str())))
        });
    }
    let pinned_groups: HashSet<_> = items
        .iter()
        .filter(|item| item.0 == Section::Pinned)
        .filter_map(|item| item.2.placement.group.as_deref())
        .collect();
    for (section, _, row) in &mut items {
        if *section == Section::Active
            && row
                .placement
                .group
                .as_deref()
                .is_some_and(|g| pinned_groups.contains(g))
        {
            *section = Section::Pinned;
        }
    }
    let pinned = group_keys(&items, working_shelf, true);
    let active = group_keys(&items, working_shelf, false);
    let order = |&(section, owner, row): &Item<'a>| {
        let id = (owner, row.id.as_str());
        let (key, time) = match section {
            Section::Pinned => pinned
                .get(&id)
                .cloned()
                .unwrap_or_else(|| (row.placement.pin_order.clone(), row.created())),
            Section::Active => (
                active
                    .get(&id)
                    .and_then(|(key, _)| key.clone())
                    .or_else(|| active_key(row, working_shelf, None)),
                0,
            ),
            Section::Working => (
                None,
                row.created().max(row.placement.sent_ms.unwrap_or_default()),
            ),
            Section::Snoozed => (None, -row.snoozed_until_ms.unwrap_or_default()),
            Section::Settled => (None, row.settled_ms.or(row.updated_ms).unwrap_or_default()),
        };
        let keyless = section == Section::Pinned && key.is_none();
        (
            section,
            keyless,
            key,
            Reverse(time),
            keyless.then_some(row.placement.group.as_deref()),
            if keyless { row.created() } else { 0 },
            row.id.as_str(),
            row.placement.environment.as_deref(),
            owner,
        )
    };
    items.sort_by_cached_key(order);
    let mut groups: HashMap<_, Vec<_>> = HashMap::new();
    for &item in &items {
        if item.0 != Section::Settled
            && let Some(group) = item.2.placement.group.as_deref()
        {
            groups.entry((item.0, group)).or_default().push(item);
        }
    }
    if groups.is_empty() {
        return items;
    }
    let mut adjacent = Vec::with_capacity(items.len());
    for item in items {
        if item.0 != Section::Settled
            && let Some(group) = item.2.placement.group.as_deref()
        {
            if let Some(members) = groups.remove(&(item.0, group)) {
                adjacent.extend(members);
            }
        } else {
            adjacent.push(item);
        }
    }
    adjacent
}
