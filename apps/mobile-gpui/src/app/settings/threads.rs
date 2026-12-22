use super::*;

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

    pub(super) fn choose_setting(&mut self, owner: Owner, change: Change, cx: &mut Context<Self>) {
        self.submit_setting(owner, Some(change), cx);
    }
    pub(super) fn submit_setting(
        &mut self,
        owner: Owner,
        change: Option<Change>,
        cx: &mut Context<Self>,
    ) {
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
        let Some(info) = e.info.as_ref() else { return };
        let epoch = e.access.epoch;
        let command = if let Some((target, id, page)) = self.project_scope() {
            if target != owner || !e.projects.iter().any(|p| p.id == id && p.auto_selectable) {
                return;
            }
            let edit = ProjectEdit {
                project: id.into(),
                page,
                change,
            };
            if info.threads.project_patch(&edit).is_none() {
                return;
            }
            Command::ProjectSetting { epoch, edit }
        } else {
            let Some(change) = change else { return };
            if !info.threads.allows(&change) {
                return;
            }
            Command::ThreadSetting { epoch, change }
        };
        if self.commands.try_send((owner, command)).is_ok() {
            self.settings.pending = Some(owner);
            self.settings.confirming = false;
            self.settings.error = None;
        } else {
            self.settings.error = Some("Connection unavailable.");
        }
        cx.notify();
    }

    pub(super) fn threads_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let owner = self.settings.owner.or(self.filter);
        let Some(env) = self
            .environments
            .iter()
            .find(|e| owner == Some(e.id) || owner.is_none() && self.environments.len() == 1)
        else {
            return panel()
                .child(p.muted("Choose a server with the filter to edit thread defaults."));
        };
        let Some(info) = env
            .info
            .as_ref()
            .filter(|_| env.status == Status::Connected && env.access.read)
        else {
            return panel().child(p.muted("Waiting for server settings."));
        };
        let owner = env.id;
        let values = self.settings_values(owner, &info.threads);
        let editable = env.access.settings_write && self.settings.pending.is_none();
        let mut body = panel().when(self.project_scope().is_none(), |d| {
            d.child(p.muted(format!("Server defaults · {}", name(env))))
        });
        if !env.access.settings_write {
            body = body.child(p.muted("This connection has read-only access."));
        }
        if self.settings.pending == Some(owner) {
            body = body.child(p.muted("Saving…"));
        }
        if let Some(error) = self.settings.error {
            body = body.child(p.muted(error));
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
            let mut card = p.group();
            for (idx, &(value, label, description)) in choices.iter().enumerate() {
                let v = if value.is_empty() {
                    Value::Null
                } else {
                    json!(value)
                };
                let d = p.choice(
                    format!("{}-{value}", key.name()),
                    self.local(label),
                    &self.local(description),
                    values.get(key) == &v,
                    idx > 0,
                );
                card = card.child(action(d, key, v));
            }
            body = body.child(p.section(self.local(title), card));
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
            if title == "Usage limits" {
                if self.project_scope().is_some() {
                    continue;
                }
                if let Some(ms) = values.get(Key::Quiet).as_u64() {
                    let current = ms.div_ceil(60000);
                    let mut minutes = vec![0, 5, 15, 30, 60];
                    if !minutes.contains(&current) {
                        minutes.push(current);
                        minutes.sort_unstable();
                    }
                    let choices = minutes.into_iter().map(|m| {
                        let title = if m == 0 {
                            self.local("Off")
                        } else {
                            format!("{m} minutes")
                        };
                        action(
                            p.choice(format!("quiet-{m}"), title, "", current == m, m > 0),
                            Key::Quiet,
                            json!(m.saturating_mul(60000)),
                        )
                    });
                    let detail = if values.locked(Key::Quiet) {
                        "Managed by your organization."
                    } else {
                        "How long a delegated task can show no progress before it counts as quiet. The parent thread is told when it goes quiet, then reminded up to two more times, and the task shows as quiet. Off disables all of it."
                    };
                    body = body
                        .child(
                            p.section(self.local("Quiet task alert"), p.group().children(choices)),
                        )
                        .child(p.muted(self.local(detail)).px(px(7.)));
                }
            }
            let mut card = p.group();
            for &(key, label, detail) in fields {
                let v = values.get(key);
                let on = v == true || v.is_number();
                let next = if key == Key::Days {
                    if on { Value::Null } else { json!(7) }
                } else {
                    json!(!on)
                };
                card = card.child(action(
                    p.switch_row(
                        key.name(),
                        self.local(label),
                        &self.local(detail),
                        match key {
                            Key::Browser => (Icon::Globe, "globe"),
                            Key::Merged => (Icon::Projects, "arrow.triangle.branch"),
                            _ => (Icon::Clock, "clock"),
                        },
                        on,
                    ),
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
                                .text_color(rgb(p.accent))
                                .child(if delta < 0 { "−" } else { "+" }),
                            key,
                            json!(days + delta),
                        ));
                    }
                    card = card.child(controls);
                }
            }
            body = body.child(p.section(self.local(title), card));
        }
        body
    }
}
