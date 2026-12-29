use super::*;

const SUBMODULES: &[(&str, &str, &str)] = &[
    (
        "inherit",
        "Inherit",
        "Use the repository's t3.json, or initialize recursively.",
    ),
    (
        "recursive",
        "Recursive",
        "Initialize nested submodules too.",
    ),
    (
        "top-level",
        "Top level only",
        "Skip submodules declared inside other submodules.",
    ),
    ("none", "Skip", "Leave submodules empty for a setup script."),
];
const NAMING: &[(&str, &str, &str)] = &[
    (
        "static",
        "Static prefix",
        "Add your prefix to the generated branch name.",
    ),
    (
        "semantic",
        "Semantic prefix",
        "Let the model choose feat/, fix/, refactor/, or another prefix.",
    ),
    (
        "custom",
        "Custom instructions",
        "Generate the complete name with no added prefix or suffix.",
    ),
];

pub(super) struct BranchEditor {
    owner: Owner,
    epoch: u64,
    key: Key,
    saved: String,
    input: Entity<TextInput>,
}

fn field(mode: &Value) -> Option<Key> {
    match mode.as_str()? {
        "static" => Some(Key::BranchPrefix),
        "custom" => Some(Key::BranchInstructions),
        _ => None,
    }
}

impl App {
    fn worktree_server(&self) -> Option<&Environment> {
        let selected = self.settings.owner.or(self.filter);
        self.environments.iter().find(|env| {
            selected == Some(env.id) || selected.is_none() && self.environments.len() == 1
        })
    }

