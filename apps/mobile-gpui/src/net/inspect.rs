use super::*;
use futures_util::{future::BoxFuture, stream::FuturesUnordered};
use std::sync::Arc;

struct ListEntries;
impl rpc::Method for ListEntries {
    const TAG: &'static str = "projects.listEntries";
    type Payload = Value;
    type Success = Value;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Pull,
    Commit,
    CommitPush,
    CommitPushPr,
    Push,
    CreatePr,
}
impl Action {
    pub fn title(self) -> &'static str {
        match self {
            Self::Pull => "Pull",
            Self::Commit => "Commit",
            Self::CommitPush => "Commit & push",
            Self::CommitPushPr => "Commit, push & PR",
            Self::Push => "Push",
            Self::CreatePr => "Push & create PR",
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Self::Pull => "pull",
            Self::Commit => "commit",
            Self::CommitPush => "commit_push",
            Self::CommitPushPr => "commit_push_pr",
            Self::Push => "push",
            Self::CreatePr => "create_pr",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Quick {
    Run(Action),
    Open(String),
    Hint(&'static str),
}
pub struct Status {
    pub branch: String,
    pub quick: Quick,
    pub ahead: u64,
    pub behind: u64,
    pub changed: u64,
}
impl Status {
    fn parse(v: &Value) -> Option<Self> {
        let branch = v["refName"].as_str().unwrap_or_default();
        if v["isRepo"] != true || branch.is_empty() {
            return Some(Self {
                branch: String::new(),
                quick: Quick::Hint(if v["isRepo"] == false {
                    "This workspace is not a git repository."
                } else {
                    "Detached HEAD"
                }),
                ahead: 0,
                behind: 0,
                changed: 0,
            });
        }
        let default = v["isDefaultRef"].as_bool()?;
        let remote = v["hasPrimaryRemote"].as_bool()?;
        let upstream = v["hasUpstream"].as_bool()?;
        let ahead = v["aheadCount"].as_u64()?;
        let behind = v["behindCount"].as_u64()?;
        let open = v["pr"]["state"] == "open";
        let changed = v["workingTree"]["fileCount"].as_u64().unwrap_or_else(|| {
            v["workingTree"]["files"]
                .as_array()
                .map_or(0, |fs| fs.len() as u64)
        });
        let quick = if v["hasWorkingTreeChanges"].as_bool()? {
            if behind > 0 || (!upstream && !remote) {
                Quick::Run(Action::Commit)
            } else if default || open {
                Quick::Run(Action::CommitPush)
            } else {
                Quick::Run(Action::CommitPushPr)
            }
        } else if !upstream && !remote && (!open || ahead > 0) {
            Quick::Hint("Add an \"origin\" remote before pushing.")
        } else if upstream && behind > 0 && ahead > 0 {
            Quick::Hint("Branch has diverged from upstream. Rebase/merge first.")
        } else if upstream && behind > 0 {
            Quick::Run(Action::Pull)
        } else if ahead > 0 {
            Quick::Run(if default || open {
                Action::Push
            } else {
                Action::CreatePr
            })
        } else if open {
            let url = reqwest::Url::parse(v["pr"]["url"].as_str()?).ok()?;
            if !matches!(url.scheme(), "http" | "https")
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return None;
            }
            Quick::Open(url.to_string())
        } else if !upstream {
            Quick::Hint("No local commits to push.")
        } else if !default && v["aheadOfDefaultCount"].as_u64().unwrap_or(0) > 0 {
            Quick::Run(Action::CreatePr)
        } else {
            Quick::Hint("Branch is up to date. No action needed.")
        };
        let quick = if default
            && matches!(
                quick,
                Quick::Run(
                    Action::CommitPush | Action::CommitPushPr | Action::Push | Action::CreatePr
                )
            ) {
            Quick::Hint("Switch branches before publishing changes from this draft.")
        } else {
            quick
        };
        Some(Self {
            branch: branch.into(),
            quick,
            ahead,
            behind,
            changed,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    List(String),
    Search(String),
    File(String),
    Web(String),
    Status,
    Run(Action, String),
}
impl Operation {
    pub fn web_preview(&self) -> Option<Self> {
        let Self::File(path) = self else { return None };
        web_entry(path).then(|| Self::Web(path.clone()))
    }
    pub fn git(&self) -> bool {
        matches!(self, Self::Status | Self::Run(..))
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub project: String,
    pub root: String,
    pub worktree: Option<String>,
    pub epoch: u64,
    pub generation: u64,
    pub sequence: u64,
    pub operation: Operation,
}
#[derive(Clone)]
pub struct Entry {
    pub path: String,
    pub directory: bool,
    pub ignored: bool,
}
pub enum Data {
    Entries(Vec<Entry>, bool),
    Text(Arc<str>, bool),
    Document(Arc<Vec<u8>>),
    Asset(reqwest::Url),
    Zip(Arc<ZipBrowser>),
    Image(Arc<gpui::Image>),
    Status(Status),
    Completed,
}
pub struct Reply {
    pub request: Request,
    pub result: Option<Data>,
}
fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', '\0', '\n', '\r'])
        && path.as_bytes().get(1) != Some(&b':')
        && !path.split('/').any(|part| matches!(part, "" | ".." | "."))
}
pub(crate) fn web_entry(path: &str) -> bool {
    relative(path)
        && path.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")
        })
}
fn is_image(path: &str) -> bool {
    matches!(
        path.rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpg" | "jpeg" | "ico" | "webp" | "bmp" | "gif" | "svg"
    )
}
fn document(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "pdf"
                | "zip"
                | "epub"
                | "heic"
                | "heif"
                | "tif"
                | "tiff"
                | "jfif"
                | "avif"
                | "avi"
                | "mkv"
                | "ogv"
                | "oga"
                | "opus"
                | "weba"
                | "webm-audio"
                | "mp3"
                | "wav"
                | "m4a"
                | "aac"
                | "caf"
                | "aiff"
                | "flac"
                | "mp4"
                | "mov"
                | "m4v"
                | "webm"
                | "ogg"
        )
    })
}

