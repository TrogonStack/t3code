//! The sidebar's Thread groups read model, mirroring the group rules in
//! `packages/client-runtime/src/state/threadList.ts` and `threadGroups.ts`.

use crate::status::{Section, ThreadGroup, ThreadRow};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

fn key(section: Section, group: &ThreadGroup) -> (u8, &str) {
    (section as u8, &group.id)
}

/// Pinned and Active share a collapse key. Parked shelves keep their own.
pub fn collapse_key(section: Section, group: &str) -> String {
    match section {
        Section::Pinned | Section::Active => group.to_owned(),
        Section::Working => format!("group:working:{group}"),
        Section::Snoozed => format!("group:snoozed:{group}"),
        Section::Settled => format!("group:settled:{group}"),
    }
}

/// Applies a machine's Thread groups switch without discarding the stored group. With the
/// switch off, `items` reads the same rows as ungrouped, like the web's
/// `threadGroupsEnabledAtom`, while the stored group stays available for the next sync.
///
/// On, a grouped thread never waits in Working. A pinned member brings the rest of its group
/// into Pinned, except snoozed and settled members, which stay in their own shelves.
pub fn for_display(rows: &[ThreadRow], enabled: bool) -> Cow<'_, [ThreadRow]> {
    if !enabled {
        return Cow::Borrowed(rows);
    }
    let pinned: HashSet<&str> = rows
        .iter()
        .filter(|row| row.section == Section::Pinned)
        .filter_map(|row| row.group.as_ref().map(|group| group.id.as_str()))
        .collect();
    let section = |row: &ThreadRow| {
        let Some(group) = row.group.as_ref() else {
            return row.section;
        };
        match row.section {
            Section::Snoozed | Section::Settled => row.section,
            _ if pinned.contains(group.id.as_str()) => Section::Pinned,
            Section::Working => Section::Active,
            _ => row.section,
        }
    };
    if rows.iter().all(|row| row.section == section(row)) {
        return Cow::Borrowed(rows);
    }
    let mut result = rows.to_vec();
    for row in &mut result {
        row.section = section(row);
    }
    Cow::Owned(result)
}

