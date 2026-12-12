//! The Labs tab: `LabsSettingsPanel` under the scope sentence.
//! The panel owns its select menu, pickers and focus handles, so the other tabs stay untouched.

use super::components::{group, row, scoped_switch, section, switch};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::permissions::ScopeRequirement;
use crate::settings_labs::{
    self as labs, GUEST_LINKS, LINKED_ENVIRONMENTS, LabsSettings, Link, MCP_GATEWAY, Piece, Reach,
    SIMLOCK_HOSTS, ServerFlags, ServerKey,
};
use gpui::{EventEmitter, HighlightStyle, InteractiveText, StyledText, UnderlineStyle};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What the panel asks of the dialog.
pub enum LabsEvent {
    /// An inline link to another section.
    OpenSection(Section),
}

struct PendingWrite {
    environment: String,
    key: ServerKey,
    requested: bool,
}

pub struct LabsPanel {
    actions: ActionSender,
    settings: LabsSettings,
    flags: Option<ServerFlags>,
    active: bool,
    /// Each connected environment's Labs flags and policy, read from its own server config.
    configs: HashMap<String, ServerFlags>,
    config_requests: HashMap<u64, String>,
    config_attempted: HashSet<String>,
    scope: Entity<ScopeBar>,
    wide: bool,
    /// The value shown while a server write is pending.
    pending: HashMap<u64, PendingWrite>,
    #[cfg(test)]
    test_senders: HashMap<String, ActionSender>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<LabsEvent> for LabsPanel {}

impl LabsPanel {
    pub fn new(actions: ActionSender, scope: Entity<ScopeBar>, cx: &mut Context<Self>) -> Self {
        let observed = cx.observe(&scope, |this, _, cx| {
            this.refresh_configs(cx);
            cx.notify();
        });
        Self {
            actions,
            settings: LabsSettings::load(),
            flags: None,
            active: false,
            configs: HashMap::new(),
            config_requests: HashMap::new(),
            config_attempted: HashSet::new(),
            scope,
            wide: true,
            pending: HashMap::new(),
            #[cfg(test)]
            test_senders: HashMap::new(),
            _subscriptions: vec![observed],
        }
    }

    /// Re-reads the file and closes any menu, as the dialog does when it opens.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.settings = LabsSettings::load();
        self.config_attempted.retain(|id| {
            self.config_requests
                .values()
                .any(|requested| requested == id)
        });
        self.refresh_configs(cx);
        cx.notify();
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    /// Linked configs are only read while the Labs tab is on screen.
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active != active {
            self.active = active;
            if active {
                self.refresh_configs(cx);
            }
            cx.notify();
        }
    }

    /// The attached environment's flags, as the status carries them.
    pub fn set_flags(&mut self, flags: Option<ServerFlags>, cx: &mut Context<Self>) {
        if self.flags != flags {
            self.flags = flags;
            match &self.flags {
                Some(flags) => {
                    self.configs.insert("primary".to_owned(), flags.clone());
                }
                None => {
                    self.configs.remove("primary");
                    self.pending
                        .retain(|_, pending| pending.environment != "primary");
                }
            }
            cx.notify();
        }
        if self.active {
            self.refresh_configs(cx);
        }
    }

    /// The environments this app can write: the attached one, plus linked environments with a
    /// live authenticated connection. Linked configs are read once and cached.
    fn refresh_configs(&mut self, cx: &mut Context<Self>) {
        let data = self.scope.read(cx).data().clone();
        let readable: HashSet<&str> = data
            .environments
            .iter()
            .filter(|environment| {
                environment.connected
                    && environment
                        .permission
                        .grants(ScopeRequirement::OrchestrationRead)
            })
            .map(|environment| environment.id.as_str())
            .collect();
        self.configs
            .retain(|id, _| id == "primary" || readable.contains(id.as_str()));
        self.config_attempted
            .retain(|id| readable.contains(id.as_str()));
        self.config_requests
            .retain(|_, id| readable.contains(id.as_str()));
        self.pending.retain(|_, pending| {
            pending.environment == "primary" || readable.contains(pending.environment.as_str())
        });
        if !self.active {
            return;
        }
        for environment in data.environments.iter().filter(|environment| {
            environment.id != "primary" && readable.contains(environment.id.as_str())
        }) {
            if self.configs.contains_key(&environment.id)
                || self.config_attempted.contains(&environment.id)
            {
                continue;
            }
            let Some(sender) = self.action_sender(&environment.id) else {
                continue;
            };
            let token = labs::next_token();
            if sender
                .try_send(Action::Call {
                    token,
                    call: Call::GetConfig,
                    payload: json!({}),
                })
                .is_ok()
            {
                self.config_attempted.insert(environment.id.clone());
                self.config_requests.insert(token, environment.id.clone());
            }
        }
    }

