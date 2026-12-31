//! What the open thread's Git sheets read once, when a person looks: branches, tracked folders
//! and the thread's task folder.
use super::branches::Page;
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    Refresh,
    Branches { cursor: Option<u64> },
    Folders { project: String },
    TaskFolder,
    AddRepository(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub epoch: u64,
    pub thread: String,
    pub cwd: String,
    pub read: Read,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRepository {
    pub path: String,
    pub worktree: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskFolder {
    pub root: String,
    pub project_root: String,
    pub repositories: Vec<TaskRepository>,
}

#[derive(Clone, Debug)]
pub enum Data {
    Refreshed,
    Branches(Page),
    Folders(Vec<Folder>),
    TaskFolder(Option<TaskFolder>),
}

#[derive(Debug)]
pub struct Reply {
    pub request: Request,
    pub result: Result<Data, String>,
}

struct ReadTaskFolder;
impl rpc::Method for ReadTaskFolder {
    const TAG: &'static str = "workspace.taskFolder";
    type Payload = Value;
    type Success = Value;
}

struct AddTaskRepository;
impl rpc::Method for AddTaskRepository {
    const TAG: &'static str = "workspace.addTaskFolderRepository";
    type Payload = Value;
    type Success = Value;
}

fn folders(value: &Value) -> Option<Vec<Folder>> {
    let folders = value["folders"].as_array()?.iter();
    Some(
        folders
            .filter(|folder| folder["state"] == "git")
            .filter_map(|folder| {
                Some(Folder {
                    name: folder["name"].as_str()?.to_owned(),
                    path: folder["path"].as_str()?.to_owned(),
                })
            })
            .collect(),
    )
}

fn task_folder(value: &Value) -> Option<TaskFolder> {
    let mut repositories: Vec<_> = value["repositories"]
        .as_array()?
        .iter()
        .filter_map(|repository| {
            Some(TaskRepository {
                name: repository["name"].as_str()?.to_owned(),
                worktree: repository["worktreePath"].as_str()?.to_owned(),
                path: repository["repositoryPath"].as_str()?.to_owned(),
            })
        })
        .collect();
    repositories.sort_by(|a, b| (&a.name, &a.path).cmp(&(&b.name, &b.path)));
    Some(TaskFolder {
        root: value["root"].as_str()?.to_owned(),
        project_root: value["projectRoot"].as_str()?.to_owned(),
        repositories,
    })
}

impl Request {
    pub(super) fn failed(self) -> Reply {
        Reply {
            request: self,
            result: Err(String::new()),
        }
    }

    fn allowed(&self, access: Access) -> bool {
        access.read
            && access.epoch == self.epoch
            && match self.read {
                Read::Refresh | Read::Branches { .. } => true,
                Read::Folders { .. } | Read::TaskFolder => access.files_read,
                Read::AddRepository(_) => access.git_write,
            }
    }

    fn frame(&self, rpc: &mut Session) -> Option<(String, String)> {
        match &self.read {
            Read::Refresh => rpc
                .request::<rpc::VcsRefreshStatus>(&json!({"cwd":self.cwd,"omitResult":true}))
                .ok(),
            Read::Branches { cursor } => {
                let mut payload = json!({"cwd":self.cwd,"limit":100,"refKind":"local"});
                match cursor {
                    Some(cursor) => payload["cursor"] = json!(cursor),
                    None => payload["refresh"] = json!(true),
                }
                rpc.request::<rpc::VcsListRefs>(&payload).ok()
            }
            Read::Folders { project } => rpc
                .request::<rpc::WorkspaceListFolders>(&json!({"projectId":project}))
                .ok(),
            Read::TaskFolder => rpc
                .request::<ReadTaskFolder>(&json!({"worktreePath":self.cwd}))
                .ok(),
            Read::AddRepository(path) => rpc
                .request::<AddTaskRepository>(
                    &json!({"threadId":self.thread,"repositoryPath":path}),
                )
                .ok(),
        }
    }

    fn decode(&self, value: &Value) -> Option<Data> {
        Some(match &self.read {
            Read::Refresh => Data::Refreshed,
            Read::Branches { cursor } => Data::Branches(Page::read(value, *cursor)?),
            Read::Folders { .. } => Data::Folders(folders(value)?),
            Read::TaskFolder => match &value["taskFolder"] {
                Value::Null => Data::TaskFolder(None),
                folder => Data::TaskFolder(Some(task_folder(folder)?)),
            },
            Read::AddRepository(_) => Data::TaskFolder(Some(task_folder(value)?)),
        })
    }
}

#[derive(Default)]
pub(super) struct Calls(HashMap<String, (Instant, Request)>);

impl Calls {
    pub(super) fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        request: Request,
    ) -> Result<String, Box<Reply>> {
        let busy = self.0.values().any(|(_, known)| *known == request);
        if busy || !request.allowed(access) || !shell.has_live_thread(&request.thread) {
            return Err(Box::new(request.failed()));
        }
        let Some((id, frame)) = request.frame(rpc) else {
            return Err(Box::new(request.failed()));
        };
        let patience = match request.read {
            Read::AddRepository(_) => Duration::from_secs(300),
            _ => Duration::from_secs(30),
        };
        self.0.insert(id, (Instant::now() + patience, request));
        Ok(frame)
    }

    pub(super) fn expire(&mut self, now: Instant) -> Option<(String, Reply)> {
        let (id, _) = self.0.iter().find(|(_, (until, _))| now >= *until)?;
        let id = id.clone();
        let (_, request) = self.0.remove(&id)?;
        Some((id, request.failed()))
    }

    pub(super) fn receive(&mut self, event: &Event) -> Option<Reply> {
        let (id, value) = match event {
            Event::Done { request_id, value } => (request_id, Ok(value)),
            Event::Failed {
                request_id,
                message,
                ..
            } => (request_id, Err(message.clone())),
            _ => return None,
        };
        let (_, request) = self.0.remove(id)?;
        let result = value.and_then(|value| request.decode(value).ok_or_else(String::new));
        Some(Reply { request, result })
    }
}
