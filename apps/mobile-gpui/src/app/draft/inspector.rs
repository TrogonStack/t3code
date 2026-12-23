use super::*;
use crate::net::inspect::{Action, Data, Operation, Quick, Reply, Request};

#[cfg(all(target_os = "ios", not(test)))]
fn preview(window: &Window, name: &str, failure: &str, data: &Data) -> bool {
    use std::{
        ffi::{CString, c_char, c_void},
        sync::Arc,
    };
    enum Source {
        Text(Arc<str>),
        Binary(Arc<Vec<u8>>),
    }
    unsafe extern "C" {
        fn t3_draft_preview(
            host: *mut c_void,
            name: *const c_char,
            failure: *const c_char,
            bytes: *const u8,
            length: usize,
            binary: bool,
            context: *mut c_void,
            release: extern "C" fn(*mut c_void),
        ) -> bool;
    }
    extern "C" fn release(context: *mut c_void) {
        drop(unsafe { Box::from_raw(context.cast::<Source>()) });
    }
    let (Some(host), Ok(name), Ok(failure)) = (
        glass::native::host(window),
        CString::new(name),
        CString::new(failure),
    ) else {
        return false;
    };
    let source = Box::new(match data {
        Data::Document(bytes) => Source::Binary(bytes.clone()),
        Data::Text(text) => Source::Text(text.clone()),
        _ => return false,
    });
    let (bytes, binary) = match source.as_ref() {
        Source::Text(text) => (text.as_bytes(), false),
        Source::Binary(bytes) => (bytes.as_slice(), true),
    };
    let (ptr, len) = (bytes.as_ptr(), bytes.len());
    // Native staging retains the immutable buffer until the protected file has been written.
    let context = Box::into_raw(source).cast();
    let accepted = unsafe {
        t3_draft_preview(
            host,
            name.as_ptr(),
            failure.as_ptr(),
            ptr,
            len,
            binary,
            context,
            release,
        )
    };
    if !accepted {
        release(context);
    }
    accepted
}

#[cfg(any(not(target_os = "ios"), test))]
fn preview(_: &Window, _: &str, _: &str, _: &Data) -> bool {
    false
}

#[derive(Default)]
pub(super) struct Inspector {
    syntax: super::syntax::Source,
    member: Option<(String, Option<Option<Data>>)>,
    sequence: u64,
    current: Option<Request>,
    result: Option<Option<Data>>,
    confirming: Option<(Action, String)>,
    visible: usize,
    preview_failed: bool,
}

impl App {
    pub(super) fn inspect_git(&mut self) {
        self.inspect_request(Operation::Status);
    }
    /// The draft's folder, or that of the open thread.
    pub(in crate::app) fn inspect_place(&self) -> Option<(&Environment, &Project, Option<&str>)> {
        if !matches!(self.screen, Screen::Thread { .. }) {
            let (env, project) = self.draft_env()?;
            return Some((env, project, self.draft_worktree()));
        }
        let facts = &self.thread_detail()?.facts;
        let env = self.thread_env()?;
        let project = env.projects.iter().find(|p| p.id == facts.project)?;
        Some((env, project, facts.worktree.as_deref()))
    }
    fn inspects(&self, owner: Owner, r: &Request) -> bool {
        r.generation == self.draft.generation
            && self.inspect_place().is_some_and(|(env, p, worktree)| {
                env.id == owner
                    && env.access.epoch == r.epoch
                    && env.access.read
                    && (r.operation.git() || env.access.files_read)
                    && p.id == r.project
                    && p.root == r.root
                    && worktree == r.worktree.as_deref()
            })
    }
    fn inspect_at(&mut self, operation: Operation) -> Option<(Owner, Request)> {
        let thread = match &self.screen {
            Screen::Thread { id, .. } if !operation.git() => Some(id.clone()),
            _ => None,
        };
        let (env, p, worktree) = self.inspect_place()?;
        let owner = env.id;
        let request = Request {
            project: p.id.clone(),
            root: p.root.clone(),
            worktree: worktree.map(str::to_owned),
            thread,
            folder: None,
            epoch: env.access.epoch,
            generation: self.draft.generation,
            sequence: self.draft.inspector.sequence.wrapping_add(1),
            operation,
        };
        self.draft.inspector.sequence = request.sequence;
        Some((owner, request))
    }
    /// Asks about the open thread's folder, or another one, and gives the sequence of the call.
    pub(in crate::app) fn ask_workspace(
        &mut self,
        operation: Operation,
        folder: Option<String>,
    ) -> Option<u64> {
        let (owner, mut request) = self.inspect_at(operation)?;
        request.folder = folder;
        let sequence = request.sequence;
        self.commands
            .try_send((owner, Command::Inspect(Box::new(request))))
            .ok()
            .map(|()| sequence)
    }
    pub(in crate::app) fn open_zip(&mut self, path: String) {
        self.inspect_request(Operation::Archive(path));
    }
    pub(in crate::app) fn zip_view(&self, cx: &Context<Self>) -> Div {
        match self.inspect_place() {
            Some((env, project, _)) => self.inspector_list(false, env, project, cx),
            None => div().child(self.local("Project unavailable")),
        }
    }
    fn inspect_request(&mut self, operation: Operation) {
        let Some((owner, request)) = self.inspect_at(operation) else {
            return;
        };
        let inspector = &mut self.draft.inspector;
        inspector.member = None;
        inspector.confirming = None;
        inspector.visible = 100;
        inspector.preview_failed = false;
        inspector.current = Some(request.clone());
        inspector.result = self
            .commands
            .try_send((owner, Command::Inspect(Box::new(request))))
            .err()
            .map(|_| None);
    }
    pub(in crate::app) fn receive_inspect(
        &mut self,
        owner: Owner,
        reply: Reply,
        cx: &mut Context<Self>,
    ) {
        if !self.inspects(owner, &reply.request) {
            return;
        }
        let Some(Reply {
            request, result, ..
        }) = self.receive_files(reply, cx)
        else {
            return;
        };
        if self.draft.inspector.current.as_ref() == Some(&request) {
            self.draft.inspector.result = Some(result);
        }
    }

