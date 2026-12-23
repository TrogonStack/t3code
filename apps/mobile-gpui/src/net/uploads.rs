//! Pending attachment ids belong to one connection. Draft edits reconcile by file identity,
//! so a send joins active uploads and a removal drops that file's HTTP body immediately.
use super::*;
use futures_util::future::BoxFuture;
use std::{path::PathBuf, sync::Arc};

pub const ONLY_FILES: &str = "[User attached one or more files without additional text. Respond using the conversation context and the attached files.]";

/// What a thread is called when its first message has files and no words.
pub fn title<'a>(mut files: impl Iterator<Item = &'a Arc<Picked>> + Clone) -> String {
    match files.clone().filter(|file| file.image()).count() {
        0 => files.next().map_or_else(String::new, |file| {
            crate::compose::title(&format!("File: {}", file.name))
        }),
        1 => "Attached image".into(),
        _ => "Attached images".into(),
    }
}
const MIB: u64 = 1024 * 1024;

pub struct Picked {
    pub reference: Option<String>,
    pub name: String,
    pub mime: String,
    pub path: PathBuf,
    pub size: u64,
    pub is_pasted_text: bool,
}

impl Drop for Picked {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Picked {
    pub fn image(&self) -> bool {
        self.size <= 10 * MIB
            && matches!(
                self.mime.as_str(),
                "image/png" | "image/jpeg" | "image/gif" | "image/webp"
            )
    }

    fn metadata(&self) -> Value {
        json!({"type":if self.image(){"image"}else{"file"},"name":self.name,"mimeType":self.mime,"sizeBytes":self.size})
    }
}

pub type Files = Vec<Arc<Picked>>;
pub fn validate(files: &Files, limit: u64) -> Result<(), &'static str> {
    if files.len() > 100 {
        return Err("Too many attachments");
    }
    let mut images = 0;
    for f in files {
        if f.name.trim().is_empty()
            || f.name.encode_utf16().count() > 255
            || f.mime.is_empty()
            || f.mime.len() > 100
            || f.size == 0
        {
            return Err("Could not attach file");
        }
        if f.image() {
            images += f.size;
        } else if limit == 0 {
            return Err("This server does not support file attachments.");
        } else if f.size > limit.min(50 * MIB) {
            return Err("File exceeds the upload limit.");
        }
    }
    if images > 80 * MIB {
        return Err("Images can total up to 80 MiB per message.");
    }
    Ok(())
}

fn signed(value: &Value) -> Option<(&str, &str)> {
    let path = value["relativeUrl"].as_str()?;
    let key = path.strip_prefix("/api/attachments/upload/")?;
    let id = value["attachmentId"].as_str()?;
    let safe = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    if id.is_empty()
        || id.len() > 128
        || !id.bytes().all(safe)
        || path.len() > 4096
        || matches!(key, "" | "." | "..")
        || !key.bytes().all(|b| safe(b) || b == b'.')
    {
        return None;
    }
    Some((id, path))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Uploading(u8),
    Ready,
    Failed,
}

pub struct Sync {
    pub epoch: u64,
    pub project: String,
    pub files: Files,
    pub retry: Option<Arc<Picked>>,
}

pub struct Change {
    pub epoch: u64,
    pub file: Arc<Picked>,
    pub status: Status,
}

struct Progress {
    owner: Owner,
    epoch: u64,
    updates: Sender<(Owner, Update)>,
}

impl Progress {
    fn notify(&self, file: &Arc<Picked>, status: Status) {
        let _ = self.updates.try_send((
            self.owner,
            Update::Upload(Change {
                epoch: self.epoch,
                file: file.clone(),
                status,
            }),
        ));
    }
}

