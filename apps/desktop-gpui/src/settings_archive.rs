use crate::projects::ProjectIcon;
use crate::settings::{SearchItem, Section};
use crate::settings_labs::{Environment, Scope, ScopeData};
use crate::settings_scheduled_tasks::{ProjectsByEnvironment, environments_in_scope};
use crate::wire::generated::OrchestrationGetArchivedShellSnapshotSuccess;
use std::collections::HashMap;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    SnapshotChanged,
    Activated(String),
}

#[derive(Clone)]
pub struct Thread {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub archived_at: Option<String>,
    pub created_at: String,
}

impl Thread {
    pub fn archived_at(&self) -> &str {
        self.archived_at.as_deref().unwrap_or(&self.created_at)
    }
}

struct Project {
    id: String,
    title: String,
    icon: ProjectIcon,
}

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
                .map(|thread| Thread {
                    id: thread.id,
                    project_id: thread.project_id,
                    title: thread.title,
                    archived_at: thread.archived_at,
                    created_at: thread.created_at,
                })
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
                environment_label: environment.label.clone(),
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
}