const ARCHIVE_LIMIT: usize = 50 * 1024 * 1024;
const MEMBER_LIMIT: u64 = 10 * 1024 * 1024;

type Archive = zip::ZipArchive<std::io::Cursor<Arc<[u8]>>>;

pub struct ZipBrowser {
    archive: Archive,
    pub entries: Vec<(usize, String)>,
}

impl ZipBrowser {
    pub fn member(&self, index: usize) -> Option<Data> {
        use std::io::Read;
        let mut archive = self.archive.clone();
        let file = archive.by_index(index).ok()?;
        let path = file.name().to_owned();
        let size = file.size();
        if !relative(&path) || !file.is_file() || file.is_symlink() || size > MEMBER_LIMIT {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(MEMBER_LIMIT + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 != size {
            return None;
        }
        if document(&path) || is_image(&path) {
            return Some(Data::Document(Arc::new(bytes)));
        }
        let text = String::from_utf8(bytes).ok()?;
        (!text.contains('\0')).then(|| Data::Text(text.into(), false))
    }
}

// Match the mobile archive budget. The index and members stay in memory. No entry
// name is ever used as a path on the phone or sent to the project file APIs.
fn zip_index(bytes: Vec<u8>) -> Option<Data> {
    if bytes.len() > ARCHIVE_LIMIT {
        return None;
    }
    let first = bytes.len().saturating_sub(22 + 65535);
    let end = (first..=bytes.len().checked_sub(22)?).rev().find(|&i| {
        bytes[i..].starts_with(b"PK\x05\x06")
            && usize::from(u16::from_le_bytes([bytes[i + 20], bytes[i + 21]]))
                == bytes.len() - i - 22
    })?;
    if u16::from_le_bytes([bytes[end + 10], bytes[end + 11]]) > 2048 {
        return None;
    }
    let budget = (bytes.len() * 200).min(ARCHIVE_LIMIT) as u64;
    let mut archive = Archive::new(std::io::Cursor::new(Arc::from(bytes))).ok()?;
    if archive.len() > 2048 {
        return None;
    }
    let mut entries = Vec::new();
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let file = archive.by_index_raw(index).ok()?;
        if file.is_dir() {
            continue;
        }
        if !file.is_file()
            || file.is_symlink()
            || !relative(file.name())
            || file.name().len() > 4096
        {
            return None;
        }
        total = total.checked_add(file.size())?;
        if total > budget {
            return None;
        }
        entries.push((index, file.name().to_owned()));
    }
    entries.sort_unstable_by(|a, b| a.1.cmp(&b.1));
    Some(Data::Zip(Arc::new(ZipBrowser { archive, entries })))
}
async fn archive_bytes(client: reqwest::Client, url: reqwest::Url) -> Option<Data> {
    let mut response = client.get(url).send().await.ok()?;
    if response.status() != reqwest::StatusCode::OK
        || response
            .content_length()
            .is_some_and(|n| n > ARCHIVE_LIMIT as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > ARCHIVE_LIMIT - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    tokio::task::spawn_blocking(move || zip_index(bytes))
        .await
        .ok()?
}
impl Request {
    pub(super) fn failed(self) -> Box<Reply> {
        Box::new(Reply {
            request: self,
            result: None,
        })
    }
    /// Files of a thread's folder, which a draft may not know about.
    fn of_thread(&self, shell: &Shell) -> bool {
        !self.operation.git()
            && shell.thread_in(&self.project, &self.root, self.worktree.as_deref())
    }
    fn decode(&self, v: &Value) -> Option<Data> {
        Some(match &self.operation {
            Operation::List(_) | Operation::Search(_) => {
                let mut entries = v["entries"]
                    .as_array()?
                    .iter()
                    .filter_map(|e| {
                        let path = e["path"].as_str()?;
                        if !relative(path) {
                            return None;
                        }
                        let directory = match e["kind"].as_str()? {
                            "directory" => true,
                            "file" => false,
                            _ => return None,
                        };
                        Some(Entry {
                            path: path.to_string(),
                            directory,
                            ignored: e["ignored"] == true,
                        })
                    })
                    .collect::<Vec<_>>();
                if matches!(self.operation, Operation::List(_)) {
                    entries.sort_by(|a, b| {
                        b.directory
                            .cmp(&a.directory)
                            .then_with(|| a.path.cmp(&b.path))
                    });
                }
                Data::Entries(entries, v["truncated"] == true)
            }
            Operation::File(path) if v["relativePath"] == *path => {
                Data::Text(v["contents"].as_str()?.into(), v["truncated"] == true)
            }
            Operation::Status => Data::Status(Status::parse(v)?),
            Operation::Run(Action::Pull, _) => Data::Completed,
            _ => return None,
        })
    }
}
struct Pending {
    request: Request,
    deadline: Instant,
    action_id: Option<String>,
    finished: bool,
}

pub(super) struct Calls {
    pending: HashMap<String, Pending>,
    base: Option<reqwest::Url>,
    downloads: FuturesUnordered<BoxFuture<'static, Box<Reply>>>,
    client: reqwest::Client,
    allowed: Option<(String, String, Action, String)>,
    worktrees: std::collections::HashSet<(String, u64, String)>,
}
impl Calls {
    pub(super) fn new(base: &str) -> Self {
        Self {
            worktrees: Default::default(),
            pending: HashMap::new(),
            base: reqwest::Url::parse(base).ok(),
            downloads: FuturesUnordered::new(),
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(20))
                .build()
                .expect("static asset client configuration"),
            allowed: None,
        }
    }
    pub(super) fn remember_refs(&mut self, reply: &branches::Reply) {
        let Ok(page) = &reply.result else { return };
        let r = &reply.request;
        if r.cursor.is_none() {
            self.worktrees.clear();
        }
        self.worktrees.extend(
            page.refs
                .iter()
                .filter_map(|b| Some((r.project.clone(), r.generation, b.worktree.clone()?))),
        );
    }
    fn drafts(&self, shell: &Shell, request: &Request) -> bool {
        shell.draft_project_root(&request.project) == Some(request.root.as_str())
            && request.worktree.as_ref().is_none_or(|path| {
                self.worktrees.contains(&(
                    request.project.clone(),
                    request.generation,
                    path.clone(),
                ))
            })
    }
    pub(super) fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        shell: &Shell,
        request: Request,
    ) -> Result<String, Box<Reply>> {
        let failed = || request.clone().failed();
        if !access.read
            || access.epoch != request.epoch
            || !(self.drafts(shell, &request) || request.of_thread(shell))
            || self.pending.len() + self.downloads.len() >= 8
            || (!request.operation.git() && !access.files_read)
        {
            return Err(failed());
        }
        let cwd = request.worktree.as_deref().unwrap_or(&request.root);
        let mut action_id = None;
        let write = matches!(request.operation, Operation::Run(..));
        let (id,frame)=match &request.operation {
            Operation::List(path) if path.is_empty() || relative(path) => rpc.request::<ListEntries>(&json!({"cwd":cwd,"directoryPath":path})),
            Operation::Search(query) if !query.trim().is_empty() && query.encode_utf16().count()<=256=>rpc.request::<rpc::ProjectsSearchEntries>(&json!({"cwd":cwd,"query":query,"limit":200})),
            Operation::Web(path) if web_entry(path)=>rpc.request::<rpc::AssetsCreateUrl>(&json!({"resource":{"_tag":"draft-workspace-file","cwd":cwd,"path":path}})),
            Operation::File(path) if relative(path) && (is_image(path) || path.to_ascii_lowercase().ends_with(".epub"))=>rpc.request::<rpc::AssetsCreateUrl>(&json!({"resource":{"_tag":"draft-workspace-file","cwd":cwd,"path":path}})),
            Operation::File(path) if relative(path) && document(path)=>rpc.request::<rpc::AssetsCreateUrl>(&json!({"resource":{"_tag":"draft-workspace-file","cwd":cwd,"path":path,"disposition":"attachment"}})),
            Operation::File(path) if relative(path)=>rpc.request::<rpc::ProjectsReadFile>(&json!({"cwd":cwd,"relativePath":path})),
            Operation::Status =>rpc.request::<rpc::VcsRefreshStatus>(&json!({"cwd":cwd})),
            Operation::Run(action,branch) if access.git_write && !self.pending.values().any(|p|matches!(p.request.operation,Operation::Run(..)))=>{
                if self.allowed.take()!=Some((request.project.clone(),cwd.into(),*action,branch.clone())){return Err(failed())}
                if *action==Action::Pull {rpc.request::<rpc::VcsPull>(&json!({"cwd":cwd}))}
                else{
                    action_id=Some(compose::new_id().map_err(|_|failed())?);
                    rpc.request::<rpc::GitRunStackedAction>(&json!({"actionId":action_id,"cwd":cwd,"action":action.tag(),"expectedBranch":branch,"projectId":request.project}))
                }
            }
            _=>return Err(failed()),
        }.map_err(|_|failed())?;
        self.pending.insert(
            id,
            Pending {
                request,
                deadline: Instant::now() + Duration::from_secs(if write { 300 } else { 30 }),
                action_id,
                finished: false,
            },
        );
        Ok(frame)
    }