async fn post(url: String, file: Arc<Picked>, progress: Progress) -> bool {
    use tokio::io::AsyncReadExt;
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(300))
        .build()
    else {
        return false;
    };
    let Ok(source) = tokio::fs::File::open(&file.path).await else {
        return false;
    };
    let size = file.size;
    if !source
        .metadata()
        .await
        .is_ok_and(|m| m.is_file() && m.len() == size)
    {
        return false;
    }
    let mime = file.mime.clone();
    let stream =
        futures_util::stream::try_unfold((source, file, 0u64), move |(mut source, file, sent)| {
            let progress = &progress;
            let before = sent * 100 / size;
            // Bound UI updates for large files without losing cancellation when a draft is removed.
            if sent != 0 && before < 100 && before != (sent.saturating_sub(65536) * 100 / size) {
                progress.notify(&file, Status::Uploading(before as u8));
            }
            async move {
                if sent == size {
                    return Ok::<_, std::io::Error>(None);
                }
                let mut bytes = vec![0; (size - sent).min(65536) as usize];
                source.read_exact(&mut bytes).await?;
                let len = bytes.len() as u64;
                Ok(Some((bytes, (source, file, sent + len))))
            }
        });
    client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, mime)
        .header(reqwest::header::CONTENT_LENGTH, size)
        .body(reqwest::Body::wrap_stream(stream))
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
}

enum Phase {
    Pending,
    Verify,
    Minting(String, Instant),
    Checking(String, Instant),
    Posting(BoxFuture<'static, bool>),
    Ready,
    Failed,
}

struct Job {
    file: Arc<Picked>,
    id: Option<String>,
    phase: Phase,
    notified: Option<Status>,
}

impl Job {
    fn deadline(&self) -> Option<Instant> {
        match self.phase {
            Phase::Minting(_, t) | Phase::Checking(_, t) => Some(t),
            _ => None,
        }
    }
    fn cancel(&mut self, rpc: &mut Session, frames: &mut Vec<String>) {
        if let Phase::Minting(id, _) | Phase::Checking(id, _) = &self.phase {
            frames.push(rpc.interrupt(id));
        }
        if let Some(attachment_id) = self.id.take()
            && let Ok((_, frame)) =
                rpc.request::<rpc::AttachmentsDelete>(&json!({"attachmentId":attachment_id}))
        {
            frames.push(frame);
        }
    }
    fn start(&mut self, rpc: &mut Session, frames: &mut Vec<String>) {
        let until = Instant::now() + Duration::from_secs(25);
        if matches!(self.phase, Phase::Verify) {
            let result = rpc.request::<rpc::AssetsCreateUrl>(
                &json!({"resource":{"_tag":"attachment","attachmentId":self.id}}),
            );
            self.phase = match result {
                Ok((request, frame)) => {
                    frames.push(frame);
                    Phase::Checking(request, until)
                }
                Err(_) => Phase::Failed,
            };
        } else {
            self.phase = match rpc.request::<rpc::AttachmentsCreateUploadUrl>(&self.file.metadata())
            {
                Ok((request, frame)) => {
                    frames.push(frame);
                    Phase::Minting(request, until)
                }
                Err(_) => Phase::Failed,
            };
        }
    }
}

pub(super) enum Submission {
    Launch {
        ticket: Option<Box<crate::outbox::Ticket>>,
        plan: compose::Plan,
        model: compose::Model,
        options: Box<compose::LaunchOptions>,
    },
    Reply {
        id: String,
        queue: bool,
        fresh: bool,
        compact: bool,
        text: String,
        context: Vec<Value>,
        model: Option<compose::Model>,
        ticket: Option<Box<crate::outbox::Ticket>>,
    },
}

#[derive(Default)]
pub(super) struct Queue {
    jobs: Vec<Job>,
    submission: Option<Submission>,
    dirty: bool,
}

impl Queue {
    pub fn sending(&self) -> bool {
        self.submission.is_some()
    }

    fn reconcile(
        &mut self,
        files: Files,
        retry: Option<&Arc<Picked>>,
        rpc: &mut Session,
    ) -> Vec<String> {
        let mut frames = vec![];
        let mut previous = std::mem::take(&mut self.jobs);
        for file in files {
            let job = if let Some(i) = previous.iter().position(|j| Arc::ptr_eq(&j.file, &file)) {
                let mut job = previous.swap_remove(i);
                if retry.is_some_and(|r| Arc::ptr_eq(r, &file))
                    && matches!(job.phase, Phase::Failed)
                {
                    job.cancel(rpc, &mut frames);
                    job.phase = Phase::Pending;
                }
                job
            } else {
                Job {
                    file,
                    id: None,
                    phase: Phase::Pending,
                    notified: None,
                }
            };
            self.jobs.push(job);
        }
        for mut job in previous {
            job.cancel(rpc, &mut frames);
        }
        self.dirty = true;
        frames
    }

