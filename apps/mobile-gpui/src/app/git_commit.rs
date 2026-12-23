//! The sheet that picks the files and the message of a commit.
use super::thread_sheet::{Kind, Look, button, fit, text};
use super::*;
use crate::icons;
use crate::net::thread_git::{
    Action, ChangedFile, Contents, Fault, Outcome, Publish, Status, View, Watched,
};
use crate::shell_model::open::shorten_middle;
use gpui::{Div, Stateful};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct State {
    drafts: HashMap<(Owner, String), Draft>,
    /// The folder each thread is committing in.
    committing: HashMap<(Owner, String), String>,
    message: Option<Entity<TextInput>>,
    excluded: HashSet<String>,
    /// The branch the excluded files were picked on.
    branch: Option<String>,
    /// The kept draft's new branch was already taken into account.
    settled: bool,
}

/// What was last sent, kept until its commit exists.
struct Draft {
    branch: Option<String>,
    excluded: HashSet<String>,
    message: String,
    created: Option<String>,
    creating: bool,
}

impl State {
    pub(super) fn reopened(&mut self) {
        *self = Self {
            drafts: std::mem::take(&mut self.drafts),
            committing: std::mem::take(&mut self.committing),
            ..Default::default()
        };
    }
}

#[derive(Default)]
struct Files<'a> {
    status: Option<&'a Arc<Status>>,
    files: Option<&'a [ChangedFile]>,
    /// The files are still those of the branch that was checked out before.
    stale: bool,
    loading: bool,
    error: Option<&'a str>,
}

fn files<'a>(
    slim: Option<&'a Arc<Status>>,
    full: Option<&'a Result<Arc<Status>, String>>,
) -> Files<'a> {
    let listed = full.and_then(|full| full.as_ref().ok());
    let stale = listed
        .zip(slim)
        .is_some_and(|(full, slim)| full.branch != slim.branch);
    let status = if stale { slim } else { listed.or(slim) };
    let known = status.and_then(|status| status.files.as_deref());
    let error = full
        .and_then(|full| full.as_ref().err())
        .map(String::as_str);
    Files {
        status,
        files: known.filter(|_| error.is_none()),
        stale: stale && known.is_none(),
        loading: error.is_none() && known.is_none(),
        error,
    }
}

impl App {
    fn commit_key(&self) -> Option<(Owner, String)> {
        match &self.screen {
            Screen::Thread { owner, .. } => Some((*owner, self.sheet_folder()?.to_owned())),
            _ => None,
        }
    }