    pub(super) fn inspector_list(
        &self,
        git: bool,
        env: &Environment,
        project: &Project,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let mut list = column().flex_none().gap_2().px_2();
        let inspector = &self.draft.inspector;
        let Some(r) = inspector.current.as_ref().filter(|r| {
            r.project == project.id
                && r.root == project.root
                && self.inspects(env.id, r)
                && r.operation.git() == git
        }) else {
            return list.child(self.local("Project unavailable"));
        };
        let action_button = |id: &str, title: &str| {
            let title = self.local(title);
            button(id, title.clone())
                .rounded(px(12.))
                .bg(rgb(p.panel))
                .text_color(rgb(p.accent))
                .child(title)
        };
        if !git && !env.access.files_read {
            return list.child(self.local("This connection cannot read host files."));
        }
        let Some(data) = &inspector.result else {
            return list.child(self.local(match r.operation {
                Operation::Run(..) => "Git action in progress.",
                Operation::Status => "Loading…",
                _ => "Loading files…",
            }));
        };
        let mut filename = match &r.operation {
            Operation::Archive(path) => path.as_str(),
            _ => "",
        };
        let data = if let Some((member, contents)) = &inspector.member {
            filename = member;
            list = list
                .child(
                    action_button("draft-zip-back", "Back").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.draft.inspector.member = None;
                            this.draft.inspector.preview_failed = false;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(member.clone()),
                );
            let Some(contents) = contents else {
                return list.child(self.local("Loading…"));
            };
            contents
        } else {
            data
        };
        let retry = if r.operation.git() {
            Operation::Status
        } else {
            r.operation.clone()
        };
        let refresh = action_button("draft-inspect-reload", "Refresh").on_click(cx.listener(
            move |this, _, _, cx| {
                this.inspect_request(retry.clone());
                cx.notify();
            },
        ));
        if inspector.member.is_some()
            && let Some(Data::Text(_) | Data::Document(_)) = data
        {
            let expected = r.clone();
            let name = filename.rsplit('/').next().unwrap_or_default().to_owned();
            let rich = super::document::supports(filename) && matches!(data, Some(Data::Text(_)));
            let title = if rich { "Show preview" } else { "Open file" };
            list = list.child(action_button("draft-native-preview", title).on_click(cx.listener(
                move |this, _, window, cx| {
                    let inspector = &this.draft.inspector;
                    if inspector.current.as_ref() != Some(&expected) {
                        return;
                    }
                    let Some((_, Some(Some(document)))) = &inspector.member else {
                        return;
                    };
                    let shown = match document {
                        Data::Text(text) if rich => super::document::open(window, &name, text, false, &this.local("Table limited to the first 100 rows and 30 columns. Source shows the rest.")),
                        _ => preview(window, &name, &this.local("Preview unavailable"), document),
                    };
                    this.draft.inspector.preview_failed = !shown;
                    cx.notify();
                },
            )));
            if inspector.preview_failed {
                list = list.child(self.local("Preview unavailable"));
            }
        }
        match data {
            None
            | Some(
                Data::Contents { .. }
                | Data::Metadata { .. }
                | Data::File(_)
                | Data::Asset(_)
                | Data::Entries(..),
            ) => {
                list = list.child(self.local(match r.operation {
                    Operation::Run(..) => "Git action failed",
                    Operation::Status => "Git status is unavailable.",
                    _ => "Could not display file preview.",
                }))
            }
            Some(Data::Completed) => list = list.child(self.local("Git action completed.")),
            Some(Data::Zip(archive)) => {
                if archive.entries.is_empty() {
                    list = list.child(self.local("This ZIP is empty"));
                }
                for (index, name) in archive.entries.iter().take(inspector.visible) {
                    let index = *index;
                    let name = name.clone();
                    let request = r.clone();
                    let archive = archive.clone();
                    list = list.child(
                        controls::row_button(format!("draft-zip-{index}"), name.clone().into())
                            .rounded(px(12.))
                            .bg(rgb(p.panel))
                            .child(div().min_w_0().truncate().child(name.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let inspector = &mut this.draft.inspector;
                                if inspector.current.as_ref() != Some(&request)
                                    || inspector.member.is_some()
                                {
                                    return;
                                }
                                inspector.member = Some((name.clone(), None));
                                inspector.preview_failed = false;
                                let archive = archive.clone();
                                let request = request.clone();
                                let name = name.clone();
                                let opening = cx
                                    .background_executor()
                                    .spawn(async move { archive.member(index) });
                                cx.spawn(async move |this, cx| {
                                    let contents = opening.await;
                                    let _ = this.update(cx, |this, cx| {
                                        let inspector = &mut this.draft.inspector;
                                        if inspector.current.as_ref() == Some(&request)
                                            && let Some((entry, result)) = &mut inspector.member
                                            && *entry == name
                                        {
                                            *result = Some(contents);
                                            cx.notify();
                                        }
                                    });
                                })
                                .detach();
                                cx.notify();
                            })),
                    );
                }
                if archive.entries.len() > inspector.visible {
                    list = list.child(action_button("draft-zip-more", "Show more").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.draft.inspector.visible += 100;
                            cx.notify();
                        }),
                    ));
                }
            }
            Some(Data::Document(bytes)) => {
                list = list.child(
                    div()
                        .text_color(rgb(p.muted))
                        .child(format!("{:.1} MB", bytes.len() as f64 / 1_000_000.0)),
                );
            }
            Some(Data::Text(text)) => {
                if text.is_empty() {
                    list = list.child(self.local("Empty file"));
                }
                let count = inspector.visible * 100;
                let preview: String = text.chars().take(count).collect();
                let more = preview.len() < text.len();
                list = list.child(
                    div()
                        .font_family(self.settings.prefs.appearance.mono())
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .child(inspector.syntax.highlight(
                            filename,
                            preview,
                            self.settings.prefs.appearance.is_light(),
                            cx,
                        )),
                );
                if more {
                    list = list.child(action_button("draft-text-more", "Show more").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.draft.inspector.visible += 100;
                            cx.notify();
                        }),
                    ));
                }
            }
            Some(Data::Status(status)) => {
                if !status.branch.is_empty() {
                    list = list.child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(status.branch.clone()),
                    );
                    list = list.child(div().text_color(rgb(p.muted)).child(format!(
                        "{} {}   ↑ {}   ↓ {}",
                        status.changed,
                        self.local("Changes"),
                        status.ahead,
                        status.behind
                    )));
                }
                match &status.quick {
                    Quick::Hint(hint) => list = list.child(self.local(hint)),
                    Quick::Open(url) => {
                        let url = url.clone();
                        list = list.child(
                            action_button("draft-git-open", "Open a pull request")
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        );
                    }
                    Quick::Run(_) if !env.access.git_write => {
                        list =
                            list.child(self.local("This connection cannot change source control."))
                    }
                    Quick::Run(action) => {
                        let pair = (*action, status.branch.clone());
                        if inspector.confirming.as_ref() == Some(&pair) {
                            list =
                                list.child(self.local(action.title())).child(div().child(
                                    r.worktree.clone().unwrap_or_else(|| project.root.clone()),
                                ));
                            list = list
                                .child(action_button("draft-git-confirm", "Confirm").on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        if this.draft.inspector.confirming.as_ref() == Some(&pair) {
                                            this.inspect_request(Operation::Run(
                                                pair.0,
                                                pair.1.clone(),
                                            ));
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child(action_button("draft-git-cancel", "Cancel").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.draft.inspector.confirming = None;
                                        cx.notify();
                                    }),
                                ));
                        } else {
                            list = list.child(
                                action_button("draft-git-action", action.title()).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.draft.inspector.confirming = Some(pair.clone());
                                        cx.notify();
                                    }),
                                ),
                            );
                        }
                    }
                }
                list = list
                    .child(
                        div()
                            .text_color(rgb(p.muted))
                            .child(self.local("Review changes")),
                    )
                    .child(div().text_color(rgb(p.muted)).child(self.local("More")))
                    .child(
                        div()
                            .text_color(rgb(p.muted))
                            .child(self.local("Available after the first message")),
                    );
            }
        }
        list.child(refresh)
    }
}