    pub fn sync(
        &mut self,
        request: Sync,
        access: Access,
        shell: &Shell,
        limit: u64,
        rpc: &mut Session,
        link: &Link,
    ) -> Vec<String> {
        if self.sending() || request.epoch != access.epoch {
            return vec![];
        }
        if !request.files.is_empty()
            && (!access.read
                || !access.operate
                || !shell.has_project(&request.project)
                || validate(&request.files, limit).is_err())
        {
            for file in request.files {
                let _ = link.updates.try_send((
                    link.owner,
                    Update::Upload(Change {
                        epoch: access.epoch,
                        file,
                        status: Status::Failed,
                    }),
                ));
            }
            return self.reconcile(vec![], None, rpc);
        }
        self.reconcile(request.files, request.retry.as_ref(), rpc)
    }

    pub fn submit(
        &mut self,
        rpc: &mut Session,
        files: Files,
        submission: Submission,
    ) -> Vec<String> {
        let frames = self.reconcile(files, None, rpc);
        for job in &mut self.jobs {
            if matches!(job.phase, Phase::Ready) {
                job.phase = Phase::Verify;
            }
        }
        self.submission = Some(submission);
        frames
    }

    pub fn receive(&mut self, event: &Event, base: &str, link: &Link, epoch: u64) -> bool {
        let (req, result) = match event {
            Event::Done { request_id, value } => (request_id, Ok(value)),
            Event::Failed {
                request_id, error, ..
            } => (request_id, Err(error.as_ref())),
            _ => return false,
        };
        let Some(job) = self
            .jobs
            .iter_mut()
            .find(|j| matches!(&j.phase,Phase::Checking(id,_) | Phase::Minting(id,_) if id==req))
        else {
            return false;
        };
        job.phase = if matches!(job.phase, Phase::Checking(..)) {
            match result {
                Ok(_) => Phase::Ready,
                Err(Some(error)) if error["_tag"] == "AssetAttachmentNotFoundError" => {
                    job.id = None;
                    Phase::Pending
                }
                _ => Phase::Failed,
            }
        } else if let Some((id, path)) = result.ok().and_then(signed) {
            job.id = Some(id.to_owned());
            let progress = Progress {
                owner: link.owner,
                epoch,
                updates: link.updates.clone(),
            };
            Phase::Posting(Box::pin(post(
                format!("{}{path}", base.trim_end_matches('/')),
                job.file.clone(),
                progress,
            )))
        } else {
            Phase::Failed
        };
        self.dirty = true;
        true
    }