    fn commit_files(&self) -> Files<'_> {
        let slim = match self.open_thread.git.target {
            Some(_) => self.target_status(),
            None => self.git_status(),
        };
        let full = self.sheet_folder().and_then(|cwd| {
            self.open_thread.git.overview.statuses.get(&Watched {
                cwd: cwd.to_owned(),
                view: View::Files,
            })
        });
        files(slim, full)
    }

    fn commit_draft(&self) -> Option<&Draft> {
        let state = &self.open_thread.git.commit;
        let draft = state.drafts.get(&self.commit_key()?)?;
        (!state.settled && draft.branch == state.branch).then_some(draft)
    }

    pub(super) fn open_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.commit_key() else {
            return;
        };
        let current = self
            .commit_files()
            .status
            .and_then(|status| status.branch.clone());
        let placeholder = self.local("Describe your changes…");
        let state = &mut self.open_thread.git.commit;
        let draft = state.drafts.get(&key);
        let message = draft.map_or(String::new(), |draft| draft.message.clone());
        state.excluded = draft.map_or_else(HashSet::new, |draft| draft.excluded.clone());
        state.branch = draft.map_or(current, |draft| draft.branch.clone());
        state.settled = false;
        state.message = Some(cx.new(|cx| {
            TextInput::new(&placeholder, &message, cx)
                .prose()
                .multiline(px(fit(63.)), px(fit(184.)))
                .inline()
                .sized(fit(16.))
        }));
        self.open_thread_sheet(Kind::GitCommit, window, cx);
        self.follow_commit_branch();
    }

    /// Files picked on one branch mean nothing on another, unless the commit itself moved there.
    pub(super) fn follow_commit_branch(&mut self) {
        if !self.shows_thread_sheet(Kind::GitCommit) {
            return;
        }
        let shown = self.commit_files();
        let Some(status) = shown.status.filter(|_| !shown.stale) else {
            return;
        };
        let branch = status.branch.clone();
        let draft = self.commit_draft();
        let moved = draft.and_then(|draft| draft.created.clone());
        if draft.is_some_and(|draft| draft.creating) || self.open_thread.git.commit.branch == branch
        {
            return;
        }
        let state = &mut self.open_thread.git.commit;
        if moved.is_none() || moved != branch {
            state.excluded.clear();
        }
        state.branch = branch;
        state.settled = true;
    }

    pub(super) fn settle_commit(
        &mut self,
        key: &(Owner, String),
        result: &Result<Outcome, Fault>,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.open_thread.git.commit;
        let Some(cwd) = state.committing.remove(key) else {
            return;
        };
        let kept = (key.0, cwd);
        if matches!(
            result,
            Ok(Outcome::Published {
                committed: true,
                ..
            })
        ) {
            let Some(draft) = state.drafts.remove(&kept) else {
                return;
            };
            if self.commit_key().as_ref() != Some(&kept) {
                return;
            }
            let state = &mut self.open_thread.git.commit;
            if state.excluded == draft.excluded {
                state.excluded.clear();
            }
            if let Some(field) = &state.message {
                field.update(cx, |field, cx| {
                    if field.text() == draft.message {
                        field.reset("", cx);
                    }
                });
            }
        } else if let Some(draft) = state.drafts.get_mut(&kept) {
            draft.creating = false;
            if let Err(Fault::OnNewBranch { branch, .. }) = result {
                draft.created = Some(branch.clone());
            }
            if self.commit_key().as_ref() == Some(&kept) {
                self.open_thread.git.commit.settled = false;
            }
        }
        self.follow_commit_branch();
    }

    fn commit_blocked(&self) -> bool {
        let excluded = &self.open_thread.git.commit.excluded;
        !self.git_writes()
            || self.git_busy()
            || self.commit_draft().is_some_and(|draft| draft.creating)
            || self
                .commit_files()
                .files
                .is_none_or(|files| files.iter().all(|file| excluded.contains(&file.path)))
    }

    fn commit_branches(&self) -> bool {
        self.open_thread.git.target.is_some() || self.operates_thread()
    }

    fn commit(&mut self, new_branch: bool, cx: &mut Context<Self>) {
        let Some(key) = self.commit_key() else {
            return;
        };
        if self.commit_blocked() || (new_branch && !self.commit_branches()) {
            return;
        }
        let shown = self.commit_files();
        let on = shown.status.and_then(|status| status.branch.clone());
        let state = &self.open_thread.git.commit;
        let picked = shown.files.filter(|_| !state.excluded.is_empty());
        let picked = picked.map(|files| {
            let files = files
                .iter()
                .filter(|file| !state.excluded.contains(&file.path));
            files.map(|file| file.path.clone()).collect()
        });
        let message = state
            .message
            .as_ref()
            .map_or(String::new(), |field| field.read(cx).text());
        let created = self.commit_draft().and_then(|draft| draft.created.clone());
        let draft = Draft {
            branch: state.branch.clone(),
            excluded: state.excluded.clone(),
            message: message.clone(),
            created,
            creating: new_branch,
        };
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        let thread = (*owner, id.clone());
        let state = &mut self.open_thread.git.commit;
        state.drafts.insert(key.clone(), draft);
        state.committing.insert(thread, key.1);
        let message = message.trim();
        self.run_git(
            Action::Publish {
                publish: Publish::Commit,
                on,
                new_branch,
                with: Contents {
                    message: (!message.is_empty()).then(|| message.to_owned()),
                    files: picked,
                },
            },
            cx,
        );
        self.close_thread_sheet(cx);
    }

    pub(super) fn commit_heading(&self) -> (String, String) {
        let repository = self.open_thread.git.target.as_ref();
        let branch = self.commit_files().status.map(|status| {
            let branch = status.branch.clone();
            branch.unwrap_or_else(|| self.local("(detached HEAD)"))
        });
        let parts = repository.map(|target| target.name.clone());
        let parts: Vec<String> = parts.into_iter().chain(branch).collect();
        (self.local("Commit changes"), parts.join(" · "))
    }

    pub(super) fn commit_body(&self, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let on_default = self
            .commit_files()
            .status
            .is_some_and(|status| status.default_branch);
        let block = || div().flex().flex_col().gap(px(fit(7.)));
        let field = self.open_thread.git.commit.message.clone();
        let blocked = self.commit_blocked();
        let branches = !blocked && self.commit_branches();
        let act = |id, words, icon, look, ready: bool, new_branch| {
            let look = if ready { look } else { Look::Off };
            let button = button(id, self.local(words), Some(icon), look, p);
            if !ready {
                return button;
            }
            button.on_click(cx.listener(move |app, _, window, cx| {
                window.blur(cx);
                window.dismiss_virtual_keyboard();
                app.commit(new_branch, cx);
            }))
        };
        div()
            .px(px(fit(17.5)))
            .pt(px(fit(14.)))
            .flex()
            .flex_col()
            .gap(px(fit(17.5)))
            .children(on_default.then(|| {
                text(14., 19., p.warning).child(self.local(
                    "You’re on the default branch. You can create a new branch when committing.",
                ))
            }))
            .child(
                block()
                    .child(
                        text(14., 19., p.text)
                            .font_weight(crate::MEDIUM)
                            .child(self.local("Commit message")),
                    )
                    .child(
                        text(16., 23., p.text)
                            .debug_selector(|| "git-commit-message".into())
                            .min_h(px(fit(84.)))
                            .px(px(fit(14.)))
                            .py(px(fit(10.5)))
                            .rounded(px(fit(12.)))
                            .border_1()
                            .border_color(rgb(p.input_border))
                            .bg(rgb(p.subtle))
                            .children(field),
                    )
                    .child(
                        text(13., 17., p.muted)
                            .child(self.local("Leave empty to generate a message automatically.")),
                    ),
            )
            .child(self.commit_picker(cx))
            .child(
                block()
                    .child(act(
                        "git-commit",
                        "Commit changes",
                        "checkmark",
                        Look::Primary,
                        !blocked,
                        false,
                    ))
                    .child(act(
                        "git-commit-branch",
                        "Commit on a new branch",
                        "arrow.triangle.branch",
                        Look::Text,
                        branches,
                        true,
                    )),
            )
    }

    fn commit_picker(&self, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let shown = self.commit_files();
        let excluded = &self.open_thread.git.commit.excluded;
        let files = shown.files.unwrap_or_default();
        let picked = files.iter().filter(|file| !excluded.contains(&file.path));
        let (count, added, removed) = picked.fold((0, 0, 0), |(count, added, removed), file| {
            (count + 1, added + file.insertions, removed + file.deletions)
        });
        let every = count == files.len();
        let grouped = linked_requests::grouped;
        let totals = shown.files.map(|_| {
            let words = self.local("{selected} of {total} selected · +{insertions} −{deletions}");
            let words = words
                .replace("{selected}", &count.to_string())
                .replace("{total}", &files.len().to_string())
                .replace("{insertions}", &grouped(added))
                .replace("{deletions}", &grouped(removed));
            text(13., 17., p.muted).child(words)
        });
        let toggle = (!files.is_empty()).then(|| {
            let label = self.local(if every { "Deselect all" } else { "Select all" });
            button("git-commit-all", label, None, Look::Text, p).on_click(cx.listener(
                move |app, _, _, cx| {
                    let files = app.commit_files().files.unwrap_or_default();
                    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
                    let excluded = &mut app.open_thread.git.commit.excluded;
                    if every {
                        excluded.extend(paths);
                    } else {
                        excluded.clear();
                    }
                    cx.notify();
                },
            ))
        });
        let list = div().flex().flex_col().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(fit(7.)))
                .pb(px(fit(7.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(fit(3.5)))
                        .child(
                            text(16., 23., p.text)
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(self.local("Changed files")),
                        )
                        .children(totals),
                )
                .children(toggle),
        );
        if shown.loading {
            return list.child(
                div()
                    .py(px(fit(14.)))
                    .flex()
                    .justify_center()
                    .child(self.spinner(20., p.muted, cx)),
            );
        }
        if let Some(error) = shown.error {
            let words = if error.is_empty() {
                self.local("Git status is unavailable.")
            } else {
                error.to_owned()
            };
            return list.child(
                div()
                    .py(px(fit(10.5)))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(fit(10.5)))
                    .child(text(14., 19., p.danger).child(words))
                    .child(
                        button(
                            "git-commit-retry",
                            self.local("Try again"),
                            None,
                            Look::Secondary,
                            p,
                        )
                        .min_h(px(fit(35.)))
                        .px(px(fit(17.5)))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.ask_for_files_again();
                            cx.notify();
                        })),
                    ),
            );
        }
        if files.is_empty() {
            return list.child(
                text(14., 19., p.muted)
                    .py(px(fit(14.)))
                    .child(self.local("No changed files to commit.")),
            );
        }
        list.children(
            files
                .iter()
                .enumerate()
                .map(|(index, file)| commit_row(index, file, !excluded.contains(&file.path), p))
                .zip(files)
                .map(|(row, file)| {
                    let path = file.path.clone();
                    row.on_click(cx.listener(move |app, _, _, cx| {
                        let excluded = &mut app.open_thread.git.commit.excluded;
                        if !excluded.remove(&path) {
                            excluded.insert(path.clone());
                        }
                        cx.notify();
                    }))
                }),
        )
    }
}

