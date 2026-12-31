//! The Labs tab: `LabsSettingsPanel` under the scope sentence.
//! The panel owns its select menu, pickers and focus handles, so the other tabs stay untouched.

use super::components::{
    HoverHandler, KeyHandler, Menu as MenuSpec, PickHandler, SelectTrigger, group,
    reset_button_labeled, row, scoped_switch, section, select_menu, switch, tab_stop,
};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::localization::{format, key_or_text, settings_text as tr};
use crate::permissions::ScopeRequirement;
use crate::settings_labs::{
    self as labs, AgentFeedbackMode, DEFAULT_WORKFLOW_SKIPPED_RUNS_KEPT, GUEST_LINKS,
    LINKED_ENVIRONMENTS, LabsSettings, Link, MAX_WORKFLOW_SKIPPED_RUNS_KEPT, MCP_GATEWAY, Piece,
    Reach, SIMLOCK_HOSTS, Scope, ServerFlags, ServerKey, ServerValue, THREAD_GROUPS,
};
use gpui::{
    Anchor, ElementId, EventEmitter, HighlightStyle, InteractiveText, StyledText, UnderlineStyle,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::popover::Popover;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What the panel asks of the dialog.
#[derive(Clone, Debug)]
pub enum LabsEvent {
    /// An inline link to another section.
    OpenSection(Section),
    /// The device setting changed, so the main window can update its menus.
    PopoutWindowsChanged(bool),
}

struct PendingWrite {
    environment: String,
    key: ServerKey,
    requested: ServerValue,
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
    skipped_runs_input: Entity<InputState>,
    skipped_runs_scope: labs::ScopeSearch,
    /// The text last written to the skipped-runs input, so a server update can tell whether
    /// the user has edited it since.
    skipped_runs_shown: String,
    skipped_runs_placeholder: String,
    /// The user's uncommitted edit. Focus moves before GPUI dispatches the blur, so render's
    /// sync must not put the setting back before the blur can commit this.
    skipped_runs_draft: Option<String>,
    agent_feedback_menu: Option<usize>,
    #[cfg(test)]
    test_senders: HashMap<String, ActionSender>,
    #[cfg(test)]
    test_focus_sink: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<LabsEvent> for LabsPanel {}

impl LabsPanel {
    pub fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observed = cx.observe(&scope, |this, _, cx| {
            this.refresh_configs(cx);
            cx.notify();
        });
        let skipped_runs_scope = scope.read(cx).search().clone();
        let skipped_runs_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("Skipped runs kept")));
        let skipped_runs_focus = skipped_runs_input.read(cx).focus_handle(cx);
        let skipped_runs_blur =
            cx.on_focus_out(&skipped_runs_focus, window, |this, _, window, cx| {
                this.commit_skipped_runs(window, cx)
            });
        let input_events = cx.subscribe_in(
            &skipped_runs_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.skipped_runs_draft =
                        Some(this.skipped_runs_input.read(cx).value().to_string());
                }
                InputEvent::PressEnter { .. } => this.commit_skipped_runs(window, cx),
                _ => {}
            },
        );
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
            skipped_runs_input,
            skipped_runs_scope,
            skipped_runs_shown: String::new(),
            skipped_runs_placeholder: String::new(),
            skipped_runs_draft: None,
            agent_feedback_menu: None,
            #[cfg(test)]
            test_senders: HashMap::new(),
            #[cfg(test)]
            test_focus_sink: cx.new(|cx| InputState::new(window, cx)),
            _subscriptions: vec![observed, skipped_runs_blur, input_events],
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
    /// Multi-environment Labs rows use linked environments; the older rows keep their
    /// attached-environment behavior.
    fn writable_data(&self, key: ServerKey, cx: &App) -> labs::ScopeData {
        let mut data = self.scope.read(cx).data().clone();
        for environment in &mut data.environments {
            if key == ServerKey::ThreadGroups {
                environment.writable = environment.connected
                    && (environment.id == "primary"
                        || self.action_sender(&environment.id).is_some())
                    && self
                        .configs
                        .get(&environment.id)
                        .is_some_and(|flags| flags.thread_groups_supported);
            } else if environment.id == "primary" {
                environment.writable = environment.connected;
            } else if key == ServerKey::McpGateway {
                environment.writable =
                    environment.connected && self.action_sender(&environment.id).is_some();
            } else if key.is_multi_environment() {
                environment.writable = environment.connected
                    && self.action_sender(&environment.id).is_some()
                    && self.configs.contains_key(&environment.id);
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
                        format("004b2b37fbbf025e", &[("organization", organization)])
                            .unwrap_or_else(|| format!("Managed by {organization}."))
                    }
                    _ => tr("This setting is managed by your organization."),
                })
        })
    }

    /// Scope, managed policy, permission and config availability for one write.
    fn target_ids(&self, key: ServerKey, cx: &App) -> Result<Vec<String>, String> {
        let mut targets = self.scoped_targets(key, cx)?;
        if key == ServerKey::ThreadGroups {
            targets.retain(|id| {
                self.configs
                    .get(id)
                    .is_some_and(|flags| flags.thread_groups_supported)
            });
            if targets.is_empty() {
                return Err("Thread groups needs a newer server on the selected machine.".into());
            }
        }
        if let Some(message) = self.managed_reason(key, &targets) {
            return Err(message);
        }
        if key.is_multi_environment() {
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

    fn displayed_value(&self, key: ServerKey, environment: &str) -> ServerValue {
        let mut value = self
            .configs
            .get(environment)
            .map(|flags| flags.value(key))
            .unwrap_or_else(|| ServerFlags::default().value(key));
        let mut pending: Vec<(u64, ServerValue)> = self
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

    fn displayed(&self, key: ServerKey, environment: &str) -> bool {
        self.displayed_value(key, environment)
            .as_bool()
            .unwrap_or(false)
    }

    fn connected_targets(&self, cx: &App) -> Vec<String> {
        let scope = self.scope.read(cx);
        let data = scope.data();
        let resolved = labs::resolve(scope.search(), data);
        data.environments
            .iter()
            .filter(|environment| {
                environment.connected
                    && match &resolved {
                        Scope::All => true,
                        Scope::Environment(id) => &environment.id == id,
                        Scope::Project(ids) => ids.contains(&environment.id),
                        Scope::Unavailable(_) => false,
                    }
            })
            .map(|environment| environment.id.clone())
            .collect()
    }

    fn read_targets(&self, cx: &App) -> Vec<String> {
        self.connected_targets(cx)
            .into_iter()
            .filter(|id| self.configs.contains_key(id))
            .collect()
    }

    /// The value every loaded environment in scope agrees on. `None` when there are no
    /// environments or they are mixed.
    fn scoped_value(&self, key: ServerKey, cx: &App) -> Option<ServerValue> {
        let targets = self.read_targets(cx);
        let first = self.displayed_value(key, targets.first()?);
        targets
            .iter()
            .all(|id| self.displayed_value(key, id) == first)
            .then_some(first)
    }

    fn is_mixed(&self, key: ServerKey, cx: &App) -> bool {
        let targets = self.read_targets(cx);
        let Some(first) = targets.first() else {
            return false;
        };
        let first = self.displayed_value(key, first);
        targets
            .iter()
            .any(|id| self.displayed_value(key, id) != first)
    }

    /// The web's `useScopedSettings()` reads the primary when it is in scope, else the first
    /// connected environment.
    fn representative_value(&self, key: ServerKey, cx: &App) -> Option<ServerValue> {
        let targets = self.read_targets(cx);
        let representative = targets
            .iter()
            .find(|id| id.as_str() == "primary")
            .or_else(|| targets.first())?;
        Some(self.displayed_value(key, representative))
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

    /// Whether any loaded machine supports the Thread groups beta.
    fn thread_groups_available(&self) -> bool {
        self.configs
            .values()
            .any(|flags| flags.thread_groups_supported)
    }

    /// One value across the machines in scope that support Thread groups, or None when mixed.
    fn thread_groups_value_in_scope(&self, cx: &App) -> Option<bool> {
        let targets: Vec<String> = self
            .connected_targets(cx)
            .into_iter()
            .filter(|id| {
                self.configs
                    .get(id)
                    .is_some_and(|flags| flags.thread_groups_supported)
            })
            .collect();
        let first = self.displayed(ServerKey::ThreadGroups, targets.first()?);
        targets
            .iter()
            .all(|id| self.displayed(ServerKey::ThreadGroups, id) == first)
            .then_some(first)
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
            flags.apply_settings(pending.key, &settings, pending.requested);
        }
        cx.notify();
    }

    fn update(&mut self, change: impl FnOnce(&mut LabsSettings), cx: &mut Context<Self>) {
        let was_enabled = self.settings.thread_popout_windows;
        change(&mut self.settings);
        self.settings.save();
        if self.settings.thread_popout_windows != was_enabled {
            cx.emit(LabsEvent::PopoutWindowsChanged(
                self.settings.thread_popout_windows,
            ));
        }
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
            .then(|| tr("Saving"))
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
        let requested = match key {
            ServerKey::McpGateway => !self.gateway_value_in_scope(cx).unwrap_or(false),
            ServerKey::PromptSuggestions | ServerKey::ThreadGroups => {
                if key == ServerKey::ThreadGroups {
                    !self.thread_groups_value_in_scope(cx).unwrap_or(false)
                } else {
                    !self
                        .scoped_value(key, cx)
                        .and_then(ServerValue::as_bool)
                        .unwrap_or(false)
                }
            }
            _ => {
                let Ok(targets) = self.target_ids(key, cx) else {
                    return;
                };
                let Some(representative) = targets
                    .iter()
                    .find(|id| id.as_str() == "primary")
                    .or_else(|| targets.first())
                else {
                    return;
                };
                !self.displayed(key, representative)
            }
        };
        self.write_value(key, ServerValue::Bool(requested), cx);
    }

    fn write_value(&mut self, key: ServerKey, requested: ServerValue, cx: &mut Context<Self>) {
        if key == ServerKey::AgentFeedback && !self.agent_feedback_available(cx) {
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
        let payload = match requested {
            ServerValue::Bool(value) => key.patch(value),
            ServerValue::Count(value) => key.patch(value),
            ServerValue::Feedback(mode) => key.patch(json!({"mode": mode.wire()})),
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
                payload: payload.clone(),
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
        let checked = match key {
            ServerKey::McpGateway => self.gateway_value_in_scope(cx),
            ServerKey::PromptSuggestions => {
                self.scoped_value(key, cx).and_then(ServerValue::as_bool)
            }
            ServerKey::ThreadGroups => self.thread_groups_value_in_scope(cx),
            _ => {
                let scope = self.scope.read(cx);
                Some(
                    scope
                        .search()
                        .machine
                        .as_deref()
                        .is_none_or(|id| id == "primary")
                        && self.displayed(key, "primary"),
                )
            }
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
        catalog_key: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = Tokens::of(cx).muted_foreground;
        let mut text = String::new();
        let mut ranges = Vec::new();
        let mut targets = Vec::new();
        if let Some(localized) = catalog_key.and_then(|key| format(key, &[])) {
            text = localized;
            let mut offset = 0;
            for piece in pieces {
                if let Piece::Link(label, link) = piece {
                    let Some(localized_label) = localized_link_label(label, &text, offset) else {
                        break;
                    };
                    let start = offset + text[offset..].find(&localized_label).unwrap();
                    let end = start + localized_label.len();
                    ranges.push(start..end);
                    targets.push(*link);
                    offset = end;
                }
            }
        } else {
            for piece in pieces {
                match piece {
                    Piece::Text(plain) => text.push_str(&tr(plain)),
                    Piece::Link(label, link) => {
                        let start = text.len();
                        text.push_str(&tr(label));
                        ranges.push(start..text.len());
                        targets.push(*link);
                    }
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

    fn workflows_enabled(&self, cx: &App) -> bool {
        self.representative_value(ServerKey::Workflows, cx)
            .and_then(ServerValue::as_bool)
            .unwrap_or(false)
    }

    fn skipped_runs_counts(&self, cx: &App) -> Vec<u32> {
        self.read_targets(cx)
            .iter()
            .filter_map(|id| {
                self.displayed_value(ServerKey::WorkflowSkippedRuns, id)
                    .as_count()
            })
            .collect()
    }

    fn skipped_runs_mixed(&self, cx: &App) -> bool {
        let values = self.skipped_runs_counts(cx);
        values
            .first()
            .is_some_and(|first| values.iter().any(|value| value != first))
    }

    fn skipped_runs_display_text(&self, cx: &App) -> (String, String) {
        let values = self.skipped_runs_counts(cx);
        let Some(first) = values.first().copied() else {
            return (String::new(), String::new());
        };
        if self.skipped_runs_mixed(cx) {
            (String::new(), key_or_text("bb45f1f3e73b1a88", "Mixed"))
        } else {
            (first.to_string(), String::new())
        }
    }

    /// Updates the input from the server values while the user is not editing it. After a
    /// commit, `shown` is the requested value, so the server's settled value replaces it
    /// even though the input keeps focus.
    fn sync_skipped_runs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if &self.skipped_runs_scope != self.scope.read(cx).search() {
            self.force_sync_skipped_runs(window, cx);
            return;
        }
        let (text, placeholder) = self.skipped_runs_display_text(cx);
        let input = self.skipped_runs_input.clone();
        let current = input.read(cx).value().to_string();
        let untouched = current == self.skipped_runs_shown;
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        if self.skipped_runs_draft.is_none()
            && (untouched || !focused)
            && (current != text || self.skipped_runs_shown != text)
        {
            self.skipped_runs_shown = text.clone();
            if current != text {
                input.update(cx, |state, cx| state.set_value(text.clone(), window, cx));
            }
        }
        if self.skipped_runs_placeholder != placeholder {
            self.skipped_runs_placeholder = placeholder.clone();
            input.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx)
            });
        }
    }

    fn force_sync_skipped_runs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.skipped_runs_scope = self.scope.read(cx).search().clone();
        let (text, placeholder) = self.skipped_runs_display_text(cx);
        self.skipped_runs_shown = text.clone();
        self.skipped_runs_placeholder = placeholder.clone();
        self.skipped_runs_draft = None;
        self.skipped_runs_input.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
            state.set_value(text, window, cx);
        });
    }

    /// Enter and blur commit. Invalid text restores the displayed value, like the web's
    /// `onValueCommitted` guard.
    fn commit_skipped_runs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if &self.skipped_runs_scope != self.scope.read(cx).search() {
            self.force_sync_skipped_runs(window, cx);
            return;
        }
        let text = self
            .skipped_runs_draft
            .take()
            .unwrap_or_else(|| self.skipped_runs_input.read(cx).value().to_string())
            .trim()
            .to_owned();
        let Some(value) = parse_skipped_runs(&text) else {
            self.force_sync_skipped_runs(window, cx);
            return;
        };
        let values = self.skipped_runs_counts(cx);
        let mixed = self.skipped_runs_mixed(cx);
        if !mixed && values.first() == Some(&value) {
            self.force_sync_skipped_runs(window, cx);
            return;
        }
        self.write_value(
            ServerKey::WorkflowSkippedRuns,
            ServerValue::Count(value),
            cx,
        );
        self.force_sync_skipped_runs(window, cx);
    }

    /// Escape discards an uncommitted edit and keeps focus, so Settings does not close.
    fn cancel_skipped_runs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let current = self.skipped_runs_input.read(cx).value().to_string();
        if current == self.skipped_runs_shown {
            self.skipped_runs_draft = None;
            return false;
        }
        self.force_sync_skipped_runs(window, cx);
        let handle = self.skipped_runs_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        true
    }

    fn skipped_runs_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" && self.cancel_skipped_runs(window, cx) {
            cx.stop_propagation();
        }
    }

    fn reset_skipped_runs(&mut self, cx: &mut Context<Self>) {
        self.write_value(
            ServerKey::WorkflowSkippedRuns,
            ServerValue::Count(DEFAULT_WORKFLOW_SKIPPED_RUNS_KEPT),
            cx,
        );
    }

    fn skipped_runs_control(&self, block: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let background = if theme.dark {
            theme.input.opacity(0.32)
        } else {
            theme.background
        };
        let mut frame = h_flex()
            .id("settings-skipped-runs-kept-input")
            .debug_selector(|| "settings-skipped-runs-kept-input".to_owned())
            .w(px(96.))
            .h(px(28.))
            .items_center()
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.input)
            .bg(background)
            .text_size(px(14.))
            .child(
                Input::new(&self.skipped_runs_input)
                    .appearance(false)
                    .bordered(false)
                    .disabled(block.is_some())
                    .h(px(26.))
                    .px_2(),
            );
        if let Some(message) = block {
            frame = frame.opacity(0.5).tooltip(tooltip(message));
        }
        let keys = cx.entity();
        h_flex()
            .items_center()
            .child(frame)
            .on_key_down(move |event, window, cx| {
                keys.update(cx, |this, cx| this.skipped_runs_key(event, window, cx))
            })
            .into_any_element()
    }

    fn skipped_runs_row(
        &self,
        wide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if !self.workflows_enabled(cx) {
            return None;
        }
        let key = ServerKey::WorkflowSkippedRuns;
        let block = self.read_only_reason(key, cx);
        let mixed = self.skipped_runs_mixed(cx);
        let kept = self
            .scoped_value(key, cx)
            .and_then(ServerValue::as_count)
            .unwrap_or(DEFAULT_WORKFLOW_SKIPPED_RUNS_KEPT);
        let reset = (block.is_none() && (mixed || kept != DEFAULT_WORKFLOW_SKIPPED_RUNS_KEPT))
            .then(|| {
                let view = cx.entity();
                reset_button_labeled(
                    "settings-skipped-runs-reset",
                    "Reset skipped runs kept to default",
                    move |_, _, cx| view.update(cx, |this, cx| this.reset_skipped_runs(cx)),
                    window,
                    cx,
                )
            });
        Some(row(
            tr("Skipped runs kept"),
            tr(
                "How many skipped runs each workflow keeps in its history. Older skipped runs are deleted; runs that did something are always kept.",
            ),
            reset,
            self.skipped_runs_control(block, cx),
            wide,
            cx,
        ))
    }

    fn agent_feedback_available(&self, cx: &App) -> bool {
        let scope = self.scope.read(cx);
        let resolved = labs::resolve(scope.search(), scope.data());
        if matches!(resolved, Scope::Project(_) | Scope::Unavailable(_)) {
            return false;
        }
        let targets = self.connected_targets(cx);
        !targets.is_empty()
            && targets.iter().all(|id| {
                self.configs
                    .get(id)
                    .is_some_and(|flags| flags.agent_feedback_supported)
            })
    }

    fn pick_agent_feedback(&mut self, index: usize, cx: &mut Context<Self>) {
        self.agent_feedback_menu = None;
        let Some(mode) = AgentFeedbackMode::ALL.get(index).copied() else {
            cx.notify();
            return;
        };
        self.write_value(ServerKey::AgentFeedback, ServerValue::Feedback(mode), cx);
    }

    fn agent_feedback_trigger_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.agent_feedback_menu.is_some()
            || !matches!(
                event.keystroke.key.as_str(),
                "enter" | "space" | "down" | "up"
            )
        {
            return;
        }
        let selected = self
            .scoped_value(ServerKey::AgentFeedback, cx)
            .and_then(ServerValue::as_feedback)
            .and_then(|mode| {
                AgentFeedbackMode::ALL
                    .iter()
                    .position(|candidate| *candidate == mode)
            })
            .unwrap_or(0);
        self.agent_feedback_menu = Some(selected);
        cx.stop_propagation();
        cx.notify();
    }

    fn agent_feedback_menu_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(highlight) = self.agent_feedback_menu else {
            return;
        };
        let count = AgentFeedbackMode::ALL.len();
        match event.keystroke.key.as_str() {
            "down" => self.agent_feedback_menu = Some((highlight + 1) % count),
            "up" => self.agent_feedback_menu = Some((highlight + count - 1) % count),
            "home" => self.agent_feedback_menu = Some(0),
            "end" => self.agent_feedback_menu = Some(count - 1),
            "enter" | "space" => {
                self.pick_agent_feedback(highlight, cx);
            }
            "escape" => self.agent_feedback_menu = None,
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn agent_feedback_control(
        &self,
        mode: AgentFeedbackMode,
        mixed: bool,
        block: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = "settings-agent-feedback";
        let labels: Vec<SharedString> = AgentFeedbackMode::ALL
            .iter()
            .map(|mode| agent_feedback_label(*mode).into())
            .collect();
        let selected = if mixed {
            usize::MAX
        } else {
            AgentFeedbackMode::ALL
                .iter()
                .position(|candidate| *candidate == mode)
                .unwrap_or(0)
        };
        let label: SharedString = if mixed {
            key_or_text("bb45f1f3e73b1a88", "Mixed").into()
        } else {
            agent_feedback_label(mode).into()
        };
        let view = cx.entity();
        let handle = tab_stop(&ElementId::from(id), window, cx);
        let on_key: KeyHandler = {
            let view = view.clone();
            Rc::new(move |event: &KeyDownEvent, _, cx| {
                view.update(cx, |this, cx| this.agent_feedback_trigger_key(event, cx));
            })
        };
        let trigger = SelectTrigger::new(id, label, 160., handle, on_key).debug_id(id);
        if let Some(message) = block {
            return div()
                .id((id, 1usize))
                .opacity(0.5)
                .tooltip(tooltip(message))
                .child(trigger)
                .into_any_element();
        }
        let open = self.agent_feedback_menu.is_some();
        let highlighted = self.agent_feedback_menu.unwrap_or(usize::MAX);
        let on_pick: PickHandler = {
            let view = view.clone();
            Rc::new(move |index, _, cx| {
                view.update(cx, |this, cx| this.pick_agent_feedback(index, cx))
            })
        };
        let on_hover: HoverHandler = {
            let view = view.clone();
            Rc::new(move |index, cx| {
                view.update(cx, |this, cx| {
                    if this.agent_feedback_menu.is_some() && this.agent_feedback_menu != Some(index)
                    {
                        this.agent_feedback_menu = Some(index);
                        cx.notify();
                    }
                });
            })
        };
        let menu_labels = labels.clone();
        let menu_keys = view.clone();
        h_flex()
            .on_key_down(move |event, _, cx| {
                menu_keys.update(cx, |this, cx| this.agent_feedback_menu_key(event, cx))
            })
            .child(
                Popover::new("settings-agent-feedback-popover")
                    .anchor(Anchor::TopRight)
                    .offset(px(4.))
                    .open(open)
                    .p_0()
                    .appearance(false)
                    .on_open_change({
                        let view = view.clone();
                        move |opened, _, cx| {
                            view.update(cx, |this, cx| {
                                if *opened {
                                    this.agent_feedback_menu =
                                        Some(if selected == usize::MAX { 0 } else { selected });
                                } else {
                                    this.agent_feedback_menu = None;
                                }
                                cx.notify();
                            });
                        }
                    })
                    .trigger(trigger)
                    .content(move |_, _, cx| {
                        select_menu(
                            &MenuSpec {
                                id: "settings-agent-feedback-item",
                                labels: menu_labels.clone(),
                                icons: vec![None; AgentFeedbackMode::ALL.len()],
                                headings: Vec::new(),
                                descriptions: vec![None; AgentFeedbackMode::ALL.len()],
                                selected,
                                highlighted,
                                width: 160.,
                                on_pick: on_pick.clone(),
                                on_hover: on_hover.clone(),
                            },
                            cx,
                        )
                    }),
            )
            .into_any_element()
    }

    fn agent_feedback_row(
        &self,
        wide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let key = ServerKey::AgentFeedback;
        let mixed = self.is_mixed(key, cx);
        let mode = self
            .scoped_value(key, cx)
            .and_then(ServerValue::as_feedback)
            .unwrap_or_default();
        let description: String = if mixed {
            tr("The selected machines use different agent feedback modes.")
        } else {
            agent_feedback_description(mode)
        };
        let block = self.read_only_reason(key, cx);
        row(
            tr("Agent feedback"),
            description,
            None,
            self.agent_feedback_control(mode, mixed, block, window, cx),
            wide,
            cx,
        )
    }
}