    pub(super) fn receive(&mut self, event: &Event, shell: &Shell) -> Option<Box<Reply>> {
        let (id, value) = match event {
            Event::Item { request_id, value } => {
                let pending = self.pending.get_mut(request_id)?;
                if pending
                    .action_id
                    .as_deref()
                    .is_some_and(|id| value["actionId"] == id)
                {
                    match value["kind"].as_str() {
                        Some("action_finished") => pending.finished = value["result"].is_object(),
                        Some("action_failed") => pending.finished = false,
                        _ => {}
                    }
                }
                return None;
            }
            Event::Done { request_id, value } => (request_id, Some(value)),
            Event::Failed { request_id, .. } => (request_id, None),
            _ => return None,
        };
        let Pending {
            request,
            finished,
            action_id,
            ..
        } = self.pending.remove(id)?;
        let Some(value) = value.filter(|_| {
            shell.draft_project_root(&request.project) == Some(request.root.as_str())
                || request.of_thread(shell)
        }) else {
            return Some(request.failed());
        };
        if matches!(request.operation, Operation::Web(_)) {
            let result = self
                .base
                .as_ref()
                .and_then(|base| favicons::resolve(base, value["relativeUrl"].as_str()?))
                .map(Data::Asset);
            return Some(Box::new(Reply { request, result }));
        }
        if let Operation::File(path) = &request.operation
            && (is_image(path) || document(path))
        {
            let archive = path.to_ascii_lowercase().ends_with(".zip");
            let url = self
                .base
                .as_ref()
                .and_then(|base| favicons::resolve(base, value["relativeUrl"].as_str()?));
            if document(path) && !archive {
                return Some(Box::new(Reply {
                    request,
                    result: url.map(Data::Asset),
                }));
            }
            let client = self.client.clone();
            self.downloads.push(Box::pin(async move {
                let result = if let Some(url) = url {
                    if archive {
                        archive_bytes(client, url).await
                    } else {
                        let fallback = url.clone();
                        favicons::download::<1200>(client, url)
                            .await
                            .map(|i| Data::Image(Arc::new(i)))
                            .or(Some(Data::Asset(fallback)))
                    }
                } else {
                    None
                };
                Box::new(Reply { request, result })
            }));
            return None;
        }
        let result = if action_id.is_some() {
            finished.then_some(Data::Completed)
        } else {
            request.decode(value)
        };
        if matches!(request.operation, Operation::Status) {
            self.allowed = match &result {
                Some(Data::Status(Status {
                    branch,
                    quick: Quick::Run(action),
                    ..
                })) => Some((
                    request.project.clone(),
                    request
                        .worktree
                        .clone()
                        .unwrap_or_else(|| request.root.clone()),
                    *action,
                    branch.clone(),
                )),
                _ => None,
            };
        }
        Some(Box::new(Reply { request, result }))
    }

