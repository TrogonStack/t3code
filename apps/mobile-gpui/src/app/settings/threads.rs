use super::*;
use crate::thread_controls::Values;

impl App {
    pub(in crate::app) fn setting_saved(&mut self, owner: Owner, ok: bool) {
        if self.settings.pending != Some(owner) {
            return;
        }
        if ok
            && let Some(e) = self.environments.iter().find(|e| e.id == owner)
            && self
                .commands
                .try_send((
                    owner,
                    Command::RefreshEnvironment {
                        epoch: e.access.epoch,
                    },
                ))
                .is_ok()
        {
            self.settings.confirming = true;
            return;
        }
        self.settings.pending = None;
        self.settings.error =
            Some("Could not confirm the setting. Refresh server data and try again.");
    }

    fn choose_setting(&mut self, owner: Owner, change: Change, cx: &mut Context<Self>) {
        if self.settings.pending.is_some() {
            return;
        }
        let Some(e) = self.environments.iter().find(|e| {
            e.id == owner
                && e.status == Status::Connected
                && e.access.settings_write
                && e.access.read
        }) else {
            return;
        };
        if !e.info.as_ref().is_some_and(|i| i.threads.allows(&change)) {
            return;
        }
        if self
            .commands
            .try_send((
                owner,
                Command::ThreadSetting {
                    epoch: e.access.epoch,
                    change,
                },
            ))
            .is_ok()
        {
            self.settings.pending = Some(owner);
            self.settings.confirming = false;
            self.settings.error = None;
        } else {
            self.settings.error = Some("Connection unavailable.");
        }
        cx.notify();
    }

    pub(super) fn threads_panel(&self, cx: &mut Context<Self>) -> Div {
        let owner = self.settings.owner.or(self.filter);
        let Some(env) = self
            .environments
            .iter()
            .find(|e| owner == Some(e.id) || owner.is_none() && self.environments.len() == 1)
        else {
            return panel().child(muted(
                "Choose a server with the filter to edit thread defaults.",
            ));
        };
        let Some(info) = env
            .info
            .as_ref()
            .filter(|_| env.status == Status::Connected && env.access.read)
        else {
            return panel().child(muted("Waiting for server settings."));
        };
        let owner = env.id;
        let values: &Values = &info.threads;
        let editable = env.access.settings_write && self.settings.pending.is_none();
        let mut body = panel().child(muted(format!("Server defaults · {}", name(env))));
        if !env.access.settings_write {
            body = body.child(muted("This connection has read-only access."));
        }
        if self.settings.pending == Some(owner) {
            body = body.child(muted("Saving…"));
        }
        if let Some(error) = self.settings.error {
            body = body.child(muted(error));
        }
        let action =
            |d: Stateful<Div>, key, value: Value| {
                let change = Change { key, value };
                if editable && values.allows(&change) {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_setting(owner, change.clone(), cx)
                    }))
                } else {
                    d.opacity(0.5)
                }
            };
        type Choice = (&'static str, &'static str, &'static str);
        let sections: &[(Key, &str, &[Choice])] = &[
            (
                Key::Workspace,
                "Default workspace",
                &[
                    (
                        "",
                        "Inherit",
                        "Use the repository’s t3.json, or the current checkout.",
                    ),
                    (
                        "local",
                        "Current checkout",
                        "Start new threads in the existing workspace.",
                    ),
                    (
                        "worktree",
                        "New worktree",
                        "Give each new thread a separate checkout.",
                    ),
                ],
            ),
            (
                Key::Permissions,
                "Default permissions",
                &[
                    (
                        "approval-required",
                        "Supervised",
                        "Ask before commands and file changes.",
                    ),
                    (
                        "auto-accept-edits",
                        "Auto-accept edits",
                        "Auto-approve edits, ask before other actions.",
                    ),
                    (
                        "auto",
                        "Auto",
                        "Supported providers approve routine actions. Others still ask.",
                    ),
                    (
                        "full-access",
                        "Full access",
                        "Allow commands and edits without prompts.",
                    ),
                ],
            ),
            (
                Key::Streaming,
                "Response streaming",
                &[
                    (
                        "turn",
                        "After the turn",
                        "Show the answer when the agent finishes.",
                    ),
                    (
                        "paragraph",
                        "Finished paragraphs",
                        "Show each paragraph or code block as it completes.",
                    ),
                ],
            ),
        ];
        for &(key, title, choices) in sections {
            let mut card = group();
            for &(value, label, description) in choices {
                let v = if value.is_empty() {
                    Value::Null
                } else {
                    json!(value)
                };
                let d = row(
                    format!("{}-{value}", key.name()),
                    self.local(label),
                    description,
                )
                .child(check(values.get(key) == &v));
                card = card.child(action(d, key, v));
            }
            body = body.child(section(self.local(title), card));
            if key == Key::Permissions {
                body = body.child(muted(
                    "New chats started on this phone still use the current checkout with approval required.",
                ));
            }
        }
        for (title, fields) in [
            (
                "Preview browser",
                &[(
                    Key::Browser,
                    "Agent browser access",
                    "Allow agents to use the in-app preview browser.",
                )][..],
            ),
            (
                "Usage limits",
                &[
                    (
                        Key::Resume,
                        "Resume after usage limits",
                        "Automatically resume threads when their usage limits reset.",
                    ),
                    (
                        Key::Snooze,
                        "Snooze until limits reset",
                        "Snooze threads until their usage limits reset.",
                    ),
                ][..],
            ),
            (
                "Auto-settle",
                &[
                    (Key::Merged, "Auto-settle merged threads", ""),
                    (Key::Days, "Auto-settle inactive threads", ""),
                ][..],
            ),
        ] {
            let mut card = group();
            for &(key, label, detail) in fields {
                let v = values.get(key);
                let on = v == true || v.is_number();
                let next = if key == Key::Days {
                    if on { Value::Null } else { json!(7) }
                } else {
                    json!(!on)
                };
                card = card.child(action(
                    row(key.name(), self.local(label), detail).child(toggle(on)),
                    key,
                    next,
                ));
                if key == Key::Days
                    && let Some(days) = v.as_i64()
                {
                    let mut controls = div()
                        .flex()
                        .items_center()
                        .px_3()
                        .child(div().flex_1().child("Inactive days"));
                    for (idx, delta) in [-1, 1].into_iter().enumerate() {
                        if idx == 1 {
                            controls = controls.child(days.to_string());
                        }
                        controls = controls.child(action(
                            div()
                                .id(("days", idx))
                                .size(px(44.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(rgb(BLUE))
                                .child(if delta < 0 { "−" } else { "+" }),
                            key,
                            json!(days + delta),
                        ));
                    }
                    card = card.child(controls);
                }
            }
            body = body.child(section(self.local(title), card));
        }
        body
    }
}