fn commit_row(
    index: usize,
    file: &ChangedFile,
    included: bool,
    p: appearance::Palette,
) -> Stateful<Div> {
    let (directory, name) = match file.path.rsplit_once('/') {
        Some((directory, name)) => (Some(directory), name),
        None => (None, file.path.as_str()),
    };
    let (added, removed) = if p.light {
        (0x007a55, 0xc70036)
    } else {
        (0x5ee9b5, 0xffa1ad)
    };
    let mark = div()
        .flex_none()
        .size(px(fit(17.5)))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center();
    div()
        .id(("git-commit-file", index))
        .debug_selector(move || format!("git-commit-file-{index}"))
        .role(gpui::Role::CheckBox)
        .aria_label(file.path.clone())
        .aria_toggled(if included {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .min_h(px(fit(56.)))
        .py(px(fit(10.9)))
        .flex()
        .items_center()
        .gap(px(fit(10.5)))
        .border_t_1()
        .border_color(appearance::tint(p.line, 0.7))
        .child(if included {
            mark.bg(rgb(p.accent))
                .child(icons::feed("checkmark", fit(13.), p.on_primary))
        } else {
            mark.border_1().border_color(rgb(p.input_border))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(fit(3.5)))
                .child(
                    text(14., 19., p.text)
                        .font_weight(crate::MEDIUM)
                        .truncate()
                        .child(shorten_middle(name, 34)),
                )
                .children(directory.filter(|name| !name.is_empty()).map(|directory| {
                    text(13., 17., p.muted)
                        .truncate()
                        .child(shorten_middle(directory, 38))
                })),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .gap(px(fit(7.)))
                .child(
                    text(13., 17., added)
                        .child(format!("+{}", linked_requests::grouped(file.insertions))),
                )
                .child(
                    text(13., 17., removed)
                        .child(format!("−{}", linked_requests::grouped(file.deletions))),
                ),
        )
}