    fn action_sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            return Some(self.actions.clone());
        }
        #[cfg(test)]
        if let Some(sender) = self.test_senders.get(environment) {
            return Some(sender.clone());
        }
        crate::environments::sender(environment)
    }

    /// Scope data with `writable` reflecting the channels this panel can actually send on.
    /// Only the MCP gateway uses linked environments so far; the older Labs rows keep their
    /// attached-environment behavior.
    fn writable_data(&self, key: ServerKey, cx: &App) -> labs::ScopeData {
        let mut data = self.scope.read(cx).data().clone();
        for environment in &mut data.environments {
            if environment.id == "primary" {
                environment.writable = environment.connected;
            } else if key == ServerKey::McpGateway {
                environment.writable =
                    environment.connected && self.action_sender(&environment.id).is_some();
            } else {
                environment.writable = false;
            }
        }
        data
    }

    fn scoped_targets(&self, key: ServerKey, cx: &App) -> Result<Vec<String>, String> {
        let data = self.writable_data(key, cx);
        let scope = self.scope.read(cx);
        match labs::reach(key, scope.search(), &data) {
            Reach::Targets(targets) => Ok(targets),
            Reach::Inert(message) => Err(message),
        }
    }

    fn managed_reason(&self, key: ServerKey, targets: &[String]) -> Option<String> {
        targets.iter().find_map(|id| {
            self.configs
                .get(id)
                .filter(|flags| flags.locked.contains(&key))
                .map(|flags| match &flags.managed_organization {
                    Some(organization) if !organization.is_empty() => {
                        format!("Managed by {organization}.")
                    }
                    _ => "This setting is managed by your organization.".to_owned(),
                })
        })
    }

    /// Scope, managed policy, permission and config availability for one write.
    fn target_ids(&self, key: ServerKey, cx: &App) -> Result<Vec<String>, String> {
        let targets = self.scoped_targets(key, cx)?;
        if let Some(message) = self.managed_reason(key, &targets) {
            return Err(message);
        }
        if key == ServerKey::McpGateway {
            let data = self.writable_data(key, cx);
            if let Some(message) = labs::settings_write_block(&data, &targets) {
                return Err(message);
            }
        }
        if targets.iter().any(|id| !self.configs.contains_key(id)) {
            return Err("Loading server settings…".to_owned());
        }
        Ok(targets)
    }

    fn displayed(&self, key: ServerKey, environment: &str) -> bool {
        let mut value = self
            .configs
            .get(environment)
            .is_some_and(|flags| flags.get(key));
        let mut pending: Vec<(u64, bool)> = self
            .pending
            .iter()
            .filter(|(_, pending)| pending.environment == environment && pending.key == key)
            .map(|(token, pending)| (*token, pending.requested))
            .collect();
        pending.sort_by_key(|(token, _)| *token);
        for (_, requested) in pending {
            value = requested;
        }
        value
    }

    fn gateway_value_in_scope(&self, cx: &App) -> Option<bool> {
        let key = ServerKey::McpGateway;
        let targets = self.scoped_targets(key, cx).unwrap_or_default();
        let mut values = targets
            .iter()
            .filter(|id| self.configs.contains_key(*id))
            .map(|id| self.displayed(key, id));
        let first = values
            .next()
            .unwrap_or_else(|| self.flags.as_ref().is_some_and(|flags| flags.get(key)));
        values.all(|value| value == first).then_some(first)
    }

    /// The outcome of a config read or a server write: a failure puts the switch back.
    pub fn on_call(&mut self, token: u64, event: crate::status::CallEvent, cx: &mut Context<Self>) {
        use crate::status::CallEvent;
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if let Some(environment) = self.config_requests.remove(&token) {
            if let CallEvent::Done(value) = event {
                if let Ok(config) = crate::providers::Catalog::decode(value) {
                    self.configs.insert(environment, config.labs_flags());
                }
            }
            cx.notify();
            return;
        }
        let Some(pending) = self.pending.remove(&token) else {
            return;
        };
        if let (Some(flags), CallEvent::Done(settings)) =
            (self.configs.get_mut(&pending.environment), event)
        {
            flags.set(
                pending.key,
                settings[pending.key.wire()]
                    .as_bool()
                    .unwrap_or(pending.requested),
            );
        }
        cx.notify();
    }

    fn update(&mut self, change: impl FnOnce(&mut LabsSettings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        self.settings.save();
        cx.notify();
    }

    fn link(&mut self, link: Link, cx: &mut Context<Self>) {
        match link {
            Link::Section(section) => cx.emit(LabsEvent::OpenSection(section)),
            Link::External(url) => cx.open_url(url),
        }
    }

    fn read_only_reason(&self, key: ServerKey, cx: &App) -> Option<String> {
        let targets = match self.target_ids(key, cx) {
            Ok(targets) => targets,
            Err(message) => return Some(message),
        };
        self.pending
            .values()
            .any(|pending| pending.key == key && targets.contains(&pending.environment))
            .then(|| "Saving".into())
    }

    fn show_fast_worktree_checkout(&self, cx: &App) -> bool {
        let scope = self.scope.read(cx);
        let eligible_scope = match labs::resolve(scope.search(), scope.data()) {
            labs::Scope::All => scope
                .data()
                .environments
                .iter()
                .filter(|env| env.connected)
                .all(|env| env.id == "primary"),
            labs::Scope::Environment(id) => id == "primary",
            _ => false,
        };
        eligible_scope
            && self
                .flags
                .as_ref()
                .is_some_and(|flags| flags.fast_worktree_checkout_supported)
    }

    fn toggle_server(&mut self, key: ServerKey, cx: &mut Context<Self>) {
        if key == ServerKey::FastWorktreeCheckout && !self.show_fast_worktree_checkout(cx) {
            return;
        }
        let Ok(targets) = self.target_ids(key, cx) else {
            return;
        };
        if self
            .pending
            .values()
            .any(|pending| pending.key == key && targets.contains(&pending.environment))
        {
            return;
        }
        let Some(representative) = targets
            .iter()
            .find(|id| id.as_str() == "primary")
            .or_else(|| targets.first())
        else {
            return;
        };
        let requested = if key == ServerKey::McpGateway {
            !self.gateway_value_in_scope(cx).unwrap_or(false)
        } else {
            !self.displayed(key, representative)
        };
        let mut sent = false;
        for environment in targets {
            let Some(sender) = self.action_sender(&environment) else {
                continue;
            };
            let token = labs::next_token();
            let action = Action::Call {
                token,
                call: Call::UpdateSettings,
                payload: key.patch(requested),
            };
            if sender.try_send(action).is_ok() {
                self.pending.insert(
                    token,
                    PendingWrite {
                        environment,
                        key,
                        requested,
                    },
                );
                sent = true;
            }
        }
        if sent {
            cx.notify();
        }
    }

    fn flag(
        &self,
        id: &'static str,
        checked: bool,
        toggle: fn(&mut LabsSettings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        switch(
            id,
            checked,
            Rc::new(move |_, cx| view.update(cx, |this, cx| this.update(toggle, cx))),
            window,
            cx,
        )
    }

    /// `ScopedSwitch` on an environment-wide key: inert, at half opacity under a tooltip, when
    /// the scope cannot write it (settingsLayout.tsx:405-448).
    fn server_switch(
        &self,
        id: &'static str,
        key: ServerKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let checked = if key == ServerKey::McpGateway {
            self.gateway_value_in_scope(cx)
        } else {
            Some(
                self.pending
                    .values()
                    .find(|pending| pending.key == key)
                    .map(|pending| pending.requested)
                    .unwrap_or_else(|| {
                        let scope = self.scope.read(cx);
                        scope
                            .search()
                            .machine
                            .as_deref()
                            .is_none_or(|id| id == "primary")
                            && self.flags.as_ref().is_some_and(|flags| flags.get(key))
                    }),
            )
        };
        match self.read_only_reason(key, cx) {
            None => scoped_switch(
                id,
                checked,
                Rc::new(move |_, cx| view.update(cx, |this, cx| this.toggle_server(key, cx))),
                window,
                cx,
            ),
            Some(message) => div()
                .id((id, 1usize))
                .opacity(0.5)
                .tooltip(tooltip(message))
                .child(scoped_switch(id, checked, Rc::new(|_, _| {}), window, cx))
                .into_any_element(),
        }
    }

    /// A description with inline links: `underline underline-offset-2`.
    fn linked(
        &self,
        id: &'static str,
        pieces: &'static [Piece],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = Tokens::of(cx).muted_foreground;
        let mut text = String::new();
        let mut ranges = Vec::new();
        let mut targets = Vec::new();
        for piece in pieces {
            match piece {
                Piece::Text(plain) => text.push_str(plain),
                Piece::Link(label, link) => {
                    let start = text.len();
                    text.push_str(label);
                    ranges.push(start..text.len());
                    targets.push(*link);
                }
            }
        }
        let underline = HighlightStyle {
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(muted),
                wavy: false,
            }),
            ..HighlightStyle::default()
        };
        let styled = StyledText::new(text).with_highlights(
            ranges
                .iter()
                .cloned()
                .map(|range| (range, underline))
                .collect::<Vec<_>>(),
        );
        let view = cx.entity();
        InteractiveText::new(id, styled)
            .on_click(ranges, move |index, _, cx| {
                let link = targets[index];
                view.update(cx, |this, cx| this.link(link, cx));
            })
            .into_any_element()
    }
}