    pub(super) fn save_branch_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.settings.worktree_editor else {
            return;
        };
        let Some(env) = self.worktree_server() else {
            return;
        };
        let Some(values) = env
            .info
            .as_ref()
            .map(|i| self.settings_values(env.id, &i.threads))
        else {
            return;
        };
        let text = editor.input.read(cx).text();
        if self.screen != Screen::SettingsPage(Page::Worktrees)
            || env.id != editor.owner
            || env.access.epoch != editor.epoch
            || field(values.get(Key::BranchNamingMode)) != Some(editor.key)
            || values.get(editor.key).as_str() != Some(editor.saved.as_str())
            || text.trim() == editor.saved
        {
            return;
        }
        self.choose_setting(
            editor.owner,
            Change {
                key: editor.key,
                value: json!(text.trim()),
            },
            cx,
        );
    }

    pub(super) fn worktrees_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let Some(env) = self.worktree_server() else {
            self.settings.worktree_editor = None;
            return panel()
                .child(p.muted("Choose a server with the filter to edit worktree defaults."));
        };
        let Some(info) = env
            .info
            .as_ref()
            .filter(|_| env.status == Status::Connected && env.access.read)
        else {
            self.settings.worktree_editor = None;
            return panel().child(p.muted("Waiting for server settings."));
        };
        let owner = env.id;
        let epoch = env.access.epoch;
        let values = self.settings_values(owner, &info.threads);
        let writable = env.access.settings_write;
        let pending = self.settings.pending.is_some();
        let mut body = panel().when(self.project_scope().is_none(), |d| {
            d.child(p.muted(format!("Server defaults · {}", name(env))))
        });
        if !writable {
            body = body.child(p.muted("This connection has read-only access."));
        }
        if self.settings.pending == Some(owner) {
            body = body.child(p.muted(self.local("Saving…")));
        }
        if let Some(error) = self.settings.error {
            body = body.child(p.muted(error));
        }
        let mode = values.get(Key::BranchNamingMode);
        let editor = field(mode).and_then(|key| {
            let saved = values.get(key).as_str()?;
            Some((key, saved.to_owned(), writable && !values.locked(key)))
        });
        let dirty = self
            .settings
            .worktree_editor
            .as_ref()
            .is_some_and(|previous| {
                previous.owner == owner
                    && previous.epoch == epoch
                    && editor.as_ref().is_some_and(|(key, saved, editable)| {
                        *editable
                            && previous.key == *key
                            && previous.saved == *saved
                            && previous.input.read(cx).text().trim() != saved
                    })
            });
        let action = |row: Stateful<Div>, key, value: Value| {
            let change = Change { key, value };
            if writable && !pending && !dirty && values.allows(&change) {
                row.on_click(
                    cx.listener(move |app, _, _, cx| app.choose_setting(owner, change.clone(), cx)),
                )
            } else {
                row.opacity(0.5)
            }
        };
        let mut any = false;
        for (key, title, options) in [
            (Key::StartFromOrigin, "New worktrees", &[][..]),
            (Key::Submodules, "Worktree submodules", SUBMODULES),
            (Key::BranchNamingMode, "Worktree branch naming", NAMING),
        ] {
            if !values.supports(key) {
                continue;
            }
            any = true;
            let mut card = p.group();
            if key == Key::StartFromOrigin {
                let on = values.get(key) == true;
                let description = self.local("Uses the latest commit of the base branch’s tracked remote branch, even if its name differs. Otherwise uses the same-named branch on origin. Uses your local branch if that remote branch is missing.");
                let row = p.switch_row(
                    key.name(),
                    self.local("Start from remote"),
                    &description,
                    (Icon::Projects, "arrow.triangle.branch"),
                    on,
                );
                card = card.child(action(row, key, json!(!on)));
            }
            for (index, &(id, label, detail)) in options.iter().enumerate() {
                let value = if id == "inherit" {
                    Value::Null
                } else {
                    json!(id)
                };
                let row = p.choice(
                    format!("{}-{id}", key.name()),
                    self.local(label),
                    &self.local(detail),
                    values.get(key) == &value,
                    index > 0,
                );
                card = card.child(action(row, key, value));
            }
            if values.locked(key) {
                card = card.child(
                    p.muted(self.local("Managed by your organization"))
                        .px(px(14.))
                        .pb(px(10.5)),
                );
            }
            if key == Key::BranchNamingMode
                && let Some(editor) = editor
            {
                let input = self.branch_input(owner, epoch, editor, dirty, pending, cx);
                return body.child(p.section(self.local(title), card.child(input)));
            }
            body = body.child(p.section(self.local(title), card));
        }
        self.settings.worktree_editor = None;
        body.when(!any, |d| {
            d.child(p.muted("This server does not expose worktree settings."))
        })
    }

    fn branch_input(
        &mut self,
        owner: Owner,
        epoch: u64,
        (key, saved, editable): (Key, String, bool),
        dirty: bool,
        pending: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let custom = key == Key::BranchInstructions;
        let (label, detail, placeholder) = if custom {
            (
                "Branch naming instructions",
                "Append instructions to the naming prompt.",
                "Use julius/ followed by the issue ID and a short description.",
            )
        } else {
            (
                "Branch prefix",
                "Use t3 or t3/ for t3/add-search. Leave empty for no prefix.",
                "No prefix",
            )
        };
        let content = column()
            .px(px(14.))
            .py(px(10.5))
            .gap(px(7.))
            .child(p.muted(self.local(detail)));
        if !editable {
            self.settings.worktree_editor = None;
            return content
                .child(if saved.is_empty() {
                    self.local(placeholder)
                } else {
                    saved
                })
                .child(p.muted(self.local("Read only")));
        }
        let placeholder = self.local(placeholder);
        let label = self.local(label);
        let editor = &mut self.settings.worktree_editor;
        if editor.as_ref().is_some_and(|old| {
            old.owner != owner || old.epoch != epoch || old.key != key || old.saved != saved
        }) {
            *editor = None;
        }
        let editor = editor.get_or_insert_with(|| {
            let input = cx.new(|cx| {
                let field = TextInput::new(&placeholder, &saved, cx);
                if custom {
                    field.multiline(px(84.), px(144.))
                } else {
                    field
                }
            });
            cx.subscribe(&input, |_, _, _: &Edited, cx| cx.notify())
                .detach();
            cx.subscribe(&input, |app, input, _: &Submit, cx| {
                if app
                    .settings
                    .worktree_editor
                    .as_ref()
                    .is_some_and(|e| e.input == input)
                {
                    app.save_branch_editor(cx);
                }
            })
            .detach();
            BranchEditor {
                owner,
                epoch,
                key,
                saved,
                input,
            }
        });
        let input = editor.input.clone();
        if pending {
            return content.child(input.read(cx).text());
        }
        content
            .child(
                div()
                    .id(key.name())
                    .debug_selector(move || key.name().into())
                    .aria_label(label)
                    .child(input),
            )
            .when(dirty, |d| {
                d.child(
                    div()
                        .flex()
                        .justify_end()
                        .child(
                            row_button("branch-discard", self.local("Cancel").into())
                                .child(self.local("Cancel"))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    window.dismiss_virtual_keyboard();
                                    window.blur(cx);
                                    app.settings.worktree_editor = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            row_button("branch-save", self.local("Save").into())
                                .child(self.local("Save"))
                                .text_color(rgb(p.accent))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    window.dismiss_virtual_keyboard();
                                    window.blur(cx);
                                    app.save_branch_editor(cx);
                                })),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};

    #[gpui::test]
    fn worktree_writes_use_selected_server_and_reject_stale_branch_edits(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, rx) = async_channel::unbounded();
        let (view,ref mut cx)=cx.add_window_view(|window,cx|{
            window.resize(gpui::size(px(390.),px(1540.)));
            let mut app=App::new(tx,window,cx);
            for id in [1,2] {
                let mut env=Environment::new(id,format!("https://server-{id}.test"));
                env.status=Status::Connected;
                env.access=Access{epoch:id,read:true,settings_write:true,..Default::default()};
                env.info=Some(Box::new(crate::environment_settings::Info::decode(&json!({
                    "managedPolicy":{"lockedSettings":["newWorktreesStartFromOrigin"]},
                    "settings":{"newWorktreesStartFromOrigin":false,"worktreeSubmodules":"recursive","branchNamingMode":"static","branchNamePrefix":"t3"}
                }))));
                app.environments.push(env);
            }
            app.settings.owner=Some(2);
            app.screen=Screen::SettingsPage(Page::Worktrees);
            app
        });
        draw(cx);
        tap(cx, "newWorktreesStartFromOrigin");
        assert!(rx.is_empty());
        tap(cx, "worktreeSubmodules-inherit");
        assert!(
            matches!(rx.try_recv(),Ok((2,Command::ThreadSetting{epoch:2,change})) if change.payload()==json!({"patch":{"worktreeSubmodules":null}}))
        );
        view.update(cx, |app, cx| {
            app.settings.pending = None;
            let input = app.settings.worktree_editor.as_ref().unwrap().input.clone();
            input.update(cx, |input, cx| input.reset("  feature/  ", cx));
            app.settings.owner = Some(1);
            app.save_branch_editor(cx);
            assert!(rx.is_empty());
            app.settings.owner = Some(2);
            app.settings_back(cx);
        });
        assert!(
            matches!(rx.try_recv(),Ok((2,Command::ThreadSetting{epoch:2,change})) if change.payload()==json!({"patch":{"branchNamePrefix":"feature/"}}))
        );
    }
}
