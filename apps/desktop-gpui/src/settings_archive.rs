use crate::projects::ProjectIcon;
use crate::settings::{SearchItem, Section};
use crate::settings_labs::{Environment, Scope, ScopeData};
use crate::settings_scheduled_tasks::{ProjectsByEnvironment, environments_in_scope};
use crate::status::ThreadGroup;
use crate::wire::generated::{
    LineageRelationshipToParent, OrchestrationGetArchivedShellSnapshotSuccess, ThreadsEntry2,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const TOKEN_BASE: u64 = 1 << 60;

pub const ITEMS: &[SearchItem] = &[SearchItem {
    id: "archive",
    title: "Archived threads",
    section: Section::Archived,
    terms: "restore reopen deleted history projects",
    desktop_only: false,
}];

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub environment: String,
    pub thread_id: String,
}

impl Target {
    fn new(environment: &str, thread_id: &str) -> Self {
        Self {
            environment: environment.to_owned(),
            thread_id: thread_id.to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    SnapshotChanged,
    Activated(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Thread {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub group: Option<ThreadGroup>,
    pub archived_at: Option<String>,
    pub created_at: String,
    pub tags: Vec<String>,
    pub parent_thread_id: Option<String>,
    pub relationship_to_parent: Option<LineageRelationshipToParent>,
    pub side_chat: bool,
    pub workflow_step: bool,
    pub delegated_from: Option<Target>,
}

impl Thread {
    pub fn archived_at(&self) -> &str {
        self.archived_at.as_deref().unwrap_or(&self.created_at)
    }

    fn visibility_parent(
        &self,
        environment: &str,
        primary_server_id: Option<&str>,
    ) -> Option<Target> {
        let listed = self.relationship_to_parent != Some(LineageRelationshipToParent::Subagent)
            && !self.side_chat
            && !self.workflow_step;
        if !listed {
            if let Some(parent) = &self.parent_thread_id {
                return Some(Target::new(environment, parent));
            }
        }
        self.delegated_from.as_ref().map(|parent| {
            if primary_server_id == Some(parent.environment.as_str()) {
                Target::new("primary", &parent.thread_id)
            } else {
                parent.clone()
            }
        })
    }
}

impl From<&ThreadsEntry2> for Thread {
    fn from(thread: &ThreadsEntry2) -> Self {
        Self {
            id: thread.id.clone(),
            project_id: thread.project_id.clone(),
            title: thread.title.clone(),
            group: thread.group.as_ref().map(|group| ThreadGroup {
                id: group.id.clone(),
                name: group.name.clone(),
            }),
            archived_at: thread.archived_at.clone(),
            created_at: thread.created_at.clone(),
            tags: thread.tags.clone().unwrap_or_default(),
            parent_thread_id: thread.lineage.parent_thread_id.clone(),
            relationship_to_parent: thread.lineage.relationship_to_parent,
            side_chat: thread.lineage.side_chat.unwrap_or(false),
            workflow_step: thread.lineage.workflow_step.unwrap_or(false),
            delegated_from: thread.delegated_from.as_ref().map(|parent| Target {
                environment: parent.environment_id.clone(),
                thread_id: parent.thread_id.clone(),
            }),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvironmentVisibility {
    /// Tags this environment hides, or `None` while its filter is off or unknown.
    pub hidden_tags: Option<Vec<String>>,
    pub live_threads: Arc<[Thread]>,
    pub primary_server_id: Option<String>,
}

#[derive(Clone)]
struct Project {
    id: String,
    title: String,
    icon: ProjectIcon,
}

#[derive(Clone)]
pub struct Snapshot {
    projects: Vec<Project>,
    threads: Vec<Thread>,
}

impl From<OrchestrationGetArchivedShellSnapshotSuccess> for Snapshot {
    fn from(snapshot: OrchestrationGetArchivedShellSnapshotSuccess) -> Self {
        Self {
            projects: snapshot
                .projects
                .0
                .into_iter()
                .map(|project| Project {
                    icon: ProjectIcon::of(&project),
                    id: project.id,
                    title: project.title,
                })
                .collect(),
            threads: snapshot
                .threads
                .0
                .into_iter()
                .map(|thread| Thread::from(&thread))
                .collect(),
        }
    }
}

impl Snapshot {
    pub fn contains(&self, thread_id: &str) -> bool {
        self.threads.iter().any(|thread| thread.id == thread_id)
    }

    pub fn remove(&mut self, thread_id: &str) {
        self.threads.retain(|thread| thread.id != thread_id);
    }
}

struct VisibilityInput<'a> {
    environment: &'a str,
    threads: &'a [Thread],
    hidden_tags: Option<&'a [String]>,
}

fn is_hidden(
    key: &Target,
    threads: &HashMap<Target, (&Thread, Option<&[String]>)>,
    memo: &mut HashMap<Target, bool>,
    already_hidden: &HashSet<Target>,
    loaded_elsewhere: &HashSet<Target>,
    primary_server_id: Option<&str>,
) -> bool {
    if let Some(hidden) = memo.get(key) {
        return *hidden;
    }
    if already_hidden.contains(key) {
        memo.insert(key.clone(), true);
        return true;
    }
    let Some((thread, hidden_tags)) = threads.get(key) else {
        return false;
    };
    let hidden = match thread.visibility_parent(&key.environment, primary_server_id) {
        Some(parent) if threads.contains_key(&parent) || already_hidden.contains(&parent) => {
            // Seed before following so a malformed cycle ends visible.
            memo.insert(key.clone(), false);
            is_hidden(
                &parent,
                threads,
                memo,
                already_hidden,
                loaded_elsewhere,
                primary_server_id,
            )
        }
        Some(parent) => !loaded_elsewhere.contains(&parent),
        None => hidden_tags.is_some_and(|hidden_tags| {
            hidden_tags
                .iter()
                .any(|tag| thread.tags.iter().any(|thread_tag| thread_tag == tag))
        }),
    };
    memo.insert(key.clone(), hidden);
    hidden
}

fn hidden_thread_keys<'a>(
    inputs: impl IntoIterator<Item = VisibilityInput<'a>>,
    already_hidden: &HashSet<Target>,
    loaded_elsewhere: &HashSet<Target>,
    primary_server_id: Option<&str>,
) -> HashSet<Target> {
    let mut threads = HashMap::new();
    for input in inputs {
        for thread in input.threads {
            threads.insert(
                Target::new(input.environment, &thread.id),
                (thread, input.hidden_tags),
            );
        }
    }
    let mut memo = HashMap::new();
    for key in threads.keys() {
        is_hidden(
            key,
            &threads,
            &mut memo,
            already_hidden,
            loaded_elsewhere,
            primary_server_id,
        );
    }
    memo.into_iter()
        .filter(|(_, hidden)| *hidden)
        .map(|(key, _)| key)
        .collect()
}

pub fn visible_snapshots<'a>(
    snapshots: Vec<(&'a Environment, &'a Snapshot)>,
    visibility: &HashMap<String, EnvironmentVisibility>,
    known_environments: &[Environment],
) -> Vec<(&'a Environment, Snapshot)> {
    let hiding_anywhere = known_environments.iter().any(|environment| {
        visibility
            .get(&environment.id)
            .and_then(|visibility| visibility.hidden_tags.as_ref())
            .is_some_and(|tags| !tags.is_empty())
    });
    if !hiding_anywhere {
        return snapshots
            .into_iter()
            .map(|(environment, snapshot)| (environment, snapshot.clone()))
            .collect();
    }
    let primary_server_id = visibility
        .get("primary")
        .and_then(|visibility| visibility.primary_server_id.as_deref());
    let live_inputs = known_environments.iter().map(|environment| {
        let visibility = visibility.get(&environment.id);
        VisibilityInput {
            environment: &environment.id,
            threads: visibility.map_or(&[][..], |visibility| &visibility.live_threads),
            hidden_tags: visibility.and_then(|visibility| visibility.hidden_tags.as_deref()),
        }
    });
    let live_hidden = hidden_thread_keys(
        live_inputs,
        &HashSet::new(),
        &HashSet::new(),
        primary_server_id,
    );
    let loaded_elsewhere: HashSet<Target> = known_environments
        .iter()
        .flat_map(|environment| {
            visibility
                .get(&environment.id)
                .into_iter()
                .flat_map(|visibility| visibility.live_threads.iter())
                .map(|thread| Target::new(&environment.id, &thread.id))
        })
        .collect();
    let archive_inputs = snapshots
        .iter()
        .map(|(environment, snapshot)| VisibilityInput {
            environment: &environment.id,
            threads: &snapshot.threads,
            hidden_tags: visibility
                .get(&environment.id)
                .and_then(|visibility| visibility.hidden_tags.as_deref()),
        });
    let hidden = hidden_thread_keys(
        archive_inputs,
        &live_hidden,
        &loaded_elsewhere,
        primary_server_id,
    );
    snapshots
        .into_iter()
        .map(|(environment, snapshot)| {
            let threads = snapshot
                .threads
                .iter()
                .filter(|thread| !hidden.contains(&Target::new(&environment.id, &thread.id)))
                .cloned()
                .collect();
            (
                environment,
                Snapshot {
                    projects: snapshot.projects.clone(),
                    threads,
                },
            )
        })
        .collect()
}

/// The archive row prefix. Unlike the scope picker, the web archive wraps the secondary
/// identity in parentheses.
pub fn environment_label(environment: &Environment, all: &[Environment]) -> String {
    let secondary = crate::settings_labs::environment_secondary(environment, all);
    if secondary.is_empty() {
        environment.label.clone()
    } else {
        format!("{} ({secondary})", environment.label)
    }
}

pub struct Entry {
    pub target: Target,
    pub environment_label: String,
    pub thread: Thread,
}

pub struct Group {
    pub title: String,
    pub icon: ProjectIcon,
    pub entries: Vec<Entry>,
}

#[derive(PartialEq, Eq, Hash)]
enum GroupKey<'a> {
    Logical(&'a str),
    Physical(&'a str, &'a str),
}

pub fn connected_environments<'a>(scope: &Scope, data: &'a ScopeData) -> Vec<&'a Environment> {
    environments_in_scope(scope, data)
        .into_iter()
        .filter(|environment| environment.connected)
        .collect()
}

pub fn groups<'a>(
    snapshots: impl IntoIterator<Item = (&'a Environment, &'a Snapshot)>,
    selected_project: Option<&str>,
    project_ids: &ProjectsByEnvironment,
    scope: &ScopeData,
) -> (Vec<Group>, bool) {
    let mut matches = Vec::new();
    let mut environment_count = 0;
    for (environment, snapshot) in snapshots {
        let by_id: HashMap<&str, &str> = project_ids
            .get(&environment.id)
            .into_iter()
            .flatten()
            .flat_map(|(key, ids)| ids.iter().map(|id| (id.as_str(), key.as_str())))
            .collect();
        let mut archived: HashMap<&str, Vec<&Thread>> = HashMap::new();
        for thread in &snapshot.threads {
            archived.entry(&thread.project_id).or_default().push(thread);
        }
        let previous_count = matches.len();
        for project in &snapshot.projects {
            let logical = by_id.get(project.id.as_str()).copied();
            if selected_project.is_some_and(|selected| logical != Some(selected)) {
                continue;
            }
            if let Some(threads) = archived.remove(project.id.as_str()) {
                matches.push((environment, project, logical, threads));
            }
        }
        environment_count += usize::from(matches.len() > previous_count);
    }

    let multiple = environment_count > 1;
    let mut groups: Vec<Group> = Vec::new();
    let mut indexed = HashMap::new();
    for (environment, project, logical, threads) in matches {
        let logical = logical.filter(|_| multiple);
        let key = logical.map_or(
            GroupKey::Physical(&environment.id, &project.id),
            GroupKey::Logical,
        );
        let index = *indexed.entry(key).or_insert_with(|| {
            let title = logical
                .and_then(|key| scope.projects.iter().find(|group| group.key == key))
                .map_or(&project.title, |group| &group.name);
            groups.push(Group {
                title: title.clone(),
                icon: project.icon.clone(),
                entries: Vec::new(),
            });
            groups.len() - 1
        });
        groups[index]
            .entries
            .extend(threads.into_iter().map(|thread| Entry {
                target: Target {
                    environment: environment.id.clone(),
                    thread_id: thread.id.clone(),
                },
                environment_label: environment_label(environment, &scope.environments),
                thread: thread.clone(),
            }));
    }
    for group in &mut groups {
        group.entries.sort_by(|left, right| {
            right
                .thread
                .archived_at()
                .cmp(left.thread.archived_at())
                .then_with(|| right.thread.id.cmp(&left.thread.id))
        });
    }
    (groups, multiple)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::MachineKind;

    #[test]
    fn groups_keep_colliding_thread_ids_scoped_to_their_environments() {
        let environment = |id: &str| Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: false,
            permission: Default::default(),
        };
        let snapshot = |date: &str| Snapshot {
            projects: vec![Project {
                id: "p".to_owned(),
                title: "Project".to_owned(),
                icon: ProjectIcon::for_title("Project"),
            }],
            threads: vec![Thread {
                id: "t".to_owned(),
                project_id: "p".to_owned(),
                title: "Thread".to_owned(),
                archived_at: Some(date.to_owned()),
                created_at: "2026-01-01T00:00:00Z".to_owned(),
                ..Thread::default()
            }],
        };
        let (desktop, remote) = (environment("desktop"), environment("remote"));
        let a = snapshot("2026-03-01T00:00:00Z");
        let b = snapshot("2026-04-01T00:00:00Z");
        let inputs = [(&desktop, &a), (&remote, &b)];
        let project_ids = ProjectsByEnvironment::from([
            (
                desktop.id.clone(),
                HashMap::from([("repo".to_owned(), vec!["p".to_owned()])]),
            ),
            (
                remote.id.clone(),
                HashMap::from([("repo".to_owned(), vec!["p".to_owned()])]),
            ),
        ]);
        let (groups, multiple) = groups(inputs, Some("repo"), &project_ids, &ScopeData::default());
        assert!(multiple);
        assert_eq!(groups.len(), 1);
        let targets: Vec<_> = groups[0]
            .entries
            .iter()
            .map(|entry| &entry.target)
            .collect();
        assert_eq!(targets.len(), 2);
        assert_eq!(
            (&*targets[0].environment, &*targets[0].thread_id),
            ("remote", "t")
        );
        assert_eq!(
            (&*targets[1].environment, &*targets[1].thread_id),
            ("desktop", "t")
        );
    }

