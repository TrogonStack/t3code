//! Finds the file that a link names when nothing is at the path it gives. Agents cite paths
//! relative to a package, to another project, or by name alone.
use super::viewer::within;
use super::*;
use crate::app::link_menu::path;
use crate::net::inspect::{absolute, join};
use crate::net::lookup::{Found, Request};
use std::collections::BTreeMap;

struct Search {
    root: String,
    files: Vec<String>,
}

struct Server {
    owner: Owner,
    epoch: u64,
    commands: async_channel::Sender<(Owner, Command)>,
}

impl Server {
    async fn search(&self, root: &str, path: &str) -> Search {
        let (reply, answer) = async_channel::bounded(1);
        let request = Request::Search {
            epoch: self.epoch,
            root: root.to_owned(),
            query: query(path, root).unwrap_or_else(|| path.to_owned()),
            reply,
        };
        let command = Command::Lookup(Box::new(request));
        self.commands.send((self.owner, command)).await.ok();
        Search {
            root: root.to_owned(),
            files: answer.recv().await.unwrap_or_default(),
        }
    }

    async fn metadata(&self, path: String) -> Option<Found> {
        let (reply, answer) = async_channel::bounded(1);
        let request = Request::Metadata {
            epoch: self.epoch,
            path,
            reply,
        };
        let command = Command::Lookup(Box::new(request));
        self.commands.send((self.owner, command)).await.ok();
        answer.recv().await.ok()
    }

    async fn locate(&self, path: &str, root: &str, others: &[String]) -> Option<String> {
        let own = self.search(root, path).await;
        let mut found = own_match(path, &own);
        let elsewhere = found.is_none();
        let mut searches = vec![own];
        if elsewhere {
            let rest = others.iter().map(|root| self.search(root, path));
            searches.extend(futures_util::future::join_all(rest).await);
            found = project_match(path, &searches).or_else(|| folded_match(path, &searches));
        }
        let found = found.filter(|found| found != path)?;
        let original = self.metadata(join(root, path)).await?;
        let replaces = if is_name(path) && !elsewhere {
            original != Found::Directory
        } else {
            original == Found::Missing
        };
        replaces.then_some(found)
    }
}

impl App {
    /// Shows a picture or video on its own and any other file in the file viewer.
    pub(in crate::app) fn open_linked_file(
        &mut self,
        path: &str,
        line: Option<usize>,
        row: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files.locating = None;
        let media = path::library(path).is_some();
        let server = self
            .media_scope()
            .filter(|(env, _)| env.access.files_read && !self.files.is_open())
            .map(|(env, thread)| {
                let server = Server {
                    owner: env.id,
                    epoch: env.access.epoch,
                    commands: self.commands.clone(),
                };
                (server, thread.to_owned())
            });
        let place = self
            .files_place()
            .map(|place| (place.worktree.unwrap_or(place.root), place.project));
        let (Some((server, thread)), Some((root, project))) = (server, place) else {
            self.open_located(path, line, row, window, cx);
            return;
        };
        let target = Some(path)
            .filter(|path| query(path, &root).is_some())
            .and_then(|path| within(&root, path))
            .filter(|path| !absolute(path));
        if target.is_none() && !media {
            self.open_located(path, line, row, window, cx);
            return;
        }
        let others = self
            .environments
            .iter()
            .filter(|env| env.id == server.owner)
            .flat_map(|env| &env.projects)
            .filter(|other| other.id != project && other.root != root)
            .map(|other| other.root.clone())
            .collect::<Vec<_>>();
        let (path, row, owner) = (path.to_owned(), row.clone(), server.owner);
        self.files.locating = Some(cx.spawn_in(window, async move |app, cx| {
            let direct = if media {
                let whole = within(&root, &path).unwrap_or_else(|| path.clone());
                server.metadata(join(&root, &whole)).await
            } else {
                None
            };
            let found = match (&target, direct) {
                (_, Some(Found::File | Found::Directory)) => None,
                (Some(_), None) if media => None,
                (Some(target), _) => server.locate(target, &root, &others).await,
                (None, _) => None,
            };
            app.update_in(cx, |app, window, cx| {
                app.files.locating = None;
                let here = matches!(&app.screen, Screen::Thread { owner: open, id, .. }
                    if *open == owner && *id == thread);
                if !here || app.files.is_open() {
                    return;
                }
                if direct == Some(Found::Directory) {
                    app.open_file(&path, line, window, cx);
                } else {
                    app.open_located(found.as_deref().unwrap_or(&path), line, &row, window, cx);
                }
            })
            .ok();
        }));
    }