    pub(super) async fn next(&mut self) -> Box<Reply> {
        match self.downloads.next().await {
            Some(r) => r,
            None => std::future::pending().await,
        }
    }
    pub(super) fn expire(&mut self, now: Instant) -> Option<(String, Box<Reply>)> {
        let id = self
            .pending
            .iter()
            .find(|(_, p)| p.deadline <= now)?
            .0
            .clone();
        Some((id.clone(), self.pending.remove(&id)?.request.failed()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interactive_preview_requests_only_scoped_inline_html_and_keeps_source() {
        let (mut calls, mut rpc, shell, mut access) = fixture();
        let source = Operation::File("docs/Guide.HTML".into());
        let web = source.web_preview().unwrap();
        for path in ["../bad.html", "file.txt", "outside.html/../page.htm"] {
            assert!(Operation::File(path.into()).web_preview().is_none());
        }
        access.files_read = false;
        assert!(
            calls
                .start(&mut rpc, access, &shell, request(web.clone()))
                .is_err()
        );
        access.files_read = true;
        let frame = calls
            .start(&mut rpc, access, &shell, request(source))
            .ok()
            .unwrap();
        let frame: Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(frame["payload"]["relativePath"], "docs/Guide.HTML");
        for (path, valid) in [
            ("/api/assets/signed/Guide.HTML", true),
            ("https://elsewhere.test/Guide.HTML", false),
        ] {
            let frame = calls
                .start(&mut rpc, access, &shell, request(web.clone()))
                .ok()
                .unwrap();
            let frame: Value = serde_json::from_str(&frame).unwrap();
            assert_eq!(
                frame["payload"]["resource"],
                json!({"_tag":"draft-workspace-file","cwd":"/repo","path":"docs/Guide.HTML"})
            );
            let response = calls
                .receive(
                    &Event::Done {
                        request_id: frame["id"].as_str().unwrap().into(),
                        value: json!({"relativeUrl":path}),
                    },
                    &shell,
                )
                .unwrap();
            assert_eq!(matches!(response.result, Some(Data::Asset(_))), valid);
        }
    }
    #[test]
    fn previews_use_draft_assets_and_archive_names_never_become_paths() {
        let (mut calls, mut rpc, shell, mut access) = fixture();
        access.files_read = true;
        for path in ["report.pdf", "sound.mp3", "video.mov", "archive.ZIP"] {
            let frame = calls
                .start(
                    &mut rpc,
                    access,
                    &shell,
                    request(Operation::File(path.into())),
                )
                .ok()
                .unwrap();
            let frame: Value = serde_json::from_str(&frame).unwrap();
            assert_eq!(
                frame["payload"]["resource"],
                json!({"_tag":"draft-workspace-file","cwd":"/repo","path":path,"disposition":"attachment"})
            );
        }
        assert!(!document("page.html"));
        use std::io::{Cursor, Write};
        let archive = |path: &str| {
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"sample").unwrap();
            zip.finish().unwrap().into_inner()
        };
        assert!(zip_index(archive("../a.txt")).is_none());
        let mut bytes = archive("folder/note.txt");
        let Some(Data::Zip(zip)) = zip_index(bytes.clone()) else {
            panic!("ZIP expected");
        };
        assert_eq!(zip.entries[0].1, "folder/note.txt");
        assert!(matches!(zip.member(0),Some(Data::Text(s,false)) if &*s=="sample"));
        assert!(zip.member(99).is_none());
        bytes.pop();
        assert!(zip_index(bytes).is_none());
    }
    #[test]
    fn media_keeps_only_the_scoped_asset_route_for_range_playback() {
        let (mut calls, mut rpc, shell, mut access) = fixture();
        access.files_read = true;
        for (path, asset, valid) in [
            ("clip.mov", "/api/assets/signed/clip.mov", true),
            ("book.epub", "/api/assets/signed/book.epub", true),
            ("clip.mov", "https://other.test/clip.mov", false),
        ] {
            let frame = calls
                .start(
                    &mut rpc,
                    access,
                    &shell,
                    request(Operation::File(path.into())),
                )
                .ok()
                .unwrap();
            let id = serde_json::from_str::<Value>(&frame).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned();
            let result = calls
                .receive(
                    &Event::Done {
                        request_id: id,
                        value: json!({"relativeUrl":asset}),
                    },
                    &shell,
                )
                .unwrap()
                .result;
            assert_eq!(
                matches!(result,Some(Data::Asset(ref url)) if url.host_str()==Some("example.test")),
                valid
            );
        }
    }
    fn fixture() -> (Calls, Session, Shell, Access) {
        let mut shell = Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"Project","workspaceRoot":"/repo"}],"threads":[]}}));
        (
            Calls::new("https://example.test"),
            Session::new(),
            shell,
            Access {
                read: true,
                epoch: 2,
                ..Default::default()
            },
        )
    }
    fn request(operation: Operation) -> Request {
        Request {
            project: "p".into(),
            epoch: 2,
            root: "/repo".into(),
            worktree: None,
            sequence: 1,
            generation: 2,
            operation,
        }
    }
    fn status() -> Value {
        json!({"isRepo":true,"isDefaultRef":false,"hasPrimaryRemote":true,"hasUpstream":true,"refName":"topic","aheadCount":1,"behindCount":0,"hasWorkingTreeChanges":true})
    }
    #[test]
    fn draft_git_quick_action_guards_default_diverged_and_detached_branches() {
        let mut v = status();
        assert_eq!(
            Status::parse(&v).unwrap().quick,
            Quick::Run(Action::CommitPushPr)
        );
        v["isDefaultRef"] = json!(true);
        assert!(matches!(Status::parse(&v).unwrap().quick, Quick::Hint(_)));
        v["behindCount"] = json!(2);
        assert_eq!(Status::parse(&v).unwrap().quick, Quick::Run(Action::Commit));
        v["hasWorkingTreeChanges"] = json!(false);
        assert!(matches!(Status::parse(&v).unwrap().quick, Quick::Hint(_)));
        v["aheadCount"] = json!(0);
        assert_eq!(Status::parse(&v).unwrap().quick, Quick::Run(Action::Pull));
        v["refName"] = Value::Null;
        assert!(matches!(Status::parse(&v).unwrap().quick, Quick::Hint(_)));
    }
    #[test]
    fn git_write_requires_recent_status_write_scope_and_finished_event() {
        let (mut calls, mut rpc, shell, mut access) = fixture();
        let run = || request(Operation::Run(Action::CommitPushPr, "topic".into()));
        assert!(calls.start(&mut rpc, access, &shell, run()).is_err());
        let frame = calls
            .start(&mut rpc, access, &shell, request(Operation::Status))
            .ok()
            .unwrap();
        let frame: Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(frame["tag"], "vcs.refreshStatus");
        calls
            .receive(
                &Event::Done {
                    request_id: frame["id"].as_str().unwrap().into(),
                    value: status(),
                },
                &shell,
            )
            .unwrap();
        assert!(calls.start(&mut rpc, access, &shell, run()).is_err());
        access.git_write = true;
        let frame = calls.start(&mut rpc, access, &shell, run()).ok().unwrap();
        let frame: Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(frame["tag"], "git.runStackedAction");
        assert_eq!(frame["payload"]["expectedBranch"], "topic");
        assert_eq!(frame["payload"]["action"], "commit_push_pr");
        assert_eq!(frame["payload"]["cwd"], "/repo");
        let id = frame["id"].as_str().unwrap();
        calls.receive(&Event::Item{request_id:id.into(),value:json!({"kind":"action_finished","actionId":frame["payload"]["actionId"],"result":{}})},&shell);
        assert!(matches!(
            calls
                .receive(
                    &Event::Done {
                        request_id: id.into(),
                        value: Value::Null
                    },
                    &shell
                )
                .unwrap()
                .result,
            Some(Data::Completed)
        ));
        assert!(calls.start(&mut rpc, access, &shell, run()).is_err());
    }
    #[test]
    fn browse_requires_scope_and_rejects_foreign_paths() {
        let (mut calls, mut rpc, shell, mut access) = fixture();
        let tree = request(Operation::List("src".into()));
        assert!(calls.start(&mut rpc, access, &shell, tree.clone()).is_err());
        access.files_read = true;
        for path in ["../other", "/other", "c:/other"] {
            assert!(
                calls
                    .start(
                        &mut rpc,
                        access,
                        &shell,
                        request(Operation::File(path.into()))
                    )
                    .is_err()
            );
        }
        assert!(
            calls
                .start(
                    &mut rpc,
                    access,
                    &shell,
                    Request {
                        worktree: Some("/other".into()),
                        ..tree.clone()
                    }
                )
                .is_err()
        );
        let frame = calls.start(&mut rpc, access, &shell, tree).ok().unwrap();
        let frame: Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(frame["tag"], "projects.listEntries");
        assert_eq!(
            frame["payload"],
            json!({"cwd":"/repo","directoryPath":"src"})
        );
        let event = Event::Done {
            request_id: frame["id"].as_str().unwrap().into(),
            value: json!({"entries":[{"path":"src/lib.rs","kind":"file"},{"path":"../x","kind":"file"},{"path":"src/net","kind":"directory"}],"truncated":false}),
        };
        let Some(Data::Entries(entries, false)) = calls.receive(&event, &shell).unwrap().result
        else {
            panic!()
        };
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "src/net");
        assert!(entries[0].directory);
        let file = request(Operation::File("src/lib.rs".into()));
        assert!(
            file.decode(&json!({"relativePath":"other","contents":"x"}))
                .is_none()
        );
        assert!(matches!(
            file.decode(&json!({"relativePath":"src/lib.rs","contents":"x","truncated":true})),
            Some(Data::Text(_, true))
        ));
    }
}
