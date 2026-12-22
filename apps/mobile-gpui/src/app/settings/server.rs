use super::*;

struct Switch {
    key: Key,
    title: &'static str,
    detail: &'static str,
    symbol: &'static str,
    icon: Icon,
}

const UPDATES: &[Switch] = &[
    Switch {
        key: Key::ProviderUpdates,
        title: "Check provider updates",
        detail: "Check installed provider CLIs for newer versions and fetch model catalog updates. When off, new models may not appear.",
        symbol: "arrow.clockwise",
        icon: Icon::Clock,
    },
    Switch {
        key: Key::ContinueThreads,
        title: "Continue after restart",
        detail: "Resume interrupted threads after an update or restart.",
        symbol: "arrow.uturn.forward",
        icon: Icon::Threads,
    },
    Switch {
        key: Key::KeepAwake,
        title: "Keep awake while agents work",
        detail: "Stop the computer from sleeping while agents work. Closing a laptop lid still sleeps it.",
        symbol: "bolt.circle",
        icon: Icon::Bolt,
    },
];
const SOURCE: &[Switch] = &[
    Switch {
        key: Key::RemoveCredits,
        title: "Remove agent credits when merging",
        detail: "Remove recognized agent credits from merge and squash messages on hosts that support it, keeping human co-authors. Includes auto-merge. Excludes merge queues, stack merges, and existing commits.",
        symbol: "arrow.triangle.merge",
        icon: Icon::Projects,
    },
    Switch {
        key: Key::AutoPull,
        title: "Automatically pull",
        detail: "Keep the default branch current when there are no local changes.",
        symbol: "arrow.down.circle",
        icon: Icon::Projects,
    },
    Switch {
        key: Key::HostFolders,
        title: "Clone into host folders",
        detail: "Clones go to github.com/owner/repo under the Add project folder, like ghq.",
        symbol: "folder",
        icon: Icon::Projects,
    },
];
const LABS: &[Switch] = &[
    Switch {
        key: Key::ThreadGroups,
        title: "Thread groups",
        detail: "Keep a machine's related threads together in the thread list, with threads from other projects and machines. Its agents can read and change groups. Turn it on for each machine. Create and edit groups on web or desktop.",
        symbol: "square.grid.2x2",
        icon: Icon::Rows,
    },
    Switch {
        key: Key::PeerLinks,
        title: "Linked environments",
        detail: "Let agents on a machine work on your other machines, and theirs on it. Turn it on for each machine. While off, nothing new starts over a link; running tasks finish.",
        symbol: "link",
        icon: Icon::Monitor,
    },
    Switch {
        key: Key::FastCheckout,
        title: "Fast worktree checkout",
        detail: "On a Mac, clone new worktrees from a checkout cached in the T3 home folder instead of writing every file. Uses Git’s normal checkout when it can’t. Turning it off deletes the cache.",
        symbol: "bolt.circle",
        icon: Icon::Bolt,
    },
];

impl App {
    fn setting_status(&self, body: Div) -> Div {
        let p = self.settings.prefs.appearance.palette();
        body.when(self.settings.pending.is_some(), |d| {
            d.child(p.muted(self.local("Saving…")))
        })
        .when_some(self.settings.error, |d, error| {
            d.child(p.muted(self.local(error)))
        })
    }

    fn server_switch(
        &self,
        env: &Environment,
        s: &Switch,
        beta: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let values = self.settings_values(env.id, &env.info.as_ref().unwrap().threads);
        let owner = env.id;
        let key = s.key;
        let on = values.get(key) == true;
        let change = Change {
            key,
            value: json!(!on),
        };
        let global = self
            .project_scope()
            .is_some_and(|(_, _, page)| !page.keys().contains(&key));
        let detail = if global {
            "Environment-wide setting. Select All projects to change it."
        } else if values.locked(key) {
            "Managed by your organization."
        } else if !env.access.settings_write {
            "This connection has read-only access."
        } else if !values.supports(key) {
            "Unavailable on this server."
        } else if beta {
            ""
        } else {
            s.detail
        };
        let row = p.switch_row(
            format!("{}-{owner}", key.name()),
            if beta { name(env) } else { self.local(s.title) },
            &self.local(detail),
            (s.icon, s.symbol),
            on,
        );
        if !global
            && env.access.settings_write
            && self.settings.pending.is_none()
            && values.allows(&change)
        {
            row.on_click(
                cx.listener(move |this, _, _, cx| this.choose_setting(owner, change.clone(), cx)),
            )
        } else {
            row.opacity(0.55)
        }
    }