    fn open_located(
        &mut self,
        path: &str,
        line: Option<usize>,
        row: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path::library(path).is_some() {
            let key = self.asset_key(path);
            self.open_asset(&key, row, window, cx);
        } else {
            self.open_file(path, line, window, cx);
        }
    }
}

fn is_windows(path: &str) -> bool {
    absolute(path) && !path.starts_with('/')
}

fn name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn is_name(path: &str) -> bool {
    !matches!(path, "" | "." | "..") && !path.contains(['/', '\\'])
}

/// What to search a project for, or None when the path names its file exactly.
fn query(path: &str, root: &str) -> Option<String> {
    let path = path.trim();
    let exact = ["./", ".\\", "../", "..\\", "~/", "~\\"];
    if path.is_empty()
        || absolute(path)
        || exact.iter().any(|start| path.starts_with(start))
        || path.ends_with(['/', '\\'])
    {
        return None;
    }
    Some(without_root(path, root).unwrap_or_else(|| path.to_owned()))
}

/// Drops the end of `root` that a path relative to the repository of the project repeats.
fn without_root(path: &str, root: &str) -> Option<String> {
    let parts = |path: &str| -> Vec<String> {
        let parts = path.split(['/', '\\']).filter(|part| !part.is_empty());
        parts.map(str::to_owned).collect()
    };
    let (path, base) = (parts(path), parts(root));
    let same =
        |a: &String, b: &String| a == b || is_windows(root) && a.to_lowercase() == b.to_lowercase();
    (1..=base.len().min(path.len().saturating_sub(1)))
        .rev()
        .find(|count| {
            let end = &base[base.len() - count..];
            end.iter().zip(&path).all(|(a, b)| same(a, b))
        })
        .map(|count| path[count..].join("/"))
}

