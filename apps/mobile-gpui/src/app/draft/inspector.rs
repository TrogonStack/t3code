use super::*;
use crate::net::inspect::{Action, Data, Operation, Quick, Reply, Request};

#[derive(Default)]
pub(super) struct Inspector {
    sequence: u64,
    current: Option<Request>,
    result: Option<Option<Data>>,
    confirming: Option<(Action, String)>,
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
    fn inspect_request(&mut self, operation: Operation) {
        let Some((owner, request)) = self.inspect_at(operation) else {
            return;
        };
        let inspector = &mut self.draft.inspector;
        inspector.confirming = None;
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
                && r.operation.git()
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
        let Some(data) = &inspector.result else {
            return list.child(self.local(match r.operation {
                Operation::Run(..) => "Git action in progress.",
                _ => "Loading…",
            }));
        };
        let refresh = action_button("draft-inspect-reload", "Refresh").on_click(cx.listener(
            |this, _, _, cx| {
                this.inspect_request(Operation::Status);
                cx.notify();
            },
        ));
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
                    _ => "Git status is unavailable.",
                }))
            }
            Some(Data::Completed) => list = list.child(self.local("Git action completed.")),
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