    pub(super) fn server_preferences_panel(
        &self,
        maintenance: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let selected = self.settings.owner.or(self.filter);
        let Some(env) = self
            .environments
            .iter()
            .find(|e| selected == Some(e.id) || selected.is_none() && self.environments.len() == 1)
        else {
            return panel()
                .child(p.muted("Choose an environment with the filter to view its settings."));
        };
        let owner = env.id;
        let mut body = self.setting_status(panel());
        if maintenance && self.project_scope().is_none() {
            let link = disclosure_row(
                "manage-environment",
                name(env),
                Some(Icon::Monitor.settings("server.rack", p.text)),
                Some(p.muted(self.local("Server and provider updates"))),
                p.muted,
            )
            .on_click(
                cx.listener(move |this, _, _, cx| this.settings_page(Page::Environment(owner), cx)),
            );
            body = body.child(p.section(self.local("Manage environments"), p.group().child(link)));
        } else if self.project_scope().is_none() {
            body = body.child(p.muted(name(env)));
        }
        if env.status != Status::Connected || !env.access.read || env.info.is_none() {
            return body.child(p.muted("Connect to this environment to load settings."));
        }
        if maintenance {
            let rows = UPDATES.iter().enumerate().map(|(i, s)| {
                self.server_switch(env, s, false, cx)
                    .when(i != 0, |d| d.border_t_1().border_color(rgb(p.line)))
            });
            body.child(p.section(self.local("Updates"), p.group().children(rows)))
        } else {
            for (title, s) in ["Pull requests", "Default branch", "Clones"]
                .into_iter()
                .zip(SOURCE)
            {
                body = body.child(p.section(
                    self.local(title),
                    p.group().child(self.server_switch(env, s, false, cx)),
                ));
            }
            body
        }
    }

    pub(super) fn labs_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let sidebar = p
            .switch_row(
                "boring-sidebar",
                self.local("Boring sidebar (group by project)"),
                "",
                (Icon::Projects, "folder"),
                self.settings.prefs.boring_sidebar,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.settings.prefs.boring_sidebar = !this.settings.prefs.boring_sidebar;
                this.save_preferences(cx);
            }));
        let mut body=self.setting_status(panel()).child(p.section(self.local("Sidebar"),p.group().child(sidebar)))
.child(p.muted(self.local("Group sidebar threads into project folders. Pinned threads stay on top, and Snoozed and Settled stay below the folders.")).px(px(7.)));
        let supported = |key| {
            self.environments.iter().filter(move |e| {
                e.status == Status::Connected
                    && e.access.read
                    && e.info.as_ref().is_some_and(|i| i.threads.supports(key))
            })
        };
        for s in LABS {
            let mut machines = supported(s.key).peekable();
            if machines.peek().is_none() {
                continue;
            }
            let card = p
                .group()
                .children(machines.map(|env| self.server_switch(env, s, true, cx)));
            body = body
                .child(p.section(format!("Beta: {}", self.local(s.title)), card))
                .child(p.muted(self.local(s.detail)).px(px(7.)));
        }
        for env in supported(Key::Feedback) {
            let values = &env.info.as_ref().unwrap().threads;
            let owner = env.id;
            let mut card = p.group();
            for (mode, title, detail) in [
                ("off", "Off", "Agents send no feedback to the T3 team."),
                (
                    "on-request",
                    "When I ask",
                    "When you ask, you see a short report and send it if you approve.",
                ),
                (
                    "auto",
                    "Automatic",
                    "Agents also report T3 Code problems they hit on their own.",
                ),
            ] {
                let selected = values.get(Key::Feedback)["mode"] == mode;
                let row = p.choice(
                    format!("agent-feedback-{owner}-{mode}"),
                    self.local(title),
                    &self.local(detail),
                    selected,
                    mode != "off",
                );
                let change = Change {
                    key: Key::Feedback,
                    value: json!({"mode":mode}),
                };
                card = card.child(
                    if env.access.settings_write
                        && self.settings.pending.is_none()
                        && values.allows(&change)
                    {
                        row.on_click(cx.listener(move |this, _, _, cx| {
                            this.choose_setting(owner, change.clone(), cx)
                        }))
                    } else {
                        row.opacity(0.55)
                    },
                );
            }
            body = body.child(p.section(format!("Beta: Agent feedback · {}", name(env)), card));
            if values.locked(Key::Feedback) || !env.access.settings_write {
                body = body.child(p.muted(if values.locked(Key::Feedback) {
                    "Managed by your organization."
                } else {
                    "This connection has read-only access."
                }));
            }
        }
        body
    }
}