    fn thread(id: &str, tags: &[&str]) -> Thread {
        Thread {
            id: id.to_owned(),
            project_id: "p".to_owned(),
            title: id.to_owned(),
            created_at: "2026-01-01T00:00:00Z".to_owned(),
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            ..Thread::default()
        }
    }

    fn environment(id: &str, label: &str, display_url: &str) -> Environment {
        Environment {
            id: id.to_owned(),
            label: label.to_owned(),
            address: crate::settings_labs::environment_address(display_url, id),
            display_url: display_url.to_owned(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: false,
            permission: Default::default(),
        }
    }

    #[test]
    fn archive_environment_labels_match_the_web_disambiguation() {
        let primary = environment("primary", "Studio", "https://same.example:443");
        let mut same_url = environment("linked", "Studio", "https://same.example:443");
        assert_eq!(
            environment_label(&primary, &[primary.clone(), same_url.clone()]),
            "Studio (primary)"
        );
        same_url.display_url = "https://other.example:443".to_owned();
        same_url.address = "same.example".to_owned();
        assert_eq!(
            environment_label(&same_url, &[primary.clone(), same_url.clone()]),
            "Studio (https://other.example:443)"
        );
        same_url.address = "other.example".to_owned();
        assert_eq!(
            environment_label(&same_url, &[primary, same_url.clone()]),
            "Studio (other.example)"
        );
    }

    #[test]
    fn hidden_tags_follow_subagents_and_delegated_tasks_but_not_forks() {
        let parent = thread("parent", &["private"]);
        let subagent = Thread {
            parent_thread_id: Some("parent".to_owned()),
            relationship_to_parent: Some(LineageRelationshipToParent::Subagent),
            ..thread("subagent", &[])
        };
        let fork = Thread {
            parent_thread_id: Some("parent".to_owned()),
            relationship_to_parent: Some(LineageRelationshipToParent::Fork),
            ..thread("fork", &[])
        };
        let delegated = Thread {
            delegated_from: Some(Target::new("primary", "parent")),
            ..thread("delegated", &[])
        };
        let visibility = HashMap::from([
            (
                "primary".to_owned(),
                EnvironmentVisibility {
                    hidden_tags: Some(vec!["private".to_owned()]),
                    live_threads: vec![parent.clone(), subagent.clone(), fork.clone()].into(),
                    primary_server_id: None,
                },
            ),
            (
                "linked".to_owned(),
                EnvironmentVisibility {
                    hidden_tags: None,
                    live_threads: vec![delegated.clone()].into(),
                    primary_server_id: None,
                },
            ),
        ]);
        let hidden = hidden_thread_keys(
            visibility
                .iter()
                .map(|(environment, visibility)| VisibilityInput {
                    environment,
                    threads: &visibility.live_threads,
                    hidden_tags: visibility.hidden_tags.as_deref(),
                }),
            &HashSet::new(),
            &HashSet::new(),
            None,
        );
        assert!(hidden.contains(&Target::new("primary", "parent")));
        assert!(hidden.contains(&Target::new("primary", "subagent")));
        assert!(hidden.contains(&Target::new("linked", "delegated")));
        assert!(!hidden.contains(&Target::new("primary", "fork")));
    }

    #[test]
    fn archived_children_follow_loaded_live_parents_and_hide_unloaded_ones() {
        let visible_parent = thread("visible", &[]);
        let hidden_parent = thread("hidden", &["private"]);
        let archived_visible = Thread {
            delegated_from: Some(Target::new("attached-server-id", "visible")),
            ..thread("archived-visible", &[])
        };
        let archived_hidden = Thread {
            delegated_from: Some(Target::new("attached-server-id", "hidden")),
            ..thread("archived-hidden", &[])
        };
        let archived_orphan = Thread {
            delegated_from: Some(Target::new("attached-server-id", "not-loaded")),
            ..thread("archived-orphan", &[])
        };
        let visibility = HashMap::from([(
            "primary".to_owned(),
            EnvironmentVisibility {
                hidden_tags: Some(vec!["private".to_owned()]),
                live_threads: vec![visible_parent, hidden_parent].into(),
                primary_server_id: Some("attached-server-id".to_owned()),
            },
        )]);
        let snapshot = Snapshot {
            projects: Vec::new(),
            threads: vec![archived_visible, archived_hidden, archived_orphan],
        };
        let environment = environment("primary", "Primary", "");
        let visible = visible_snapshots(
            vec![(&environment, &snapshot)],
            &visibility,
            std::slice::from_ref(&environment),
        );
        let ids: Vec<_> = visible[0]
            .1
            .threads
            .iter()
            .map(|thread| thread.id.as_str())
            .collect();
        assert_eq!(ids, vec!["archived-visible"]);
    }
}
