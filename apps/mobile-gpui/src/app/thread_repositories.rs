//! The repositories a thread reaches below its folder, listed on the Git overview.
use super::git_overview::{Row, footnote, list_row};
use super::thread_git::Repository;
use super::*;
use crate::net::git_reads::{Data, Folder, Read, TaskFolder};
use crate::net::thread_detail::Changed;
use crate::net::thread_git::{Status, View, Watched};
use gpui::{AnyElement, Stateful};
use std::collections::HashMap;

const SHOWN: usize = 4;

#[derive(Default)]
pub(super) struct State {
    pins: HashMap<(Owner, String), Vec<Repository>>,
    show_all: bool,
    picker_open: bool,
    /// The repository a worktree is being added for.
    adding: Option<String>,
    task_folder: Option<TaskFolder>,
    folders: Option<Result<Vec<Folder>, String>>,
    asking: bool,
}

impl State {
    pub(super) fn reopened(&mut self) {
        *self = Self {
            pins: std::mem::take(&mut self.pins),
            ..Default::default()
        };
    }

    pub(super) fn folded(&mut self) {
        self.show_all = false;
        self.picker_open = false;
    }

    pub(super) fn disconnected(&mut self) {
        self.adding = None;
        self.asking = false;
    }
}

/// A path as its root and segments, or None when it has no root to compare from.
fn segments(path: &str) -> Option<(String, Vec<String>)> {
    let split = |path: &str, separator| {
        let parts = path.split(separator).filter(|part| !part.is_empty());
        parts.map(str::to_owned).collect::<Vec<_>>()
    };
    if path.starts_with('/') {
        return Some(("/".into(), split(path, '/')));
    }
    let path = path.replace('/', "\\").to_lowercase();
    if path.starts_with('\\') {
        return Some(("\\".into(), split(&path, '\\')));
    }
    let drive = path.get(..2).filter(|drive| {
        drive.ends_with(':') && drive.starts_with(|letter: char| letter.is_ascii_alphabetic())
    })?;
    Some((drive.to_owned(), split(&path[2..], '\\')))
}

fn is_inside(path: &str, root: &str) -> bool {
    let (Some((root_a, path)), Some((root_b, root))) = (segments(path), segments(root)) else {
        return false;
    };
    root_a == root_b && path.starts_with(&root)
}

fn listed(
    changed: &[Changed],
    pins: &[Repository],
    thread_cwd: Option<&str>,
    task: Option<&TaskFolder>,
    reaches: bool,
) -> Vec<Repository> {
    let touched = changed.iter().map(|changed| Repository {
        key: changed.path.clone(),
        name: changed.name.clone(),
        cwd: changed.cwd.clone(),
    });
    let mut rows: Vec<Repository> = Vec::new();
    if let Some(task) = task {
        let place = |path: &str| changed.iter().position(|changed| changed.path == path);
        let mut worktrees: Vec<_> = task.repositories.iter().collect();
        worktrees.sort_by_key(|repository| place(&repository.path).unwrap_or(usize::MAX));
        rows.extend(worktrees.into_iter().map(|repository| Repository {
            key: repository.path.clone(),
            name: repository.name.clone(),
            cwd: repository.worktree.clone(),
        }));
        rows.extend(touched.filter(|repository| is_inside(&repository.cwd, &task.root)));
    } else {
        if reaches {
            rows.extend_from_slice(pins);
        }
        rows.extend(touched);
        rows.retain(|repository| Some(repository.key.as_str()) != thread_cwd);
    }
    let mut seen = std::collections::HashSet::new();
    rows.retain(|repository| seen.insert(repository.key.clone()));
    rows
}

impl App {
    pub(super) fn task_folder(&self) -> Option<&TaskFolder> {
        self.open_thread.git.repositories.task_folder.as_ref()
    }

    fn pin_key(&self) -> Option<(Owner, String)> {
        match &self.screen {
            Screen::Thread { owner, id, .. } => Some((*owner, id.clone())),
            _ => None,
        }
    }