impl Render for LabsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.settings;
        let wide = self.wide;
        let rows = |items: Vec<gpui::Div>| -> Vec<AnyElement> {
            items
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        };
        let mut items = vec![
            row(
                "Boring sidebar (group by project)",
                "Group sidebar threads into project folders. Pinned threads stay on top, and Snoozed and Settled stay below the folders.",
                None,
                switch(
                    "settings-boring-sidebar",
                    s.boring_checked(),
                    {
                        let view = cx.entity();
                        Rc::new(move |_, cx| {
                            view.update(cx, |this, cx| {
                                let checked = !this.settings.boring_checked();
                                this.update(|s| s.set_boring(checked), cx)
                            })
                        })
                    },
                    window,
                    cx,
                ),
                wide,
                cx,
            ),
            row(
                "Two-line folder rows",
                "In the boring sidebar, show folder threads on two lines: the title, then the branch, pull request, and agent.",
                None,
                self.flag(
                    "settings-boring-multiline",
                    s.boring_multiline,
                    |s| s.boring_multiline = !s.boring_multiline,
                    window,
                    cx,
                ),
                wide,
                cx,
            ),
            row(
                "Guest links",
                self.linked("settings-labs-guest-links", GUEST_LINKS, cx),
                None,
                self.server_switch("settings-guest-links", ServerKey::GuestSharing, window, cx),
                wide,
                cx,
            ),
            row(
                "Linked environments",
                self.linked("settings-labs-linked", LINKED_ENVIRONMENTS, cx),
                None,
                self.server_switch(
                    "settings-linked-environments",
                    ServerKey::LinkedEnvironments,
                    window,
                    cx,
                ),
                wide,
                cx,
            ),
            row(
                "Simlock device hosts (alpha)",
                self.linked("settings-labs-simlock", SIMLOCK_HOSTS, cx),
                None,
                self.server_switch(
                    "settings-simlock-hosts",
                    ServerKey::SimlockHosts,
                    window,
                    cx,
                ),
                wide,
                cx,
            ),
            row(
                "Workflows",
                "Run multi-step workflows from files in the workflows folder of this server's T3 home. Open them from the command palette. While off, nothing in that folder runs and runs wait until it is on again.",
                None,
                self.server_switch("settings-workflows", ServerKey::Workflows, window, cx),
                wide,
                cx,
            ),
            row(
                "MCP gateway",
                self.linked("settings-labs-mcp-gateway", MCP_GATEWAY, cx),
                None,
                self.server_switch("settings-mcp-gateway", ServerKey::McpGateway, window, cx),
                wide,
                cx,
            ),
        ];
        if self.show_fast_worktree_checkout(cx) {
            items.push(row(
                "Fast worktree checkout",
                "On a Mac, clone new worktrees from a checkout cached in the T3 home folder instead of writing every file. Uses Git's normal checkout when it can't. Turning it off deletes the cache.",
                None,
                self.server_switch("settings-fast-worktree", ServerKey::FastWorktreeCheckout, window, cx),
                wide,
                cx,
            ));
        }
        let beta = group(rows(items), cx);
        v_flex().w_full().child(section("Beta", beta))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement};
    use crate::projects::MachineKind;
    use crate::settings_labs::{Environment, ScopeData, ScopeSearch};
    use crate::status::CallEvent;
    fn environment(id: &str, label: &str, permission: PermissionState) -> Environment {
        Environment {
            id: id.to_owned(),
            label: label.to_owned(),
            address: format!("{id}.example:3773"),
            display_url: format!("https://{id}.example:3773"),
            machine: MachineKind::Laptop,
            connected: true,
            writable: true,
            permission,
        }
    }

    fn data(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    struct Host {
        panel: Entity<LabsPanel>,
    }

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().child(self.panel.clone())
        }
    }

    fn open_panel<'a>(
        cx: &'a mut gpui::TestAppContext,
        data: ScopeData,
        search: ScopeSearch,
        configs: Vec<(&str, ServerFlags)>,
    ) -> (
        Entity<LabsPanel>,
        async_channel::Receiver<Action>,
        &'a mut gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar.set_search_for_test(search, cx);
                bar
            });
            let panel = cx.new(|cx| {
                let mut panel = LabsPanel::new(actions.clone(), scope, cx);
                panel.settings = LabsSettings::default();
                panel.flags = configs
                    .iter()
                    .find(|(id, _)| *id == "primary")
                    .map(|(_, flags)| flags.clone());
                for (id, flags) in configs {
                    panel.configs.insert(id.to_owned(), flags);
                }
                panel
            });
            Host { panel }
        });
        let panel = cx.update(|_, cx| host.read(cx).panel.clone());
        draw(cx);
        (panel, calls, cx)
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }

    fn toggle(cx: &mut gpui::VisualTestContext, panel: &Entity<LabsPanel>, key: ServerKey) {
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.toggle_server(key, cx)));
        cx.run_until_parked();
    }

    fn drain_calls(calls: &async_channel::Receiver<Action>) -> Vec<(u64, Call, serde_json::Value)> {
        let mut found = Vec::new();
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                token,
                call,
                payload,
            } = action
            {
                found.push((token, call, payload));
            }
        }
        found
    }

    fn displayed(
        cx: &mut gpui::VisualTestContext,
        panel: &Entity<LabsPanel>,
        environment: &str,
    ) -> bool {
        cx.update(|_, cx| panel.read(cx).displayed(ServerKey::McpGateway, environment))
    }

    #[gpui::test]
    fn mcp_gateway_writes_the_primary_and_rolls_back_a_failed_write(cx: &mut gpui::TestAppContext) {
        let permission = PermissionState::granted(ScopeRequirement::SettingsWrite);
        let (panel, calls, cx) = open_panel(
            cx,
            data(vec![environment("primary", "Primary", permission)]),
            ScopeSearch::default().select_environment("primary"),
            vec![("primary", ServerFlags::default())],
        );

        toggle(cx, &panel, ServerKey::McpGateway);
        let writes = drain_calls(&calls);
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].1, Call::UpdateSettings);
        assert_eq!(writes[0].2, json!({"patch": {"mcpGatewayEnabled": true}}));
        assert!(displayed(cx, &panel, "primary"));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    writes[0].0,
                    CallEvent::Done(json!({"mcpGatewayEnabled": true})),
                    cx,
                );
            });
        });
        assert!(displayed(cx, &panel, "primary"));

        toggle(cx, &panel, ServerKey::McpGateway);
        let writes = drain_calls(&calls);
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].2, json!({"patch": {"mcpGatewayEnabled": false}}));
        assert!(!displayed(cx, &panel, "primary"));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(writes[0].0, CallEvent::Failed("nope".to_owned()), cx);
            });
        });
        assert!(displayed(cx, &panel, "primary"));
        assert!(cx.update(|_, cx| panel.read(cx).pending.is_empty()));
    }

    #[gpui::test]
    fn mcp_gateway_reads_and_writes_a_linked_environment(cx: &mut gpui::TestAppContext) {
        let (panel, calls, cx) = open_panel(
            cx,
            data(vec![
                environment(
                    "primary",
                    "Primary",
                    PermissionState::granted(ScopeRequirement::SettingsWrite),
                ),
                environment("linked", "Linked", PermissionState::Unknown),
            ]),
            ScopeSearch::default().select_environment("linked"),
            vec![
                ("primary", ServerFlags::default()),
                ("linked", ServerFlags::default()),
            ],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .test_senders
                    .insert("linked".to_owned(), linked_actions);
                panel.configs.remove("linked");
                panel.set_active(true, cx);
            });
        });
        assert!(drain_calls(&linked_calls).is_empty());
        cx.update(|_, cx| {
            let scope = panel.read(cx).scope.clone();
            scope.update(cx, |scope, cx| {
                scope.set_environment_permission(
                    "linked",
                    PermissionState::Known(crate::permissions::SessionGrants::from_permissions(
                        vec![
                            ScopeRequirement::OrchestrationRead.as_str().to_owned(),
                            ScopeRequirement::SettingsWrite.as_str().to_owned(),
                        ],
                    )),
                    cx,
                )
            });
        });
        cx.run_until_parked();

        let reads = drain_calls(&linked_calls);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].1, Call::GetConfig);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    reads[0].0,
                    CallEvent::Done(json!({"settings": {"mcpGatewayEnabled": true}})),
                    cx,
                );
            });
        });
        assert!(displayed(cx, &panel, "linked"));
        assert!(drain_calls(&calls).is_empty());

        toggle(cx, &panel, ServerKey::McpGateway);
        let writes = drain_calls(&linked_calls);
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].1, Call::UpdateSettings);
        assert_eq!(writes[0].2, json!({"patch": {"mcpGatewayEnabled": false}}));
        assert!(drain_calls(&calls).is_empty());

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    writes[0].0,
                    CallEvent::Done(json!({"mcpGatewayEnabled": false})),
                    cx,
                );
            });
        });
        assert!(!displayed(cx, &panel, "linked"));

        cx.update(|_, cx| {
            let scope = panel.read(cx).scope.clone();
            scope.update(cx, |scope, cx| scope.set_scope(ScopeSearch::default(), cx));
            panel.update(cx, |panel, cx| {
                panel.set_flags(
                    Some(ServerFlags {
                        mcp_gateway: true,
                        ..ServerFlags::default()
                    }),
                    cx,
                );
                assert_eq!(panel.gateway_value_in_scope(cx), None);
            });
        });
        toggle(cx, &panel, ServerKey::McpGateway);
        for receiver in [&calls, &linked_calls] {
            let writes = drain_calls(receiver);
            assert_eq!(writes.len(), 1);
            assert_eq!(writes[0].2, json!({"patch": {"mcpGatewayEnabled": true}}));
        }
    }

    #[gpui::test]
    fn mcp_gateway_respects_managed_policy_and_permission(cx: &mut gpui::TestAppContext) {
        let permission = PermissionState::granted(ScopeRequirement::SettingsWrite);
        let mut managed = ServerFlags::default();
        managed.locked.insert(ServerKey::McpGateway);
        managed.managed_organization = Some("Example".to_owned());
        let (panel, calls, cx) = open_panel(
            cx,
            data(vec![environment("primary", "Primary", permission)]),
            ScopeSearch::default().select_environment("primary"),
            vec![("primary", managed)],
        );
        let reason = cx.update(|_, cx| panel.read(cx).read_only_reason(ServerKey::McpGateway, cx));
        assert_eq!(reason.as_deref(), Some("Managed by Example."));
        toggle(cx, &panel, ServerKey::McpGateway);
        assert!(drain_calls(&calls).is_empty());

        let (panel, calls, cx) = open_panel(
            cx,
            data(vec![environment(
                "primary",
                "Primary",
                PermissionState::denied(),
            )]),
            ScopeSearch::default().select_environment("primary"),
            vec![("primary", ServerFlags::default())],
        );
        let reason = cx.update(|_, cx| panel.read(cx).read_only_reason(ServerKey::McpGateway, cx));
        assert!(
            reason
                .as_deref()
                .is_some_and(|message| message.contains("lacks permission"))
        );
        toggle(cx, &panel, ServerKey::McpGateway);
        assert!(drain_calls(&calls).is_empty());
    }
}