fn parse_skipped_runs(text: &str) -> Option<u32> {
    let value = text.parse::<i64>().ok()?;
    Some(value.clamp(0, i64::from(MAX_WORKFLOW_SKIPPED_RUNS_KEPT)) as u32)
}

fn agent_feedback_label(mode: AgentFeedbackMode) -> String {
    match mode {
        AgentFeedbackMode::Off => key_or_text("30744965b7824336", mode.label()),
        AgentFeedbackMode::OnRequest => key_or_text("67b629d0f2dcabdb", mode.label()),
        AgentFeedbackMode::Auto => key_or_text("7649181bd2173f19", mode.label()),
    }
}

fn agent_feedback_description(mode: AgentFeedbackMode) -> String {
    let source = mode.description();
    match mode {
        AgentFeedbackMode::Off => tr(source),
        AgentFeedbackMode::OnRequest => tr(source),
        AgentFeedbackMode::Auto => tr(source),
    }
}

fn localized_link_label(label: &str, text: &str, offset: usize) -> Option<String> {
    let candidates = match label {
        "Sharing & access" => vec![
            key_or_text("e3c934558953f8ae", label),
            key_or_text("b5833e5aa46f8faa", label),
        ],
        _ => vec![tr(label), label.to_owned()],
    };
    candidates
        .into_iter()
        .find(|candidate| text[offset..].contains(candidate))
}