/// `adjacentGroupMembers`: each block takes its first member's position in the normal order.
pub fn adjacent(rows: &[ThreadRow], indices: &[usize], enabled: bool) -> Vec<usize> {
    if !enabled {
        return indices.to_vec();
    }
    let mut members: HashMap<(u8, &str), Vec<usize>> = HashMap::new();
    for &index in indices {
        let row = &rows[index];
        if let Some(group) = row.group.as_ref() {
            members
                .entry(key(row.section, group))
                .or_default()
                .push(index);
        }
    }
    let mut emitted = HashSet::new();
    let mut result = Vec::with_capacity(indices.len());
    for &index in indices {
        let row = &rows[index];
        let Some(group) = row.group.as_ref() else {
            result.push(index);
            continue;
        };
        let group_key = key(row.section, group);
        if emitted.insert(group_key) {
            result.extend(members.get(&group_key).into_iter().flatten().copied());
        }
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Group {
        group: ThreadGroup,
        section: Section,
        count: usize,
        partial: bool,
    },
    Thread(usize),
}

/// The rows and group headings for one visible list. Settled passes the full section as `all`
/// so a page can say `10+` when older members are below Show more.
pub fn items(
    rows: &[ThreadRow],
    indices: &[usize],
    all: Option<&[usize]>,
    enabled: bool,
    collapsed: &HashSet<String>,
    selected: Option<(&str, &str)>,
) -> Vec<Item> {
    let ordered = adjacent(rows, indices, enabled);
    let all = all.unwrap_or(indices);
    let mut full_counts: HashMap<(u8, &str), usize> = HashMap::new();
    for &index in all {
        let row = &rows[index];
        if let Some(group) = enabled.then_some(row.group.as_ref()).flatten() {
            *full_counts.entry(key(row.section, group)).or_default() += 1;
        }
    }
    let mut result = Vec::new();
    let mut at = 0;
    while at < ordered.len() {
        let index = ordered[at];
        let row = &rows[index];
        let Some(group) = enabled.then_some(row.group.as_ref()).flatten() else {
            result.push(Item::Thread(index));
            at += 1;
            continue;
        };
        let group_key = key(row.section, group);
        let mut end = at + 1;
        while end < ordered.len() {
            let member = &rows[ordered[end]];
            if member.section != row.section
                || member.group.as_ref().map(|group| &group.id) != Some(&group.id)
            {
                break;
            }
            end += 1;
        }
        let count = end - at;
        result.push(Item::Group {
            group: group.clone(),
            section: row.section,
            count,
            partial: full_counts.get(&group_key).copied().unwrap_or(count) > count,
        });
        if !collapsed.contains(&collapse_key(row.section, &group.id)) {
            result.extend(ordered[at..end].iter().copied().map(Item::Thread));
        } else if let Some(open) = ordered[at..end].iter().copied().find(|&member| {
            let row = &rows[member];
            selected == Some((row.environment.as_str(), row.id.as_str()))
        }) {
            // A collapsed group still reveals the open thread, as the web does.
            result.push(Item::Thread(open));
        }
        at = end;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::{LastError, PrBadge, Section, TopStatus};

    fn group(id: &str) -> ThreadGroup {
        ThreadGroup {
            id: id.to_owned(),
            name: id.to_uppercase(),
        }
    }

    fn row(id: &str, section: Section, group: Option<ThreadGroup>) -> ThreadRow {
        ThreadRow {
            environment: String::new(),
            id: id.to_owned(),
            project_id: "project".to_owned(),
            project: "Project".to_owned(),
            title: id.to_owned(),
            group,
            branch: None,
            worktree: false,
            provider_instance: String::new(),
            top: None::<TopStatus>,
            pr: None::<PrBadge>,
            section,
            model: String::new(),
            instance_history: Vec::new(),
            pr_lines: Vec::new(),
            last_error: None::<LastError>,
            worktree_path: None,
            has_run: false,
            updated_at_ms: None,
            unread: false,
            issues: Vec::new(),
            running_subagents: 0,
        }
    }

    fn plain(id: &str, section: Section) -> ThreadRow {
        row(id, section, None)
    }

    #[test]
    fn off_hides_groups_without_changing_the_stored_rows() {
        let rows = vec![
            row("a", Section::Active, Some(group("g"))),
            plain("b", Section::Active),
        ];
        let shown = for_display(&rows, false);
        assert_eq!(shown[0].group, rows[0].group);
        assert!(shown[1].group.is_none());
        assert!(rows[0].group.is_some(), "the caller's rows stay untouched");
        let indices: Vec<usize> = (0..rows.len()).collect();
        assert!(
            items(&rows, &indices, None, false, &HashSet::new(), None)
                .iter()
                .all(|item| matches!(item, Item::Thread(_)))
        );
    }

    #[test]
    fn grouped_work_stays_in_active_and_a_pinned_member_brings_its_group() {
        let rows = vec![
            plain("pinned", Section::Pinned),
            row("g-pinned", Section::Pinned, Some(group("g"))),
            plain("active", Section::Active),
            row("g-active", Section::Active, Some(group("g"))),
            row("g-working", Section::Working, Some(group("g"))),
            row("g-snoozed", Section::Snoozed, Some(group("g"))),
        ];
        let shown = for_display(&rows, true);
        let section = |id: &str| shown.iter().find(|row| row.id == id).unwrap().section;
        assert_eq!(section("g-working"), Section::Pinned);
        assert_eq!(section("g-active"), Section::Pinned);
        assert_eq!(section("g-snoozed"), Section::Snoozed);
        assert_eq!(section("active"), Section::Active);
    }

    #[test]
    fn group_blocks_take_their_first_members_position() {
        let rows = vec![
            plain("a", Section::Active),
            row("g1", Section::Active, Some(group("g"))),
            plain("b", Section::Active),
            row("g2", Section::Active, Some(group("g"))),
            row("h1", Section::Active, Some(group("h"))),
        ];
        let indices: Vec<usize> = (0..rows.len()).collect();
        let ordered = adjacent(&rows, &indices, true);
        let ids: Vec<_> = ordered
            .iter()
            .map(|&index| rows[index].id.as_str())
            .collect();
        assert_eq!(ids, ["a", "g1", "g2", "b", "h1"]);
    }

    #[test]
    fn items_add_one_heading_per_group_and_reveal_the_open_thread_when_collapsed() {
        let rows = vec![
            plain("a", Section::Active),
            row("g1", Section::Active, Some(group("g"))),
            row("g2", Section::Active, Some(group("g"))),
            plain("b", Section::Active),
        ];
        let indices: Vec<usize> = (0..rows.len()).collect();
        let expanded = items(&rows, &indices, None, true, &HashSet::new(), None);
        assert_eq!(
            expanded,
            vec![
                Item::Thread(0),
                Item::Group {
                    group: group("g"),
                    section: Section::Active,
                    count: 2,
                    partial: false,
                },
                Item::Thread(1),
                Item::Thread(2),
                Item::Thread(3),
            ]
        );

        let collapsed = items(
            &rows,
            &indices,
            None,
            true,
            &HashSet::from([collapse_key(Section::Active, "g")]),
            Some(("", "g2")),
        );
        assert_eq!(
            collapsed,
            vec![
                Item::Thread(0),
                Item::Group {
                    group: group("g"),
                    section: Section::Active,
                    count: 2,
                    partial: false,
                },
                Item::Thread(2),
                Item::Thread(3),
            ]
        );
    }

    #[test]
    fn a_settled_page_marks_the_groups_with_more_members_below() {
        let rows = vec![
            row("s1", Section::Settled, Some(group("g"))),
            row("s2", Section::Settled, Some(group("g"))),
            plain("s3", Section::Settled),
        ];
        let all: Vec<usize> = (0..rows.len()).collect();
        let shown = items(&rows, &[0, 2], Some(&all), true, &HashSet::new(), None);
        assert_eq!(
            shown[0],
            Item::Group {
                group: group("g"),
                section: Section::Settled,
                count: 1,
                partial: true,
            }
        );
    }
}