fn only<T>(mut found: impl Iterator<Item = T>) -> Option<T> {
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

fn named(target: &str, files: &[String]) -> Option<String> {
    let exact = files.iter().find(|file| name(file) == target);
    let folded = || {
        let target = target.to_lowercase();
        only(
            files
                .iter()
                .filter(|file| name(file).to_lowercase() == target),
        )
    };
    exact.or_else(folded).cloned()
}

fn slashed(path: &str) -> String {
    path.replace('\\', "/")
}

fn ending(path: &str, files: &[String], key: fn(&str) -> String) -> Vec<String> {
    let path = key(path);
    let ends = |file: &String| {
        key(file)
            .strip_suffix(&path)
            .is_some_and(|start| start.is_empty() || start.ends_with('/'))
    };
    files.iter().filter(|file| ends(file)).cloned().collect()
}

fn placed(path: &str, search: &Search) -> Vec<String> {
    let key = |path: &str| {
        let path = slashed(path);
        if is_windows(&search.root) {
            path.to_lowercase()
        } else {
            path
        }
    };
    let stripped = without_root(path, &search.root).map(|path| key(&path));
    let direct = stripped.and_then(|path| search.files.iter().find(|file| key(file) == path));
    match direct {
        Some(file) => vec![file.clone()],
        None => ending(path, &search.files, slashed),
    }
}

fn own_match(path: &str, own: &Search) -> Option<String> {
    if is_name(path) {
        named(path, &own.files)
    } else {
        only(placed(path, own).into_iter())
    }
}

/// The absolute path of the one file that a link names across projects. Nested projects list a
/// file more than once, which still names one file.
fn project_match(path: &str, searches: &[Search]) -> Option<String> {
    let mut matches = BTreeMap::new();
    let mut add = |file: &str, root: &str| {
        let whole = join(root, file);
        let key = if is_windows(&whole) {
            whole.replace('/', "\\")
        } else {
            whole.clone()
        };
        matches.entry(key).or_insert(whole);
    };
    if is_name(path) {
        let folded = path.to_lowercase();
        let same = |file: &&String| name(file).to_lowercase() == folded;
        let hits = searches
            .iter()
            .filter(|search| search.files.iter().any(|file| same(&file)))
            .collect::<Vec<_>>();
        if let [search] = hits[..] {
            if let Some(file) = named(path, &search.files) {
                add(&file, &search.root);
            }
        } else {
            for search in hits {
                for file in search.files.iter().filter(same) {
                    add(file, &search.root);
                }
            }
        }
    } else {
        for search in searches {
            for file in placed(path, search) {
                add(&file, &search.root);
            }
        }
    }
    only(matches.into_values())
}

/// The one file that a path with a folder names on Windows, which ignores case.
fn folded_match(path: &str, searches: &[Search]) -> Option<String> {
    if is_name(path) {
        return None;
    }
    let matches = |search: &Search| {
        if is_windows(&search.root) {
            ending(path, &search.files, |path| slashed(path).to_lowercase())
        } else {
            vec![]
        }
    };
    let own = searches.first().map(matches).unwrap_or_default();
    if let [file] = &own[..] {
        return Some(file.clone());
    }
    let found = searches.iter().flat_map(|search| {
        let whole = matches(search)
            .into_iter()
            .map(|file| join(&search.root, &file));
        whole.map(|file| (file.replace('/', "\\"), file))
    });
    only(found.collect::<BTreeMap<_, _>>().into_values())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(root: &str, files: &[&str]) -> Search {
        Search {
            root: root.into(),
            files: files.iter().map(|file| (*file).to_owned()).collect(),
        }
    }

    #[test]
    fn a_link_names_one_file_of_its_project() {
        let own = search(
            "/code/app/web",
            &["src/a.ts", "lib/cloud/http.ts", "x/Read.md"],
        );
        let found = |path| own_match(path, &own);
        assert_eq!(found("cloud/http.ts").as_deref(), Some("lib/cloud/http.ts"));
        assert_eq!(found("app/web/src/a.ts").as_deref(), Some("src/a.ts"));
        assert_eq!(found("read.md").as_deref(), Some("x/Read.md"));
        assert_eq!(found("ttp.ts"), None);
        let twice = search("/code", &["a/util/x.ts", "b/util/x.ts"]);
        assert_eq!(own_match("util/x.ts", &twice), None);

        assert_eq!(
            query("web/src/a.ts", "/code/web").as_deref(),
            Some("src/a.ts")
        );
        for exact in ["/etc/hosts", "../a.ts", "~/a.ts", "src/", "C:\\a.ts"] {
            assert_eq!(query(exact, "/code"), None, "{exact}");
        }
    }

    #[test]
    fn a_link_names_a_file_of_another_project_only_when_no_other_one_fits() {
        let own = || search("/code/web", &[]);
        let nested = [
            own(),
            search("/code/api", &["src/run.rs"]),
            search("/code/api/src", &["run.rs"]),
        ];
        assert_eq!(
            project_match("run.rs", &nested).as_deref(),
            Some("/code/api/src/run.rs")
        );
        let two = [own(), search("/a", &["run.rs"]), search("/b", &["Run.rs"])];
        assert_eq!(project_match("run.rs", &two), None);

        let windows = [search("C:\\Code", &["Src/Main.cs"])];
        assert_eq!(project_match("src/main.cs", &windows), None);
        assert_eq!(
            folded_match("src/main.cs", &windows).as_deref(),
            Some("Src/Main.cs")
        );
    }
}