impl Render for LabsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::settings::sync_placeholder(
            &self.skipped_runs_input,
            "Skipped runs kept",
            window,
            cx,
        );
        self.sync_skipped_runs(window, cx);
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
                tr("Boring sidebar (group by project)"),
                tr("Group sidebar threads into project folders. Pinned threads stay on top, and Snoozed and Settled stay below the folders."),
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
            )
            .debug_selector(|| {
                format!(
                    "labs-row-{}",
                    tr("Boring sidebar (group by project)")
                )
            }),
            row(
                tr("Two-line folder rows"),
                tr("In the boring sidebar, show folder threads on two lines: the title, then the branch, pull request, and agent."),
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
                tr("Thread pop-out windows"),
                tr("Right-click a thread to open it in its own window."),
                None,
                self.flag(
                    "settings-thread-popout-windows",
                    s.thread_popout_windows,
                    |s| s.thread_popout_windows = !s.thread_popout_windows,
                    window,
                    cx,
                ),
                wide,
                cx,
            ),
            row(
                tr("Guest links"),
                self.linked(
                    "settings-labs-guest-links",
                    GUEST_LINKS,
                    Some("ec7623deed751c05"),
                    cx,
                ),
                None,
                self.server_switch("settings-guest-links", ServerKey::GuestSharing, window, cx),
                wide,
                cx,
            ),
            row(
                tr("Linked environments"),
                self.linked(
                    "settings-labs-linked",
                    LINKED_ENVIRONMENTS,
                    None,
                    cx,
                ),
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
                tr("Simlock device hosts (alpha)"),
                self.linked(
                    "settings-labs-simlock",
                    SIMLOCK_HOSTS,
                    Some("ce6a3933a976ac7e"),
                    cx,
                ),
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
                key_or_text("b43641ed4dc3539a", "Workflows"),
                tr("Run multi-step workflows from files in the workflows folder of this server's T3 home. Open them from the command palette. While off, nothing in that folder runs; runs wait until it is on again."),
                None,
                self.server_switch("settings-workflows", ServerKey::Workflows, window, cx),
                wide,
                cx,
            )
            .debug_selector(|| {
                format!(
                    "labs-row-{}",
                    key_or_text("b43641ed4dc3539a", "Workflows")
                )
            }),
        ];
        if self.thread_groups_available() {
            items.insert(
                2,
                div()
                    .debug_selector(|| "settings-thread-groups-row".to_owned())
                    .child(row(
                        tr("Thread groups"),
                        self.linked("settings-labs-thread-groups", THREAD_GROUPS, None, cx),
                        None,
                        self.server_switch(
                            "settings-thread-groups",
                            ServerKey::ThreadGroups,
                            window,
                            cx,
                        ),
                        wide,
                        cx,
                    )),
            );
        }
        if let Some(skipped) = self.skipped_runs_row(wide, window, cx) {
            items.push(skipped);
        }
        items.push(row(
            tr("Suggest next prompt"),
            tr("Show a predicted next message in the empty composer after a Claude or Codex turn. Tab uses it. Each is an extra cached request on your plan. Needs Codex 0.165+. Claude threads update on restart."),
            None,
            self.server_switch(
                "settings-prompt-suggestions",
                ServerKey::PromptSuggestions,
                window,
                cx,
            ),
            wide,
            cx,
        ));
        items.push(row(
            tr("MCP gateway"),
            self.linked("settings-labs-mcp-gateway", MCP_GATEWAY, None, cx),
            None,
            self.server_switch("settings-mcp-gateway", ServerKey::McpGateway, window, cx),
            wide,
            cx,
        ));
        if self.show_fast_worktree_checkout(cx) {
            items.push(row(
                tr("Fast worktree checkout"),
                tr("On a Mac, clone new worktrees from a checkout cached in the T3 home folder instead of writing every file. Uses Git’s normal checkout when it can’t. Turning it off deletes the cache."),
                None,
                self.server_switch("settings-fast-worktree", ServerKey::FastWorktreeCheckout, window, cx),
                wide,
                cx,
            ));
        }
        if self.agent_feedback_available(cx) {
            items.push(self.agent_feedback_row(wide, window, cx));
        }
        let beta = group(rows(items), cx);
        let panel = v_flex().w_full().child(section(tr("Beta"), beta));
        #[cfg(test)]
        let panel = panel.child(
            div()
                .debug_selector(|| "test-blur-target".to_owned())
                .w(px(120.))
                .h(px(28.))
                .child(Input::new(&self.test_focus_sink)),
        );
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement};
    use crate::projects::MachineKind;
    use crate::settings_labs::{Environment, ScopeData, ScopeSearch};
    use crate::status::CallEvent;
    use gpui::EntityInputHandler;

    fn read_write() -> PermissionState {
        PermissionState::Known(crate::permissions::SessionGrants::from_permissions(vec![
            ScopeRequirement::OrchestrationRead.as_str().to_owned(),
            ScopeRequirement::SettingsWrite.as_str().to_owned(),
        ]))
    }

    #[gpui::test]
    fn the_popout_switch_emits_its_device_change(cx: &mut gpui::TestAppContext) {
        let (panel, _calls, ref mut cx) = open_panel(
            cx,
            data(vec![environment("primary", "Primary", read_write())]),
            ScopeSearch {
                project: None,
                machine: None,
            },
            Vec::new(),
        );
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let _subscription = cx.update(|_, cx| {
            let events = events.clone();
            cx.subscribe(&panel, move |_, event: &LabsEvent, _| {
                if let LabsEvent::PopoutWindowsChanged(enabled) = event {
                    events.borrow_mut().push(*enabled);
                }
            })
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.update(|settings| settings.thread_popout_windows = true, cx);
            });
        });
        assert_eq!(events.borrow().as_slice(), [true]);
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }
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

    fn open_panel(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
        search: ScopeSearch,
        configs: Vec<(&str, ServerFlags)>,
    ) -> (
        Entity<LabsPanel>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar.set_search_for_test(search, cx);
                bar
            });
            let panel = cx.new(|cx| {
                let mut panel = LabsPanel::new(actions.clone(), scope, window, cx);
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
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        (panel, calls, cx)
    }

    fn blur_input(cx: &mut gpui::VisualTestContext, _panel: &Entity<LabsPanel>) {
        click(cx, "test-blur-target");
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
        let (panel, calls, ref mut cx) = open_panel(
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
    fn thread_groups_needs_the_capability_and_writes_every_supporting_machine(
        cx: &mut gpui::TestAppContext,
    ) {
        let permission = PermissionState::granted(ScopeRequirement::SettingsWrite);
        let (_panel, _calls, ref mut cx) = open_panel(
            cx,
            data(vec![environment("primary", "Primary", permission.clone())]),
            ScopeSearch::default().select_environment("primary"),
            vec![(
                "primary",
                ServerFlags {
                    thread_groups_supported: false,
                    ..ServerFlags::default()
                },
            )],
        );
        draw(cx);
        assert!(cx.debug_bounds("settings-thread-groups-row").is_none());

        let (panel, calls, ref mut cx) = open_panel(
            cx,
            data(vec![
                environment("primary", "Primary", permission.clone()),
                environment("linked", "Linked", permission),
            ]),
            ScopeSearch::default(),
            vec![
                (
                    "primary",
                    ServerFlags {
                        thread_groups: true,
                        thread_groups_supported: true,
                        ..ServerFlags::default()
                    },
                ),
                (
                    "linked",
                    ServerFlags {
                        thread_groups: false,
                        thread_groups_supported: true,
                        ..ServerFlags::default()
                    },
                ),
            ],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel
                    .test_senders
                    .insert("linked".to_owned(), linked_actions);
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).thread_groups_available()));
        assert!(cx.debug_bounds("settings-thread-groups-row").is_some());

        // Mixed values read as off, and the next click turns every supporting machine on.
        toggle(cx, &panel, ServerKey::ThreadGroups);
        let writes = drain_calls(&calls);
        let linked_writes = drain_calls(&linked_calls);
        assert_eq!(writes.len(), 1);
        assert_eq!(linked_writes.len(), 1);
        assert_eq!(writes[0].2, json!({"patch": {"threadGroupsEnabled": true}}));
        assert_eq!(
            linked_writes[0].2,
            json!({"patch": {"threadGroupsEnabled": true}})
        );

        for (token, _, _) in writes.iter().chain(linked_writes.iter()) {
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.on_call(
                        *token,
                        CallEvent::Done(json!({"threadGroupsEnabled": true})),
                        cx,
                    );
                });
            });
        }
        assert!(cx.update(|_, cx| panel.read(cx).displayed(ServerKey::ThreadGroups, "primary")));
        assert!(cx.update(|_, cx| panel.read(cx).displayed(ServerKey::ThreadGroups, "linked")));
    }

    #[gpui::test]
    fn thread_groups_skips_a_linked_machine_without_the_capability(cx: &mut gpui::TestAppContext) {
        let permission = PermissionState::granted(ScopeRequirement::SettingsWrite);
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            data(vec![
                environment("primary", "Primary", permission.clone()),
                environment("linked", "Linked", permission),
            ]),
            ScopeSearch::default(),
            vec![
                (
                    "primary",
                    ServerFlags {
                        thread_groups_supported: true,
                        ..ServerFlags::default()
                    },
                ),
                (
                    "linked",
                    ServerFlags {
                        thread_groups_supported: false,
                        ..ServerFlags::default()
                    },
                ),
            ],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel
                    .test_senders
                    .insert("linked".to_owned(), linked_actions);
            });
        });

        toggle(cx, &panel, ServerKey::ThreadGroups);
        assert_eq!(drain_calls(&calls).len(), 1);
        assert!(drain_calls(&linked_calls).is_empty());
    }

    #[gpui::test]
    fn mcp_gateway_reads_and_writes_a_linked_environment(cx: &mut gpui::TestAppContext) {
        let (panel, calls, ref mut cx) = open_panel(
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
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            data(vec![environment("primary", "Primary", permission)]),
            ScopeSearch::default().select_environment("primary"),
            vec![("primary", managed)],
        );
        let reason = cx.update(|_, cx| panel.read(cx).read_only_reason(ServerKey::McpGateway, cx));
        assert_eq!(reason.as_deref(), Some("Managed by Example."));
        toggle(cx, &panel, ServerKey::McpGateway);
        assert!(drain_calls(&calls).is_empty());

        let (panel, _calls, ref mut cx) = open_panel(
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

    fn set_text(cx: &mut gpui::VisualTestContext, input: &Entity<InputState>, text: &str) {
        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.select_all(window, cx);
                state.replace_text_in_range(None, text, window, cx);
            });
        });
        cx.run_until_parked();
    }

    fn input_text(cx: &mut gpui::VisualTestContext, input: &Entity<InputState>) -> String {
        cx.update(|_, cx| input.read(cx).value().to_string())
    }

    fn input_focused(cx: &mut gpui::VisualTestContext, input: &Entity<InputState>) -> bool {
        cx.update(|window, cx| input.read(cx).focus_handle(cx).is_focused(window))
    }

    fn keys(cx: &mut gpui::VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        draw(cx);
    }

    fn skipped_runs_input(
        panel: &Entity<LabsPanel>,
        cx: &mut gpui::VisualTestContext,
    ) -> Entity<InputState> {
        cx.update(|_, cx| panel.read(cx).skipped_runs_input.clone())
    }

    fn settle_all(
        cx: &mut gpui::VisualTestContext,
        panel: &Entity<LabsPanel>,
        writes: &[(u64, Call, serde_json::Value)],
        settings: serde_json::Value,
    ) {
        for (token, _, _) in writes {
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.on_call(*token, CallEvent::Done(settings.clone()), cx);
                });
            });
        }
        cx.run_until_parked();
    }

    #[gpui::test]
    fn skipped_runs_commits_on_enter_and_blur_and_escape_cancels(cx: &mut gpui::TestAppContext) {
        let permission = PermissionState::granted(ScopeRequirement::SettingsWrite);
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            data(vec![environment("primary", "Primary", permission)]),
            ScopeSearch::default().select_environment("primary"),
            vec![(
                "primary",
                ServerFlags {
                    workflows: true,
                    workflow_skipped_runs_kept: 500,
                    ..ServerFlags::default()
                },
            )],
        );
        draw(cx);
        let input = skipped_runs_input(&panel, cx);
        assert_eq!(input_text(cx, &input), "500");

        click(cx, "settings-skipped-runs-kept-input");
        set_text(cx, &input, "700");
        keys(cx, "enter");
        let writes = drain_calls(&calls);
        assert_eq!(writes.len(), 1);
        assert_eq!(
            writes[0].2,
            json!({"patch": {"workflowSkippedRunsKept": 700}})
        );
        assert_eq!(input_text(cx, &input), "700");

        settle_all(
            cx,
            &panel,
            &writes,
            json!({"workflowsEnabled": true, "workflowSkippedRunsKept": 700}),
        );
        draw(cx);
        assert_eq!(input_text(cx, &input), "700");

        set_text(cx, &input, "900");
        keys(cx, "escape");
        assert_eq!(input_text(cx, &input), "700");
        assert!(input_focused(cx, &input));
        assert!(drain_calls(&calls).is_empty());

        set_text(cx, &input, "800");
        blur_input(cx, &panel);
        assert!(!input_focused(cx, &input));
        let writes = drain_calls(&calls);
        assert_eq!(writes.len(), 1);
        assert_eq!(
            writes[0].2,
            json!({"patch": {"workflowSkippedRunsKept": 800}})
        );
    }

    #[gpui::test]
    fn skipped_runs_draft_stays_with_its_original_scope(cx: &mut gpui::TestAppContext) {
        let permission = read_write();
        let (panel, primary, ref mut cx) = open_panel(
            cx,
            data(vec![
                environment("primary", "Primary", permission.clone()),
                environment("linked", "Linked", permission),
            ]),
            ScopeSearch::default().select_environment("primary"),
            vec![
                (
                    "primary",
                    ServerFlags {
                        workflows: true,
                        workflow_skipped_runs_kept: 100,
                        ..ServerFlags::default()
                    },
                ),
                (
                    "linked",
                    ServerFlags {
                        workflows: true,
                        workflow_skipped_runs_kept: 200,
                        ..ServerFlags::default()
                    },
                ),
            ],
        );
        let (linked_sender, linked) = async_channel::unbounded();
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel
                    .test_senders
                    .insert("linked".to_owned(), linked_sender);
            });
        });
        let input = skipped_runs_input(&panel, cx);
        click(cx, "settings-skipped-runs-kept-input");
        set_text(cx, &input, "900");

        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_scope(ScopeSearch::default().select_environment("linked"), cx);
            });
        });
        blur_input(cx, &panel);
        draw(cx);

        assert_eq!(input_text(cx, &input), "200");
        assert!(drain_calls(&primary).is_empty());
        assert!(drain_calls(&linked).is_empty());
    }

    #[gpui::test]
    fn skipped_runs_mixed_writes_every_environment_and_reset_restores_the_default(
        cx: &mut gpui::TestAppContext,
    ) {
        let permission = read_write();
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            data(vec![
                environment("primary", "Primary", permission.clone()),
                environment("linked", "Linked", permission),
            ]),
            ScopeSearch::default(),
            vec![
                (
                    "primary",
                    ServerFlags {
                        workflows: true,
                        workflow_skipped_runs_kept: 100,
                        ..ServerFlags::default()
                    },
                ),
                (
                    "linked",
                    ServerFlags {
                        workflows: true,
                        workflow_skipped_runs_kept: 200,
                        ..ServerFlags::default()
                    },
                ),
            ],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .test_senders
                    .insert("linked".to_owned(), linked_actions);
                panel.set_active(true, cx);
            });
        });
        draw(cx);
        let input = skipped_runs_input(&panel, cx);
        let (text, placeholder) = cx.update(|_, cx| panel.read(cx).skipped_runs_display_text(cx));
        assert_eq!((text.as_str(), placeholder.as_str()), ("", "Mixed"));
        assert_eq!(input_text(cx, &input), "");

        click(cx, "settings-skipped-runs-kept-input");
        set_text(cx, &input, "42");
        keys(cx, "enter");
        let writes = drain_calls(&calls);
        let linked_writes = drain_calls(&linked_calls);
        assert_eq!(writes.len(), 1);
        assert_eq!(linked_writes.len(), 1);
        assert_eq!(
            writes[0].2,
            json!({"patch": {"workflowSkippedRunsKept": 42}})
        );
        assert_eq!(
            linked_writes[0].2,
            json!({"patch": {"workflowSkippedRunsKept": 42}})
        );
        assert_eq!(input_text(cx, &input), "42");

        settle_all(
            cx,
            &panel,
            &writes,
            json!({"workflowsEnabled": true, "workflowSkippedRunsKept": 42}),
        );
        settle_all(
            cx,
            &panel,
            &linked_writes,
            json!({"workflowsEnabled": true, "workflowSkippedRunsKept": 42}),
        );
        draw(cx);

        click(cx, "settings-skipped-runs-reset");
        let writes = drain_calls(&calls);
        let linked_writes = drain_calls(&linked_calls);
        assert_eq!(writes.len(), 1);
        assert_eq!(linked_writes.len(), 1);
        assert_eq!(
            writes[0].2,
            json!({"patch": {"workflowSkippedRunsKept": 500}})
        );
        assert_eq!(
            linked_writes[0].2,
            json!({"patch": {"workflowSkippedRunsKept": 500}})
        );
    }

    #[gpui::test]
    fn prompt_suggestions_mixed_writes_all_and_settles_per_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let permission = read_write();
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            data(vec![
                environment("primary", "Primary", permission.clone()),
                environment("linked", "Linked", permission),
            ]),
            ScopeSearch::default(),
            vec![
                (
                    "primary",
                    ServerFlags {
                        prompt_suggestions: false,
                        ..ServerFlags::default()
                    },
                ),
                (
                    "linked",
                    ServerFlags {
                        prompt_suggestions: true,
                        ..ServerFlags::default()
                    },
                ),
            ],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .test_senders
                    .insert("linked".to_owned(), linked_actions);
                panel.set_active(true, cx);
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).is_mixed(ServerKey::PromptSuggestions, cx)));
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .scoped_value(ServerKey::PromptSuggestions, cx)),
            None
        );

        toggle(cx, &panel, ServerKey::PromptSuggestions);
        let writes = drain_calls(&calls);
        let linked_writes = drain_calls(&linked_calls);
        assert_eq!(writes.len(), 1);
        assert_eq!(linked_writes.len(), 1);
        assert_eq!(
            writes[0].2,
            json!({"patch": {"promptSuggestionsEnabled": true}})
        );
        assert_eq!(
            linked_writes[0].2,
            json!({"patch": {"promptSuggestionsEnabled": true}})
        );
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .displayed_value(ServerKey::PromptSuggestions, "primary")),
            ServerValue::Bool(true)
        );
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .displayed_value(ServerKey::PromptSuggestions, "linked")),
            ServerValue::Bool(true)
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(writes[0].0, CallEvent::Failed("nope".to_owned()), cx);
                panel.on_call(
                    linked_writes[0].0,
                    CallEvent::Done(json!({"promptSuggestionsEnabled": true})),
                    cx,
                );
            });
        });
        draw(cx);
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .displayed_value(ServerKey::PromptSuggestions, "primary")),
            ServerValue::Bool(false)
        );
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .displayed_value(ServerKey::PromptSuggestions, "linked")),
            ServerValue::Bool(true)
        );
        assert!(cx.update(|_, cx| panel.read(cx).pending.is_empty()));
    }

    #[gpui::test]
    fn agent_feedback_requires_capability_on_every_environment_and_writes_the_mode(
        cx: &mut gpui::TestAppContext,
    ) {
        let permission = read_write();
        let (panel, _calls, ref mut cx) = open_panel(
            cx,
            data(vec![environment("primary", "Primary", permission.clone())]),
            ScopeSearch::default(),
            vec![(
                "primary",
                ServerFlags {
                    agent_feedback_supported: false,
                    ..ServerFlags::default()
                },
            )],
        );
        draw(cx);
        assert!(!cx.update(|_, cx| panel.read(cx).agent_feedback_available(cx)));
        assert!(cx.debug_bounds("settings-agent-feedback").is_none());

        let (panel, calls, ref mut cx) = open_panel(
            cx,
            data(vec![
                environment("primary", "Primary", permission.clone()),
                environment("linked", "Linked", permission),
            ]),
            ScopeSearch::default(),
            vec![
                (
                    "primary",
                    ServerFlags {
                        agent_feedback_supported: true,
                        agent_feedback_mode: AgentFeedbackMode::Off,
                        ..ServerFlags::default()
                    },
                ),
                (
                    "linked",
                    ServerFlags {
                        agent_feedback_supported: true,
                        agent_feedback_mode: AgentFeedbackMode::Auto,
                        ..ServerFlags::default()
                    },
                ),
            ],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .test_senders
                    .insert("linked".to_owned(), linked_actions);
                panel.set_active(true, cx);
            });
        });
        draw(cx);
        assert!(cx.update(|_, cx| panel.read(cx).agent_feedback_available(cx)));
        assert!(cx.update(|_, cx| panel.read(cx).is_mixed(ServerKey::AgentFeedback, cx)));

        click(cx, "settings-agent-feedback");
        assert!(cx.debug_bounds("settings-agent-feedback-item-1").is_some());
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        draw(cx);
        let writes = drain_calls(&calls);
        let linked_writes = drain_calls(&linked_calls);
        assert_eq!(writes.len(), 1);
        assert_eq!(linked_writes.len(), 1);
        assert_eq!(
            writes[0].2,
            json!({"patch": {"agentFeedback": {"mode": "on-request"}}})
        );
        assert_eq!(
            linked_writes[0].2,
            json!({"patch": {"agentFeedback": {"mode": "on-request"}}})
        );

        settle_all(
            cx,
            &panel,
            &writes,
            json!({"agentFeedback": {"mode": "on-request"}}),
        );
        settle_all(
            cx,
            &panel,
            &linked_writes,
            json!({"agentFeedback": {"mode": "on-request"}}),
        );
        assert_eq!(
            cx.update(|_, cx| panel
                .read(cx)
                .displayed_value(ServerKey::AgentFeedback, "primary")),
            ServerValue::Feedback(AgentFeedbackMode::OnRequest)
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.configs.remove("linked");
                assert!(!panel.agent_feedback_available(cx));
                panel.pick_agent_feedback(2, cx);
            });
        });
        assert!(drain_calls(&calls).is_empty());
        assert!(drain_calls(&linked_calls).is_empty());

        let mut managed = ServerFlags {
            agent_feedback_supported: true,
            ..ServerFlags::default()
        };
        managed.locked.insert(ServerKey::AgentFeedback);
        managed.managed_organization = Some("Example".to_owned());
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            data(vec![environment(
                "primary",
                "Primary",
                PermissionState::granted(ScopeRequirement::SettingsWrite),
            )]),
            ScopeSearch::default(),
            vec![("primary", managed)],
        );
        let reason = cx.update(|_, cx| {
            panel
                .read(cx)
                .read_only_reason(ServerKey::AgentFeedback, cx)
        });
        assert_eq!(reason.as_deref(), Some("Managed by Example."));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.pick_agent_feedback(2, cx));
        });
        assert!(drain_calls(&calls).is_empty());
    }

    #[gpui::test]
    fn new_rows_gate_on_permission_and_managed_policy(cx: &mut gpui::TestAppContext) {
        let (panel, _calls, ref mut cx) = open_panel(
            cx,
            data(vec![environment(
                "primary",
                "Primary",
                PermissionState::denied(),
            )]),
            ScopeSearch::default().select_environment("primary"),
            vec![("primary", ServerFlags::default())],
        );
        for key in [
            ServerKey::WorkflowSkippedRuns,
            ServerKey::PromptSuggestions,
            ServerKey::AgentFeedback,
        ] {
            let reason = cx.update(|_, cx| panel.read(cx).read_only_reason(key, cx));
            assert!(
                reason
                    .as_deref()
                    .is_some_and(|message| message.contains("lacks permission"))
            );
        }

        let mut managed = ServerFlags::default();
        for key in [
            ServerKey::WorkflowSkippedRuns,
            ServerKey::PromptSuggestions,
            ServerKey::AgentFeedback,
        ] {
            managed.locked.insert(key);
        }
        managed.managed_organization = Some("Example".to_owned());
        let (panel, calls, ref mut cx) = open_panel(
            cx,
            data(vec![environment("primary", "Primary", read_write())]),
            ScopeSearch::default().select_environment("primary"),
            vec![("primary", managed)],
        );
        for key in [
            ServerKey::WorkflowSkippedRuns,
            ServerKey::PromptSuggestions,
            ServerKey::AgentFeedback,
        ] {
            let reason = cx.update(|_, cx| panel.read(cx).read_only_reason(key, cx));
            assert_eq!(reason.as_deref(), Some("Managed by Example."));
        }
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.write_value(ServerKey::WorkflowSkippedRuns, ServerValue::Count(5), cx);
                panel.write_value(ServerKey::PromptSuggestions, ServerValue::Bool(true), cx);
                panel.write_value(
                    ServerKey::AgentFeedback,
                    ServerValue::Feedback(AgentFeedbackMode::Auto),
                    cx,
                );
            });
        });
        assert!(drain_calls(&calls).is_empty());
    }

    #[gpui::test]
    fn labs_follow_a_runtime_language_switch(cx: &mut gpui::TestAppContext) {
        let _english = crate::localization::test_locale("en");
        let (panel, _calls, ref mut cx) = open_panel(
            cx,
            data(vec![environment("primary", "Primary", read_write())]),
            ScopeSearch::default(),
            vec![("primary", ServerFlags::default())],
        );
        draw(cx);
        assert!(
            cx.debug_bounds("labs-row-Boring sidebar (group by project)")
                .is_some()
        );

        let _german = crate::localization::test_locale("de");
        cx.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
        draw(cx);
        assert!(
            cx.debug_bounds("labs-row-Schlichte Seitenleiste (nach Projekt gruppieren)")
                .is_some()
        );
        assert!(cx.debug_bounds("labs-row-Workflows").is_some());
        cx.update(|_, cx| {
            let input = panel.read(cx).skipped_runs_input.read(cx);
            assert_eq!(
                input.presentation().placeholder().as_ref(),
                "Behaltene übersprungene Läufe"
            );
        });
    }
}
