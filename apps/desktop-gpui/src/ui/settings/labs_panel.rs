//! The Labs tab: `LabsSettingsPanel` under the scope sentence.
//! The panel owns its select menu, pickers and focus handles, so the other tabs stay untouched.

use super::components::{group, row, section, switch};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::settings_labs::{
    self as labs, GUEST_LINKS, LINKED_ENVIRONMENTS, LabsSettings, Link, Piece, Reach,
    SIMLOCK_HOSTS, ServerFlags, ServerKey,
};
use gpui::{EventEmitter, HighlightStyle, InteractiveText, StyledText, UnderlineStyle};
use std::collections::HashMap;
use std::rc::Rc;

/// What the panel asks of the dialog.
pub enum LabsEvent {
    /// An inline link to another section.
    OpenSection(Section),
}

pub struct LabsPanel {
    actions: ActionSender,
    settings: LabsSettings,
    flags: Option<ServerFlags>,
    scope: Entity<ScopeBar>,
    wide: bool,
    /// The value shown while a server write is pending.
    pending: HashMap<u64, (ServerKey, bool)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<LabsEvent> for LabsPanel {}

impl LabsPanel {
    pub fn new(actions: ActionSender, scope: Entity<ScopeBar>, cx: &mut Context<Self>) -> Self {
        let observed = cx.observe(&scope, |_, _, cx| cx.notify());
        Self {
            actions,
            settings: LabsSettings::load(),
            flags: None,
            scope,
            wide: true,
            pending: HashMap::new(),
            _subscriptions: vec![observed],
        }
    }

    /// Re-reads the file and closes any menu, as the dialog does when it opens.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.settings = LabsSettings::load();
        cx.notify();
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    /// The attached environment's flags, as the status carries them.
    pub fn set_flags(&mut self, flags: Option<ServerFlags>, cx: &mut Context<Self>) {
        if self.flags != flags {
            self.flags = flags;
            if self.flags.is_none() {
                self.pending.clear();
            }
            cx.notify();
        }
    }

    /// The outcome of a server write: a failure puts the switch back.
    pub fn on_call(&mut self, token: u64, event: crate::status::CallEvent, cx: &mut Context<Self>) {
        use crate::status::CallEvent;
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        let Some((key, requested)) = self.pending.remove(&token) else {
            return;
        };
        if let (Some(flags), CallEvent::Done(settings)) = (&mut self.flags, event) {
            flags.set(key, settings[key.wire()].as_bool().unwrap_or(requested));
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
        let scope = self.scope.read(cx);
        match labs::reach(key, scope.search(), scope.data()) {
            Reach::Inert(message) => return Some(message),
            Reach::Targets(targets) if targets.as_slice() == ["primary"] => {}
            Reach::Targets(_) => {
                return Some("Select the attached environment to change this setting.".into());
            }
        }
        let Some(flags) = &self.flags else {
            return Some("Connect an environment to change this setting.".into());
        };
        if flags.locked.contains(&key) {
            return Some("This setting is managed by your organization.".into());
        }
        self.pending
            .values()
            .any(|(pending, _)| *pending == key)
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
        if self.read_only_reason(key, cx).is_some()
            || (key == ServerKey::FastWorktreeCheckout && !self.show_fast_worktree_checkout(cx))
        {
            return;
        }
        let Some(flags) = &self.flags else { return };
        let requested = !flags.get(key);
        let token = labs::next_token();
        let action = Action::Call {
            token,
            call: Call::UpdateSettings,
            payload: key.patch(requested),
        };
        if self.actions.try_send(action).is_err() {
            return;
        }
        self.pending.insert(token, (key, requested));
        cx.notify();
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
        let checked = self
            .pending
            .values()
            .find_map(|(pending, value)| (*pending == key).then_some(*value))
            .unwrap_or_else(|| {
                let scope = self.scope.read(cx);
                scope
                    .search()
                    .machine
                    .as_deref()
                    .is_none_or(|id| id == "primary")
                    && self.flags.as_ref().is_some_and(|flags| flags.get(key))
            });
        match self.read_only_reason(key, cx) {
            None => switch(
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
                .child(switch(id, checked, Rc::new(|_, _| {}), window, cx))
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