    fn pins(&self) -> &[Repository] {
        self.pin_key()
            .and_then(|key| self.open_thread.git.repositories.pins.get(&key))
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn pins_repository(&self, key: &str) -> bool {
        self.pins().iter().any(|pin| pin.key == key)
    }

    fn reaches_tracked(&self) -> bool {
        self.thread_detail().is_some_and(|detail| {
            let facts = &detail.facts;
            facts.tracked_folders > 0 && (facts.worktree.is_none() || self.task_folder().is_some())
        })
    }

    fn listed_repositories(&self) -> Vec<Repository> {
        let Some(detail) = self.thread_detail() else {
            return vec![];
        };
        listed(
            &detail.changed,
            self.pins(),
            self.thread_folder(),
            self.task_folder(),
            self.reaches_tracked(),
        )
    }

    /// The repositories with a row now, without the ones behind "Show more".
    pub(super) fn repository_rows(&self) -> Vec<Repository> {
        let mut rows = self.listed_repositories();
        if !self.open_thread.git.repositories.show_all {
            rows.truncate(SHOWN);
        }
        rows
    }

    fn repository_state(&self, cwd: &str) -> (String, Option<String>) {
        let watched = Watched {
            cwd: cwd.to_owned(),
            view: View::Row,
        };
        let status: &Status = match self.open_thread.git.overview.statuses.get(&watched) {
            None => return (self.local("Checking status"), None),
            Some(Err(error)) if error.is_empty() => {
                return (self.local("Git status is unavailable."), None);
            }
            Some(Err(error)) => return (error.clone(), None),
            Some(Ok(status)) => status,
        };
        if !status.repo {
            return (self.local("Not a Git repository"), None);
        }
        let branch = status
            .branch
            .clone()
            .unwrap_or_else(|| self.local("Detached HEAD"));
        let words = if status.dirty {
            self.local_count(
                "{branch} · {count} files · +{insertions} −{deletions}",
                status.changed as i64,
            )
            .replace("{insertions}", &linked_requests::grouped(status.insertions))
            .replace("{deletions}", &linked_requests::grouped(status.deletions))
        } else {
            self.local("{branch} · Clean")
        };
        let request = status.any_request.map(|number| format!("#{number}"));
        (words.replace("{branch}", &branch), request)
    }

    pub(super) fn repository_section(
        &self,
        explains_empty: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.settings.prefs.appearance.palette();
        let state = &self.open_thread.git.repositories;
        let listed = self.listed_repositories();
        let visible = self.repository_rows();
        let reaches = self.reaches_tracked();
        let reads = self.thread_env().is_some_and(|env| env.access.files_read);
        let task = self.task_folder();
        let mut rows: Vec<AnyElement> = Vec::new();
        if visible.is_empty() && explains_empty && reaches {
            let words = self.local(if task.is_some() {
                "This thread has no repository worktrees yet."
            } else {
                "Repositories appear here once this thread changes them."
            });
            rows.push(footnote(words, p).into_any_element());
        }
        for (index, repository) in visible.iter().enumerate() {
            let (description, detail) = self.repository_state(&repository.cwd);
            let row = Row {
                id: format!("git-repository-{index}"),
                icon: "folder",
                label: repository.name.clone(),
                description: Some(description),
                detail,
                ..Default::default()
            };
            let repository = repository.clone();
            let open = cx.listener(move |app, _, _, cx| {
                app.open_repository(repository.clone(), cx);
            });
            rows.push(list_row(row, p).on_click(open).into_any_element());
        }
        let hidden = listed.len() - visible.len();
        if hidden > 0 || (state.show_all && visible.len() > SHOWN) {
            let row = Row {
                id: "git-repositories-fold".into(),
                icon: if hidden > 0 {
                    "chevron.down"
                } else {
                    "chevron.up"
                },
                label: if hidden > 0 {
                    self.local_count("Show {count} more", hidden as i64)
                } else {
                    self.local("Show fewer")
                },
                ..Default::default()
            };
            let fold = cx.listener(|app, _, _, cx| {
                let state = &mut app.open_thread.git.repositories;
                state.show_all = !state.show_all;
                app.follow_git();
                cx.notify();
            });
            rows.push(list_row(row, p).on_click(fold).into_any_element());
        }
        if reaches && reads && (task.is_none() || self.git_writes()) {
            let adding = state.adding.as_ref();
            let row = Row {
                id: "git-repositories-other".into(),
                icon: "folder.badge.plus",
                label: match adding {
                    Some(name) => self
                        .local("Adding a worktree of {name}…")
                        .replace("{name}", name),
                    None => self.local("Other repositories…"),
                },
                description: (!state.picker_open && adding.is_none()).then(|| {
                    self.local(if task.is_some() {
                        "Add a worktree of a tracked repository"
                    } else {
                        "Add a tracked repository to this thread"
                    })
                }),
                disabled: adding.is_some(),
                ..Default::default()
            };
            let mut row = list_row(row, p);
            if adding.is_none() {
                row = row.on_click(cx.listener(|app, _, _, cx| app.toggle_picker(cx)));
            }
            rows.push(row.into_any_element());
            if state.picker_open {
                rows.extend(self.picker_rows(&listed, cx));
            }
        }
        rows
    }

    fn picker_rows(&self, listed: &[Repository], cx: &Context<Self>) -> Vec<AnyElement> {
        let p = self.settings.prefs.appearance.palette();
        let state = &self.open_thread.git.repositories;
        let note = |words: String| vec![footnote(words, p).into_any_element()];
        let folders = match &state.folders {
            None if state.asking => return note(self.local("Loading repositories…")),
            None => return note(self.local("Try again.")),
            Some(Err(error)) if error.is_empty() => return note(self.local("Try again.")),
            Some(Err(error)) => return note(error.clone()),
            Some(Ok(folders)) => folders,
        };
        let choices: Vec<&Folder> = folders
            .iter()
            .filter(|folder| match &state.task_folder {
                Some(task) => {
                    folder.path != task.project_root
                        && task.repositories.iter().all(|had| had.path != folder.path)
                }
                None => {
                    Some(folder.path.as_str()) != self.thread_folder()
                        && listed.iter().all(|had| had.key != folder.path)
                }
            })
            .collect();
        if choices.is_empty() {
            return note(self.local("No other repositories"));
        }
        let choices = choices.into_iter().enumerate().map(|(index, folder)| {
            let row = Row {
                id: format!("git-repository-add-{index}"),
                icon: "plus",
                label: folder.name.clone(),
                ..Default::default()
            };
            let folder = folder.clone();
            list_row(row, p)
                .on_click(cx.listener(move |app, _, _, cx| app.pick_repository(&folder, cx)))
                .into_any_element()
        });
        choices.collect()
    }

    fn open_repository(&mut self, repository: Repository, cx: &mut Context<Self>) {
        self.open_thread.git.target = Some(repository);
        self.rewind_thread_sheet();
        self.follow_git();
        cx.notify();
    }

    fn toggle_picker(&mut self, cx: &mut Context<Self>) {
        let opens = !self.open_thread.git.repositories.picker_open;
        self.open_thread.git.repositories.picker_open = opens;
        let project = self
            .thread_detail()
            .map(|detail| detail.facts.project.clone());
        let cwd = self.thread_folder().map(str::to_owned);
        if let (true, false, Some(project), Some(cwd)) = (
            opens,
            self.open_thread.git.repositories.asking,
            project,
            cwd,
        ) {
            self.open_thread.git.repositories.asking =
                self.read_git(cwd, Read::Folders { project });
        }
        cx.notify();
    }

    fn pick_repository(&mut self, folder: &Folder, cx: &mut Context<Self>) {
        let Some(key) = self.pin_key() else {
            return;
        };
        let worktree = self
            .thread_detail()
            .and_then(|detail| detail.facts.worktree.clone());
        if self.task_folder().is_some() {
            let asked = worktree.is_some_and(|worktree| {
                self.read_git(worktree, Read::AddRepository(folder.path.clone()))
            });
            if !asked {
                return;
            }
            self.open_thread.git.repositories.adding = Some(folder.name.clone());
        } else {
            let state = &mut self.open_thread.git.repositories;
            let pins = state.pins.entry(key).or_default();
            state.show_all |= pins.len() >= SHOWN;
            if pins.iter().all(|pin| pin.key != folder.path) {
                pins.push(Repository {
                    key: folder.path.clone(),
                    name: folder.name.clone(),
                    cwd: folder.path.clone(),
                });
            }
        }
        self.open_thread.git.repositories.picker_open = false;
        self.follow_git();
        cx.notify();
    }

    pub(super) fn unpin_row(&self, cx: &Context<Self>) -> Stateful<gpui::Div> {
        let p = self.settings.prefs.appearance.palette();
        let disabled = self.git_busy();
        let row = list_row(
            Row {
                id: "git-unpin".into(),
                icon: "pin.slash",
                label: self.local("Remove from this thread"),
                description: Some(self.local("The repository stays tracked by the project")),
                disabled,
                ..Default::default()
            },
            p,
        );
        if disabled {
            return row;
        }
        row.on_click(cx.listener(|app, _, _, cx| {
            let key = app.open_thread.git.target.as_ref().map(|t| t.key.clone());
            let thread = app.pin_key();
            if let (Some(key), Some(thread)) = (key, thread)
                && let Some(pins) = app.open_thread.git.repositories.pins.get_mut(&thread)
            {
                pins.retain(|pin| pin.key != key);
            }
            app.close_thread_sheet(cx);
        }))
    }

    pub(super) fn receive_repositories(
        &mut self,
        read: Read,
        result: Result<Data, String>,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.open_thread.git.repositories;
        match (read, result) {
            (Read::Folders { .. }, Ok(Data::Folders(folders))) => {
                state.asking = false;
                state.folders = Some(Ok(folders));
            }
            (Read::Folders { .. }, result) => {
                state.asking = false;
                state.folders = Some(Err(result.err().unwrap_or_default()));
            }
            (Read::TaskFolder, Ok(Data::TaskFolder(folder))) => state.task_folder = folder,
            (Read::AddRepository(_), Ok(Data::TaskFolder(folder))) => {
                state.adding = None;
                state.task_folder = folder;
                state.show_all = true;
            }
            (Read::AddRepository(_), result) => {
                let name = state.adding.take().unwrap_or_default();
                let title = self.local("Could not add {name}").replace("{name}", &name);
                let message = result.err().filter(|error| !error.is_empty());
                let message = message.unwrap_or_else(|| self.local("Try again."));
                self.report(title, message, cx);
            }
            _ => {}
        }
        self.follow_git();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::git_reads::TaskRepository;

    fn changed(path: &str, cwd: &str) -> Changed {
        Changed {
            path: path.into(),
            name: path.into(),
            cwd: cwd.into(),
        }
    }

    #[test]
    fn repositories_are_listed_once_and_only_where_the_thread_works() {
        let changes = [changed("/app", "/app"), changed("/app/b", "/app/b")];
        let pin = |path: &str| Repository {
            key: path.into(),
            name: path.into(),
            cwd: path.into(),
        };
        let pins = [pin("/app/c"), pin("/app/b")];
        let keys = |rows: Vec<Repository>| rows.into_iter().map(|row| row.cwd).collect::<Vec<_>>();
        assert_eq!(
            keys(listed(&changes, &pins, Some("/app"), None, true)),
            ["/app/c", "/app/b"]
        );
        assert_eq!(
            keys(listed(&changes, &pins, Some("/app"), None, false)),
            ["/app/b"]
        );

        let repository = |path: &str, worktree: &str| TaskRepository {
            path: path.into(),
            worktree: worktree.into(),
            name: path.into(),
        };
        let task = TaskFolder {
            root: "/tasks/one".into(),
            project_root: "/app".into(),
            repositories: vec![
                repository("/app/a", "/tasks/one/a"),
                repository("/app/b", "/tasks/one/b"),
            ],
        };
        let changes = [
            changed("/app/b", "/tasks/one/b"),
            changed("/app/d", "/tasks/one/d"),
            changed("/app/e", "/tasks/one-more/e"),
        ];
        assert_eq!(
            keys(listed(&changes, &pins, None, Some(&task), true)),
            ["/tasks/one/b", "/tasks/one/a", "/tasks/one/d"]
        );
        assert!(is_inside("C:\\Work\\Repo", "c:/work"));
        assert!(!is_inside("work/repo", "work"));
    }
}
