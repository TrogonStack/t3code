use super::*;

#[derive(Clone, Debug)]
pub struct Branch {
    pub name: String,
    pub worktree: Option<String>,
    pub current: bool,
    pub is_default: bool,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub is_repo: bool,
    pub has_remote: bool,
    pub refs: Vec<Branch>,
    pub next_cursor: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub epoch: u64,
    pub project: String,
    pub generation: u64,
    pub cursor: Option<u64>,
}

pub type Reply = ReadReply<Request>;
pub(super) type Calls = Reads<Request>;

impl Request {
    pub(super) fn failed(&self) -> Reply {
        Reply {
            request: self.clone(),
            result: Err(()),
        }
    }
}

impl ProjectRead for Request {
    type Output = Page;
    type Method = rpc::VcsListRefs;

    fn target(&self) -> (&str, u64) {
        (&self.project, self.epoch)
    }

    fn payload(&self, root: &str, _: Access) -> Option<Value> {
        let mut payload = json!({"cwd":root, "limit":100, "refKind":"local"});
        if let Some(cursor) = self.cursor {
            payload["cursor"] = json!(cursor);
        }
        Some(payload)
    }

    fn decode(&self, value: &Value) -> Option<Page> {
        Page::read(value, self.cursor)
    }
}

impl Page {
    pub(super) fn read(value: &Value, cursor: Option<u64>) -> Option<Self> {
        let mut refs = Vec::new();
        for entry in value["refs"].as_array()? {
            if entry["isRemote"] == true {
                continue;
            }
            refs.push(Branch {
                name: entry["name"].as_str()?.to_owned(),
                worktree: entry["worktreePath"]
                    .as_str()
                    .filter(|path| !path.trim().is_empty())
                    .map(str::to_owned),
                current: entry["current"].as_bool()?,
                is_default: entry["isDefault"].as_bool()?,
            });
        }
        Some(Self {
            is_repo: value["isRepo"].as_bool()?,
            has_remote: value["hasPrimaryRemote"].as_bool()?,
            refs,
            next_cursor: value["nextCursor"]
                .as_u64()
                .filter(|n| *n > cursor.unwrap_or(0)),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Defaults(pub Request);

impl ProjectRead for Defaults {
    type Output = bool;
    type Method = rpc::ProjectsReadFile;
    fn target(&self) -> (&str, u64) {
        self.0.target()
    }
    fn payload(&self, root: &str, access: Access) -> Option<Value> {
        access
            .files_read
            .then(|| json!({"cwd":root, "relativePath":"t3.json","allowMissing":true}))
    }
    fn decode(&self, value: &Value) -> Option<bool> {
        Some(crate::project_file::project_file_workspace(value).as_deref() == Some("worktree"))
    }
}

#[derive(Clone, Debug)]
pub struct Folders(pub Request);

#[derive(Clone, Debug, Default)]
pub struct Repositories {
    pub tracks_git: bool,
    pub paths: Vec<String>,
}

impl Repositories {
    pub fn selected(&self, chosen: Option<&[String]>) -> Vec<String> {
        self.paths
            .iter()
            .filter(|p| chosen.map_or(self.paths.len() <= 8, |paths| paths.contains(p)))
            .cloned()
            .collect()
    }
}

impl ProjectRead for Folders {
    type Output = Repositories;
    type Method = rpc::WorkspaceListFolders;
    fn target(&self) -> (&str, u64) {
        self.0.target()
    }
    fn payload(&self, _root: &str, access: Access) -> Option<Value> {
        access
            .files_read
            .then(|| json!({"projectId":self.0.project}))
    }
    fn decode(&self, value: &Value) -> Option<Repositories> {
        let mut repos = Repositories::default();
        for folder in value["folders"].as_array()? {
            if folder["state"] != "git" {
                continue;
            }
            repos.tracks_git = true;
            if folder["hasCommits"] != false {
                let path = folder["path"].as_str()?;
                if !path.trim().is_empty() {
                    repos.paths.push(path.into());
                }
            }
        }
        Some(repos)
    }
}

pub trait ProjectRead: Clone {
    type Output;
    type Method: rpc::Method<Payload = Value>;
    fn target(&self) -> (&str, u64);
    fn payload(&self, root: &str, access: Access) -> Option<Value>;
    fn decode(&self, value: &Value) -> Option<Self::Output>;
}

pub struct ReadReply<R: ProjectRead> {
    pub request: R,
    pub result: Result<R::Output, ()>,
}

impl<R: ProjectRead> ReadReply<R> {
    pub(super) fn failed(request: R) -> Self {
        Self {
            request,
            result: Err(()),
        }
    }
}

pub(super) struct Reads<R> {
    pending: HashMap<String, (Instant, String, R)>,
}

impl<R> Default for Reads<R> {
    fn default() -> Self {
        Self {
            pending: HashMap::new(),
        }
    }
}

impl<R: ProjectRead> Reads<R> {
    pub(super) fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        request: R,
    ) -> Result<String, ReadReply<R>> {
        let failed = || ReadReply {
            request: request.clone(),
            result: Err(()),
        };
        let (id, epoch) = request.target();
        if !access.read || epoch != access.epoch || self.pending.len() >= 8 {
            return Err(failed());
        }
        let root = shell.draft_project_root(id).ok_or_else(failed)?;
        let payload = request.payload(root, access).ok_or_else(failed)?;
        let (id, frame) = rpc.request::<R::Method>(&payload).map_err(|_| failed())?;
        self.pending.insert(
            id,
            (
                Instant::now() + Duration::from_secs(20),
                root.to_owned(),
                request,
            ),
        );
        Ok(frame)
    }

    pub(super) fn expire(&mut self, now: Instant) -> Option<(String, ReadReply<R>)> {
        let id = self
            .pending
            .iter()
            .find(|(_, (until, _, _))| *until <= now)?
            .0
            .clone();
        let (_, _, request) = self.pending.remove(&id)?;
        Some((
            id,
            ReadReply {
                request,
                result: Err(()),
            },
        ))
    }

    pub(super) fn receive(&mut self, event: &Event, shell: &Shell) -> Option<ReadReply<R>> {
        let (id, value) = match event {
            Event::Done { request_id, value } => (request_id, Some(value)),
            Event::Failed { request_id, .. } => (request_id, None),
            _ => return None,
        };
        let (_, root, request) = self.pending.remove(id)?;
        let result = value
            .filter(|_| shell.draft_project_root(request.target().0) == Some(root.as_str()))
            .and_then(|v| request.decode(v))
            .ok_or(());
        Some(ReadReply { request, result })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_workspace_and_tracked_choices_require_files_access() {
        let req = Request {
            project: "wrapped".into(),
            epoch: 1,
            generation: 3,
            cursor: None,
        };
        let defaults = Defaults(req.clone());
        let folders = Folders(req.clone());
        let access = Access {
            read: true,
            files_read: true,
            ..Default::default()
        };
        for payload in [
            defaults.payload("/root", Access::default()),
            folders.payload("/root", Access::default()),
        ] {
            assert!(payload.is_none());
        }
        assert_eq!(
            defaults.payload("/root", access).unwrap(),
            json!({"cwd":"/root","relativePath":"t3.json","allowMissing":true})
        );
        assert_eq!(
            folders.payload("/root", access).unwrap(),
            json!({"projectId":"wrapped"})
        );
        let mut file =
            json!({"contents":r#"{/* local file */"defaultThreadEnvMode":"worktree",}"#});
        assert_eq!(defaults.decode(&file), Some(true));
        file["truncated"] = json!(true);
        assert_eq!(defaults.decode(&file), Some(false));
        let mut repos=folders.decode(&json!({"folders":[{"state":"git","path":"a"},{"state":"git","path":"b","hasCommits":false},{"state":"plain","path":"c"},{"state":"git","path":"d"}]})).unwrap();
        assert!(repos.tracks_git);
        assert_eq!(repos.selected(None), ["a", "d"]);
        assert_eq!(
            repos.selected(Some(&["d".into(), "removed".into(), "a".into()])),
            ["a", "d"]
        );
        repos.paths.extend((0..7).map(|n| n.to_string()));
        assert!(repos.selected(None).is_empty());
        let page=req.decode(&json!({"refs":[{"current":false,"name":"topic","isDefault":false,"worktreePath":"/other"}],"isRepo":true,"hasPrimaryRemote":false})).unwrap();
        assert_eq!(page.refs[0].worktree.as_deref(), Some("/other"));
    }

    #[test]
    fn branch_pages_require_current_checkout_and_keep_request_identity() {
        let mut rpc = Session::new();
        let mut calls = Calls::default();
        let mut shell = Shell::default();
        let snapshot = |path: &str| json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"P","workspaceRoot":path}],"threads":[]}});
        let req = Request {
            project: "p".into(),
            epoch: 3,
            generation: 7,
            cursor: Some(100),
        };
        let access = Access {
            epoch: 3,
            read: true,
            ..Default::default()
        };
        assert!(calls.start(&mut rpc, access, &shell, req.clone()).is_err());
        shell.apply(&snapshot("/repo"));
        for denied in [
            Access {
                read: false,
                ..access
            },
            Access { epoch: 4, ..access },
        ] {
            assert!(calls.start(&mut rpc, denied, &shell, req.clone()).is_err());
        }
        let mut start = |calls: &mut Calls| {
            let frame = calls
                .start(&mut rpc, access, &shell, req.clone())
                .ok()
                .unwrap();
            let frame: Value = serde_json::from_str(&frame).unwrap();
            assert_eq!(frame["tag"], "vcs.listRefs");
            assert_eq!(
                frame["payload"],
                json!({"cwd":"/repo","limit":100,"cursor":100,"refKind":"local"})
            );
            Event::Done {
                request_id: frame["id"].as_str().unwrap().into(),
                value: json!({"isRepo":true,"hasPrimaryRemote":true,"refs":[{"name":"dev","current":true,"isDefault":false},{"name":"origin/dev","isRemote":true}],"nextCursor":200}),
            }
        };
        let event = start(&mut calls);
        let reply = calls.receive(&event, &shell).unwrap();
        assert_eq!(reply.request.generation, 7);
        let page = reply.result.unwrap();
        assert_eq!(page.refs.len(), 1);
        assert_eq!(page.refs[0].name, "dev");
        assert!(
            page.refs[0].current && !page.refs[0].is_default && page.is_repo && page.has_remote
        );
        assert_eq!(page.next_cursor, Some(200));
        assert!(calls.receive(&event, &shell).is_none());
        let stale = start(&mut calls);
        let expired = start(&mut calls);
        shell.apply(&snapshot("/other"));
        assert!(calls.receive(&stale, &shell).unwrap().result.is_err());
        assert!(
            calls
                .expire(Instant::now() + Duration::from_secs(21))
                .is_some()
        );
        assert!(calls.receive(&expired, &shell).is_none());
    }
}