    pub async fn next(&mut self) {
        let deadline = self.jobs.iter().filter_map(Job::deadline).min();
        tokio::select! {
            (index,ok) = std::future::poll_fn(|cx| {
                for (i,job) in self.jobs.iter_mut().enumerate(){
                    if let Phase::Posting(f)=&mut job.phase && let std::task::Poll::Ready(ok)=f.as_mut().poll(cx) {
                        return std::task::Poll::Ready((i,ok));
                    }
                }
                std::task::Poll::Pending
            }) => self.jobs[index].phase=if ok {Phase::Ready}else{Phase::Failed},
            _ = async {if let Some(t)=deadline{sleep_until(t).await}else{std::future::pending().await}} => {
                for job in &mut self.jobs{
                    if job.deadline().is_some_and(|t| t<=Instant::now()){job.phase=Phase::Failed;}
                }
            }
        }
        self.dirty = true;
    }
}

impl Queue {
    fn advance(&mut self, rpc: &mut Session, link: &Link, epoch: u64) -> Vec<String> {
        let mut frames = vec![];
        if !std::mem::take(&mut self.dirty) {
            return frames;
        }
        let progress = Progress {
            owner: link.owner,
            epoch,
            updates: link.updates.clone(),
        };
        let mut active = self
            .jobs
            .iter()
            .filter(|j| {
                matches!(
                    j.phase,
                    Phase::Posting(_) | Phase::Minting(..) | Phase::Checking(..)
                )
            })
            .count();
        for job in &mut self.jobs {
            if active < 3 && matches!(job.phase, Phase::Pending | Phase::Verify) {
                job.start(rpc, &mut frames);
                active += 1;
            }
            let status = match job.phase {
                Phase::Ready => Status::Ready,
                Phase::Failed => {
                    job.cancel(rpc, &mut frames);
                    Status::Failed
                }
                Phase::Verify | Phase::Checking(..) => Status::Ready,
                _ => Status::Uploading(0),
            };
            if job.notified != Some(status) {
                job.notified = Some(status);
                progress.notify(&job.file, status);
            }
        }
        frames
    }
}

impl Calls {
    pub(super) fn drive_edit(
        &mut self,
        rpc: &mut Session,
        shell: &Shell,
        link: &Link,
        access: Access,
        open: Option<&OpenThread>,
    ) -> Vec<String> {
        let Some(request) = self.edit_request.as_ref() else {
            return vec![];
        };
        let valid = open
            .is_some_and(|thread| thread.id == request.thread && thread.queue.accepts(request))
            && link.selected.as_ref() == Some(&request.thread)
            && access.epoch == request.epoch
            && access.read
            && access.operate
            && !request.reply.is_closed()
            && shell.message_running(&request.thread).is_some()
            && self.write.is_none()
            && self.control.is_none();
        let edited = match &request.action {
            queue::Action::Edit(edit) => edit.model.as_ref(),
            _ => None,
        };
        let gone = edited.is_some_and(|model| {
            !self.offers(shell.project_of(&request.thread).unwrap_or_default(), model)
        });
        let queue = &mut self.edit_upload;
        if !valid
            || queue
                .jobs
                .iter()
                .any(|job| matches!(job.phase, Phase::Failed))
        {
            self.edit_request = None;
            return queue.reconcile(vec![], None, rpc);
        }
        if !queue
            .jobs
            .iter()
            .all(|job| matches!(job.phase, Phase::Ready))
        {
            return queue.advance(rpc, link, access.epoch);
        }
        let mut request = self.edit_request.take().unwrap();
        let uploaded = || {
            queue
                .jobs
                .iter()
                .map(|job| {
                    let mut meta = job.file.metadata();
                    meta["id"] = json!(job.id);
                    meta
                })
                .collect()
        };
        if let queue::Action::Answer(_, requests::Answer::Submit(answer)) = &mut request.action {
            answer.uploaded = uploaded();
        }
        if let queue::Action::Edit(edit) = &mut request.action {
            if gone || validate(&edit.files, self.file_limit).is_err() {
                return queue.reconcile(vec![], None, rpc);
            }
            edit.uploaded = uploaded();
        }
        if let Some((id, frame)) =
            open.and_then(|thread| thread.control(rpc, shell, access, &request))
        {
            queue.jobs.clear();
            self.control = Some((id, Instant::now() + Duration::from_secs(30), request.reply));
            vec![frame]
        } else {
            queue.reconcile(vec![], None, rpc)
        }
    }

    pub(super) fn begin_edit(&mut self, request: queue::Request, rpc: &mut Session) -> Vec<String> {
        let files = match &request.action {
            queue::Action::Edit(edit) => {
                if validate(&edit.files, self.file_limit).is_err() {
                    return vec![];
                }
                edit.files.clone()
            }
            queue::Action::Answer(_, requests::Answer::Submit(answer)) => {
                let files = answer.all_files();
                if validate(&files, self.file_limit).is_err() {
                    return vec![];
                }
                files
            }
            _ => vec![],
        };
        self.edit_request = Some(request);
        self.edit_upload.reconcile(files, None, rpc)
    }

    pub(super) fn drive_uploads(
        &mut self,
        rpc: &mut Session,
        shell: &Shell,
        link: &Link,
        epoch: u64,
    ) -> Vec<String> {
        let queue = &mut self.upload;
        let mut frames = queue.advance(rpc, link, epoch);
        if queue.sending() {
            if queue
                .jobs
                .iter()
                .any(|job| matches!(job.phase, Phase::Failed))
            {
                queue.submission = None;
                let _ = link.updates.try_send((
                    link.owner,
                    Update::Sent(Err("Retry or remove the failed attachment".into())),
                ));
            } else if queue.jobs.iter().all(|j| matches!(j.phase, Phase::Ready)) {
                let submit = queue.submission.take().unwrap();
                match self.send_uploaded(submit, rpc, shell, link.selected.as_deref()) {
                    Ok(frame) => frames.push(frame),
                    Err(e) => {
                        let _ = link.updates.try_send((link.owner, Update::Sent(Err(e))));
                    }
                }
            }
        }
        frames
    }

    fn send_uploaded(
        &mut self,
        delivery: Submission,
        rpc: &mut Session,
        shell: &Shell,
        selected: Option<&str>,
    ) -> Result<String, String> {
        validate(
            &self.upload.jobs.iter().map(|j| j.file.clone()).collect(),
            self.file_limit,
        )?;
        let attachments = Value::Array(
            self.upload
                .jobs
                .iter()
                .map(|job| {
                    let mut meta = job.file.metadata();
                    meta["id"] = json!(job.id);
                    if job.file.is_pasted_text {
                        meta["source"] = json!({"_tag":"pasted-text"});
                    }
                    meta
                })
                .collect(),
        );
        let (mut plan, mut records, ticket, launch, compact) = match delivery {
            Submission::Launch {
                mut plan,
                model,
                options,
                ticket,
            } => {
                let project = plan.payload["projectId"].as_str().unwrap_or_default();
                if !shell.has_project(project)
                    || !self.offers(project, &model)
                    || !self
                        .thread_controls
                        .allows_launch(project, &model, &options)
                {
                    return Err("Choose an available project and model.".into());
                }
                let message = &mut plan.payload["initialMessage"];
                message["attachments"] = attachments;
                let records = crate::composer_context::retained(
                    message["text"].as_str().unwrap_or_default(),
                    &options.context,
                );
                (plan, records, ticket, true, false)
            }
            Submission::Reply {
                id,
                queue,
                fresh,
                compact,
                text,
                context,
                model,
                ticket,
            } => {
                // The turn can end or the user can leave while an upload is in flight.
                let running = shell
                    .message_running(&id)
                    .filter(|_| ticket.is_some() || selected == Some(id.as_str()))
                    .ok_or("This thread is no longer available for messages.")?;
                let mut plan = compose::reply(&id, running, queue, &text)?;
                if let Some(model) = model {
                    plan.payload["modelSelection"] = model.selection();
                }
                plan.payload["attachments"] = attachments;
                if fresh {
                    plan.payload["freshContext"] = json!(true);
                }
                if text == ONLY_FILES {
                    let files = self.upload.jobs.iter().map(|job| &job.file);
                    plan.payload["titleSeed"] = json!(title(files));
                }
                (plan, context, ticket, false, compact)
            }
        };
        for job in &self.upload.jobs {
            if let Some(id) = &job.file.reference {
                let kind = if job.file.image() { "image" } else { "file" };
                records.push(json!({"kind":kind,"version":1,"contextId":id,"attachmentId":job.id,
                    "label":crate::composer_context::label(&job.file.name,kind),"name":job.file.name,"sizeBytes":job.file.size,"mimeType":job.file.mime}));
            }
        }
        crate::composer_context::bind(&mut plan.payload, records)?;
        if let Some(ticket) = ticket {
            ticket.dispatch(&mut plan)?;
        }
        let ((request_id, frame), held) = if launch {
            (
                rpc.request::<rpc::OrchestrationLaunchThread>(&plan.payload)?,
                None,
            )
        } else {
            request_reply(rpc, &mut plan.payload, compact)?
        };
        // Once dispatched the server may own these ids, even if the acknowledgement is lost.
        self.upload.jobs.clear();
        self.write = Some(Write {
            request_id,
            launched: launch.then_some(plan.thread_id),
            held,
            deadline: Instant::now() + Duration::from_secs(30),
        });
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn launch_waits_for_signed_upload_and_keeps_bytes_off_the_socket() {
        let config = json!({"providers":[{"instanceId":"example","status":"ready","enabled":true,
            "models":[{"slug":"model"}],"supportedRuntimeModes":["approval-required"]}]});
        let mut calls = Calls {
            models: compose::models(&config),
            thread_controls: crate::thread_controls::Values::decode(&config),
            ..Calls::default()
        };
        let mut shell = Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"P"}],"threads":[]}}));
        let mut rpc = Session::new();
        let dest = Destination::New {
            ticket: None,
            project: "p".into(),
            model: calls.models[0].clone(),
            options: Default::default(),
            files: vec![Arc::new(Picked {
                reference: None,
                name: "a.png".into(),
                mime: "image/png".into(),
                size: 10,
                path: PathBuf::new(),
                is_pasted_text: false,
            })],
        };
        let link = link();
        let Destination::New { ref files, .. } = dest else {
            unreachable!()
        };
        let access = Access {
            read: true,
            operate: true,
            ..Default::default()
        };
        let sync = Sync {
            epoch: 0,
            project: "p".into(),
            files: files.clone(),
            retry: None,
        };
        assert!(
            calls
                .upload
                .sync(sync, access, &shell, 0, &mut rpc, &link)
                .is_empty()
        );
        let frames = calls.drive_uploads(&mut rpc, &shell, &link, 0);
        assert_eq!(frames.len(), 1);
        let mint: Value = serde_json::from_str(&frames[0]).unwrap();
        let frame = calls
            .send(
                &mut rpc,
                &shell,
                Access {
                    read: true,
                    operate: true,
                    ..Default::default()
                },
                None,
                dest,
                "",
            )
            .unwrap();
        assert!(frame.is_empty());
        assert!(calls.drive_uploads(&mut rpc, &shell, &link, 0).is_empty());
        assert_eq!(mint["tag"], "attachments.createUploadUrl");
        assert!(calls.write.is_none());
        let event = Event::Done {
            request_id: mint["id"].as_str().unwrap().into(),
            value: json!({"attachmentId":"example","relativeUrl":"/api/attachments/upload/example"}),
        };
        assert!(
            calls
                .upload
                .receive(&event, "https://example.invalid", &link, 0)
        );
        assert!(matches!(calls.upload.jobs[0].phase, Phase::Posting(_)));
        calls.upload.jobs[0].phase = Phase::Posting(Box::pin(async { true }));
        calls.upload.next().await;
        let launch = calls.drive_uploads(&mut rpc, &shell, &link, 0);
        let launch: Value = serde_json::from_str(&launch[0]).unwrap();
        let message = &launch["payload"]["initialMessage"];
        assert_eq!(message["text"], ONLY_FILES);
        assert_eq!(
            message["attachments"],
            json!([{"id":"example","type":"image","mimeType":"image/png","name":"a.png","sizeBytes":10}])
        );
        assert!(calls.write.is_some());
    }
    fn link() -> Link {
        Link {
            owner: 1,
            cmds: async_channel::unbounded().1,
            updates: async_channel::unbounded().0,
            selected: None,
        }
    }

    #[test]
    fn queued_attachment_waits_for_upload_and_dispatch_ack_without_consuming_reply() {
        let mut shell = Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{"threads":[{"id":"t"}]}}));
        let mut open = OpenThread {
            id: "t".into(),
            request_id: "sub".into(),
            state: ThreadState::default(),
            queue: Default::default(),
            detail: Default::default(),
        };
        let state = open
            .queue
            .apply(
                &json!({"kind":"snapshot","snapshotSequence":1,"projection":{
                    "runs":[{"id":"q","userMessageId":"m","status":"queued","ordinal":1}],
                    "messages":[{"id":"m","role":"user","text":"first","attachments":[]}]
                }}),
            )
            .unwrap();
        let mut link = link();
        link.selected = Some("t".into());
        let file = Arc::new(Picked {
            reference: None,
            name: "photo.png".into(),
            mime: "image/png".into(),
            size: 5,
            path: PathBuf::new(),
            is_pasted_text: false,
        });
        let mut calls = Calls::default();
        let mut rpc = Session::new();
        let access = Access {
            read: true,
            operate: true,
            epoch: 2,
            ..Default::default()
        };
        let (reply, rx) = async_channel::bounded(1);
        let request = queue::Request {
            thread: "t".into(),
            epoch: 2,
            state,
            reply,
            action: queue::Action::Edit(queue::Edit {
                id: "q".into(),
                text: "second".into(),
                files: vec![file],
                ..Default::default()
            }),
        };
        calls.begin_edit(request, &mut rpc);
        let mint = calls.drive_edit(&mut rpc, &shell, &link, access, Some(&open));
        assert_eq!(mint.len(), 1);
        assert!(calls.control.is_none());
        calls.edit_upload.jobs[0].phase = Phase::Ready;
        calls.edit_upload.jobs[0].id = Some("newfile".into());
        let frames = calls.drive_edit(&mut rpc, &shell, &link, access, Some(&open));
        let frame: Value = serde_json::from_str(&frames[0]).unwrap();
        assert_eq!(frame["payload"]["type"], "queued-run.edit");
        assert_eq!(frame["payload"]["attachments"][0]["id"], "newfile");
        assert!(rx.is_empty());
        let id = calls.control.as_ref().unwrap().0.clone();
        assert!(calls.complete(&id, Ok(&json!({"sequence":3}))).is_none());
        assert_eq!(rx.try_recv(), Ok(true));
        assert!(calls.write.is_none());
    }

    #[test]
    fn rich_follow_up_rechecks_selection_and_running_turn_after_upload() {
        let mut shell = Shell::default();
        shell.set_environment_id("local".into());
        shell.apply(
            &json!({"kind":"snapshot","snapshot":{"threads":[{"id":"t","activeRunId":"run"}]}}),
        );
        let access = Access {
            read: true,
            operate: true,
            ..Default::default()
        };
        let mut rpc = Session::new();
        let mut calls = Calls::default();
        let mut link = link();
        let file = Arc::new(Picked {
            reference: Some("img".into()),
            name: "a.png".into(),
            mime: "image/png".into(),
            size: 10,
            path: PathBuf::new(),
            is_pasted_text: false,
        });
        let text = "[Thread](t3-context://v1/thread/ref) ![a.png](t3-context://v1/image/img)";
        let destination = |env: &str| Destination::Reply {
            id: "t".into(),
            queue: true,
            fresh: false,
            compact: false,
            files: vec![file.clone()],
            model: None,
            runtime: None,
            ticket: None,
            context: vec![
                json!({"kind":"thread","contextId":"ref","environmentId":env,"threadId":"other","version":1,"label":"Thread"}),
            ],
        };
        assert!(
            calls
                .send(
                    &mut rpc,
                    &shell,
                    access,
                    Some("t"),
                    destination("other"),
                    text
                )
                .is_err()
        );
        assert!(calls.upload.jobs.is_empty());
        for (selected, running) in [("other", true), ("t", true), ("t", false)] {
            link.selected = Some(selected.into());
            calls
                .send(
                    &mut rpc,
                    &shell,
                    access,
                    Some("t"),
                    destination("local"),
                    text,
                )
                .unwrap();
            if !running {
                shell.apply(&json!({"kind":"snapshot","snapshot":{"threads":[{"id":"t"}]}}));
            }
            calls.upload.jobs[0].id = Some("uploaded".into());
            calls.upload.jobs[0].phase = Phase::Ready;
            let frames = calls.drive_uploads(&mut rpc, &shell, &link, 0);
            if selected != "t" {
                assert!(frames.is_empty());
                assert!(calls.write.is_none());
                continue;
            }
            assert_eq!(frames.len(), 1);
            let frame: Value = serde_json::from_str(&frames[0]).unwrap();
            assert_eq!(frame["tag"], "orchestration.dispatchCommand");
            let message = &frame["payload"];
            assert!(message.get("initialMessage").is_none());
            assert_eq!(message["threadId"], "t");
            assert_eq!(message["attachments"][0]["id"], "uploaded");
            assert_eq!(message["context"]["records"][0]["contextId"], "ref");
            assert_eq!(message["context"]["records"][1]["attachmentId"], "uploaded");
            if running {
                assert_eq!(message["dispatchMode"]["type"], "queue_after_active");
                assert!(message.get("deliveryIntent").is_none());
            } else {
                assert_eq!(message["dispatchMode"]["type"], "start_immediately");
                assert_eq!(message["deliveryIntent"], "auto");
            }
            assert!(calls.write.take().unwrap().launched.is_none());
            assert!(calls.upload.jobs.is_empty());
        }
    }

    #[test]
    fn bounded_uploads_keep_siblings_on_retry_and_delete_on_removal() {
        let mut rpc = Session::new();
        let mut calls = Calls::default();
        let shell = Shell::default();
        let link = link();
        let files: Files = (0..4)
            .map(|i| {
                Arc::new(Picked {
                    reference: None,
                    name: format!("{i}.png"),
                    mime: "image/png".into(),
                    size: 10,
                    path: PathBuf::new(),
                    is_pasted_text: false,
                })
            })
            .collect();
        calls.upload.reconcile(files.clone(), None, &mut rpc);
        assert_eq!(calls.drive_uploads(&mut rpc, &shell, &link, 0).len(), 3);
        let Phase::Minting(id, _) = &calls.upload.jobs[0].phase else {
            panic!("waiting for URL")
        };
        let failure = Event::Failed {
            request_id: id.clone(),
            message: "refused".into(),
            error: None,
        };
        assert!(
            calls
                .upload
                .receive(&failure, "https://example.invalid", &link, 0)
        );
        assert_eq!(calls.drive_uploads(&mut rpc, &shell, &link, 0).len(), 1);
        assert!(matches!(calls.upload.jobs[0].phase, Phase::Failed));
        calls
            .upload
            .reconcile(files.clone(), Some(&files[0]), &mut rpc);
        assert!(calls.drive_uploads(&mut rpc, &shell, &link, 0).is_empty());
        calls.upload.jobs[1].phase = Phase::Ready;
        calls.upload.jobs[1].id = Some("example".into());
        let mut retained = files.clone();
        retained.remove(1);
        let cleanup = calls.upload.reconcile(retained, None, &mut rpc);
        assert_eq!(cleanup.len(), 1);
        let delete: Value = serde_json::from_str(&cleanup[0]).unwrap();
        assert_eq!(delete["tag"], "attachments.delete");
        assert_eq!(delete["payload"]["attachmentId"], "example");
        assert_eq!(calls.drive_uploads(&mut rpc, &shell, &link, 0).len(), 1);
        assert!(matches!(calls.upload.jobs[0].phase, Phase::Minting(..)));
    }

    #[test]
    fn upload_target_cannot_leave_the_paired_route() {
        for path in [
            "https://other.test",
            "//other.test",
            "/api/attachments/upload/..",
            "/api/attachments/upload/%2f",
            "/api/attachments/upload/abcd?redirect",
        ] {
            assert!(signed(&json!({"relativeUrl":path,"attachmentId":"a"})).is_none());
        }
        assert!(
            signed(&json!({"relativeUrl":"/api/attachments/upload/abc.def","attachmentId":"a"}))
                .is_some()
        );
    }
    #[test]
    fn attachment_limits_and_image_only_support() {
        let file = |mime: &str, size| {
            Arc::new(Picked {
                reference: None,
                name: "sample".into(),
                mime: mime.into(),
                size,
                path: PathBuf::new(),
                is_pasted_text: false,
            })
        };
        let image = file("image/png", 10 * MIB);
        assert!(validate(&vec![image.clone(); 8], 0).is_ok());
        assert!(validate(&vec![image; 9], 0).is_err());
        assert!(validate(&vec![file("image/png", 11 * MIB)], 50 * MIB).is_ok());
        assert!(validate(&vec![file("text/plain", 51 * MIB)], 2048 * MIB).is_err());
        let doc = file("text/plain", 5);
        assert!(validate(&vec![doc.clone()], 0).is_err());
        assert!(validate(&vec![doc.clone()], 4).is_err());
        assert!(validate(&vec![doc.clone()], 5).is_ok());
        assert!(validate(&vec![doc; 101], 5).is_err());
    }
}
