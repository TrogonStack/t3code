//! Settings > Sharing & access (`ConnectionsSettings.tsx` with `view="access"`): the environment
//! picker, the current session's permissions, and the read-only authorized-client list.

use super::components::{group, note_row, section, section_with_action};
use super::devices_panel::widgets::{Variant, problem, xs_button};
use super::scope_inheritance::{PopTrigger, popup_shell};
use super::scope_pickers::{Picker, PickerStyle, picker};
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::settings_access::{
    self, AccessSnapshot, ClientSession, PRIMARY_ENVIRONMENT, PairingLink,
};
use crate::settings_labs::{self, Environment};
use gpui::{Anchor, FontWeight, Subscription};
use gpui_component::popover::Popover;
use serde_json::json;

struct AccessRequest {
    token: u64,
    environment: String,
    generation: u64,
}

pub(super) struct AccessPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    search: Entity<InputState>,
    requested_environment: Option<String>,
    environment: Option<String>,
    generation: u64,
    request: Option<AccessRequest>,
    snapshot: Option<AccessSnapshot>,
    error: Option<String>,
    permissions_open: bool,
    scopes_open: Option<String>,
    picker_open: bool,
    active: bool,
    _subscriptions: Vec<Subscription>,
}

impl AccessPanel {
    pub(super) fn new(
        actions: ActionSender,
        scope: Entity<ScopeBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search environments"));
        let observed_scope = cx.observe(&scope, |this, _, cx| this.scope_changed(cx));
        let search_changes = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            actions,
            scope,
            search,
            requested_environment: None,
            environment: None,
            generation: 0,
            request: None,
            snapshot: None,
            error: None,
            permissions_open: false,
            scopes_open: None,
            picker_open: false,
            active: false,
            _subscriptions: vec![observed_scope, search_changes],
        }
    }

    pub(super) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.sync_selection(cx);
            self.sync_access(cx);
        } else {
            self.stop_request();
            self.snapshot = None;
            self.error = None;
            self.scopes_open = None;
        }
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let picker_open = std::mem::take(&mut self.picker_open);
        let scopes_open = self.scopes_open.take().is_some();
        let was_open = picker_open || scopes_open;
        if was_open {
            cx.notify();
        }
        was_open
    }

    fn scope_changed(&mut self, cx: &mut Context<Self>) {
        if self.active {
            self.sync_selection(cx);
            self.sync_access(cx);
        }
        cx.notify();
    }

    fn candidates(&self, cx: &App) -> Vec<Environment> {
        let data = self.scope.read(cx).data().clone();
        let prefs = crate::environment_prefs::load();
        settings_access::candidates(&data, self.requested_environment.as_deref(), |id| {
            prefs.enabled(id)
        })
    }

    fn selected_environment(&self, cx: &App) -> Option<Environment> {
        let id = self.environment.as_deref()?;
        self.candidates(cx)
            .into_iter()
            .find(|environment| environment.id == id)
    }

    fn sync_selection(&mut self, cx: &mut Context<Self>) {
        let candidates = self.candidates(cx);
        let resolved = settings_access::resolve_environment(
            &candidates,
            self.requested_environment.as_deref(),
        );
        if self.environment == resolved {
            return;
        }
        self.environment = resolved;
        self.generation = self.generation.wrapping_add(1);
        self.permissions_open = false;
        self.scopes_open = None;
        self.snapshot = None;
        self.error = None;
        self.stop_request();
        cx.notify();
    }

    fn sender_for(&self, environment: &str) -> Option<ActionSender> {
        if environment == PRIMARY_ENVIRONMENT {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn sync_access(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        let Some(environment) = self.selected_environment(cx) else {
            self.stop_request();
            return;
        };
        if !settings_access::can_read(&environment.permission, environment.connected) {
            self.stop_request();
            self.scopes_open = None;
            if self.snapshot.is_some() || self.error.is_some() {
                self.snapshot = None;
                self.error = None;
                cx.notify();
            }
            return;
        }
        if self.request.as_ref().is_some_and(|request| {
            request.environment == environment.id && request.generation == self.generation
        }) {
            return;
        }
        self.stop_request();
        let Some(sender) = self.sender_for(&environment.id) else {
            self.snapshot = None;
            self.error = Some("The environment's connection is unavailable.".to_owned());
            cx.notify();
            return;
        };
        let token = settings_access::next_token();
        let sent = sender
            .try_send(Action::Call {
                token,
                call: Call::SubscribeAuthAccess,
                payload: json!({}),
            })
            .is_ok();
        if sent {
            self.request = Some(AccessRequest {
                token,
                environment: environment.id,
                generation: self.generation,
            });
            self.snapshot = None;
            self.error = None;
        } else {
            self.snapshot = None;
            self.error = Some("The environment's connection is unavailable.".to_owned());
        }
        cx.notify();
    }

    fn stop_request(&mut self) {
        let Some(request) = self.request.take() else {
            return;
        };
        if let Some(sender) = self.sender_for(&request.environment) {
            let _ = sender.try_send(Action::EndCall {
                token: request.token,
            });
        }
    }

    /// A response for a selection that has since changed must not replace the new environment.
    pub(super) fn on_call(
        &mut self,
        token: u64,
        event: crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.request.as_ref() else {
            return;
        };
        if request.token != token || request.generation != self.generation {
            return;
        }
        let allowed = self.active
            && self.selected_environment(cx).is_some_and(|environment| {
                environment.id == request.environment
                    && settings_access::can_read(&environment.permission, environment.connected)
            });
        if !allowed {
            self.stop_request();
            self.snapshot = None;
            self.error = None;
            self.scopes_open = None;
            cx.notify();
            return;
        }
        match event {
            crate::status::CallEvent::Progress(value) => {
                match self
                    .snapshot
                    .get_or_insert_with(AccessSnapshot::default)
                    .apply_json(value)
                {
                    Ok(()) => self.error = None,
                    Err(error) => self.error = Some(error),
                }
            }
            crate::status::CallEvent::Done(_) => {
                self.request = None;
            }
            crate::status::CallEvent::Failed(message) => {
                self.request = None;
                self.snapshot = None;
                self.error = Some(message);
            }
        }
        cx.notify();
    }

    fn choose_environment(&mut self, id: String, cx: &mut Context<Self>) {
        self.requested_environment = Some(id);
        self.picker_open = false;
        self.sync_selection(cx);
        self.sync_access(cx);
        cx.notify();
    }

    fn environment_picker(
        &self,
        candidates: &[Environment],
        selected: &Environment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let label = settings_labs::environment_label(selected, candidates);
        let choices = candidates
            .iter()
            .map(|environment| settings_labs::Choice {
                value: environment.id.clone(),
                label: settings_labs::environment_label(environment, candidates),
                secondary: String::new(),
                offline: !environment.connected,
                icon: settings_labs::ChoiceIcon::Machine(environment.machine),
            })
            .collect();
        let search = self.search.clone();
        let query = search.read(cx).value().to_string();
        let on_open = {
            let view = view.clone();
            let search = search.clone();
            Rc::new(move |opened, window: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.picker_open = opened;
                    if opened {
                        let handle = search.read(cx).focus_handle(cx);
                        window.focus(&handle, cx);
                    }
                    cx.notify();
                });
            })
        };
        let on_pick = {
            let view = view.clone();
            Rc::new(move |value: String, _: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| this.choose_environment(value, cx));
            })
        };
        picker(
            Picker {
                id: "settings-access-environment",
                label,
                icon: Some(settings_labs::ChoiceIcon::Machine(selected.machine)),
                all: None,
                choices,
                selected: selected.id.clone(),
                open: self.picker_open,
                search,
                query,
                on_open,
                on_pick,
                style: PickerStyle::default(),
            },
            window,
            cx,
        )
    }

    fn permissions_trigger(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let open = self.permissions_open;
        h_flex()
            .id("settings-access-permissions")
            .debug_selector(|| "settings-access-permissions".to_owned())
            .min_h(px(44.))
            .w_full()
            .items_center()
            .gap_2()
            .px_4()
            .cursor_pointer()
            .child(
                Icon::new(Icons::ChevronRight)
                    .size(px(14.))
                    .text_color(theme.muted_foreground)
                    .when(open, |icon| icon.rotate(gpui::percentage(0.25))),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Permissions"),
            )
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.permissions_open = !this.permissions_open;
                    cx.notify();
                });
            })
            .into_any_element()
    }

    fn permissions_detail(&self, environment: &Environment, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let body = if !environment.connected {
            div()
                .text_color(theme.muted_foreground)
                .child("Connect to this environment to view this session's permissions.")
                .into_any_element()
        } else {
            match environment.permission.authenticated() {
                None => div()
                    .text_color(theme.muted_foreground)
                    .child("Checking permissions…")
                    .into_any_element(),
                Some(false) => div()
                    .text_color(theme.muted_foreground)
                    .child("This environment did not accept your session. Reconnect to try again.")
                    .into_any_element(),
                Some(true) => v_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child("These permissions apply to this client's current connection."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(24.))
                            .gap_y(px(8.))
                            .children(settings_access::SCOPE_OPTIONS.iter().map(
                                |(scope, title)| {
                                    let granted = environment.permission.grants_named(scope);
                                    h_flex()
                                        .w(px(280.))
                                        .items_start()
                                        .justify_between()
                                        .gap_3()
                                        .child(div().child(*title))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_color(theme.muted_foreground)
                                                .child(if granted {
                                                    "Allowed"
                                                } else {
                                                    "Not granted"
                                                }),
                                        )
                                },
                            )),
                    )
                    .into_any_element(),
            }
        };
        div()
            .px_4()
            .py_3()
            .text_xs()
            .line_height(px(16.))
            .child(body)
            .into_any_element()
    }

    fn environment_section(&self, environment: &Environment, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = vec![self.permissions_trigger(cx)];
        if self.permissions_open {
            rows.push(self.permissions_detail(environment, cx));
        }
        section(environment.label.clone(), group(rows, cx)).into_any_element()
    }

    fn scope_summary(&self, key: String, scopes: &[String], cx: &mut Context<Self>) -> AnyElement {
        if scopes.is_empty() {
            return div()
                .child(settings_access::scope_count_label(scopes))
                .into_any_element();
        }
        let view = cx.entity();
        let open = self.scopes_open.as_ref() == Some(&key);
        let trigger_id = format!("settings-access-scopes-{key}");
        let trigger = xs_button(
            SharedString::from(trigger_id.clone()),
            Variant::GhostMuted,
            true,
            cx,
        )
        .debug_selector(move || trigger_id.clone())
        .child(settings_access::scope_count_label(scopes));
        let labels: Vec<String> = scopes
            .iter()
            .map(|scope| {
                settings_access::SCOPE_OPTIONS
                    .iter()
                    .find_map(|(id, label)| (*id == scope).then_some(*label))
                    .unwrap_or(scope)
                    .to_owned()
            })
            .collect();
        Popover::new(SharedString::from(format!(
            "settings-access-scope-list-{key}"
        )))
        .anchor(Anchor::TopLeft)
        .open(open)
        .p_0()
        .appearance(false)
        .on_open_change(move |opened, _, cx| {
            view.update(cx, |this, cx| {
                if *opened {
                    this.scopes_open = Some(key.clone());
                } else if this.scopes_open.as_ref() == Some(&key) {
                    this.scopes_open = None;
                }
                cx.notify();
            });
        })
        .trigger(PopTrigger::new(trigger.into_any_element()))
        .content(move |_, _, cx| {
            popup_shell(cx).child(
                v_flex()
                    .id("settings-access-scope-list")
                    .debug_selector(|| "settings-access-scope-list".to_owned())
                    .max_h(px(300.))
                    .overflow_y_scroll()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .children(labels.iter().cloned().map(|label| div().child(label))),
            )
        })
        .into_any_element()
    }

    fn pairing_link_row(&self, link: &PairingLink, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let now = crate::auth::now_ms() as i64;
        let expires = settings_access::expires_label(&link.expires_at, now);
        let created_at = Some(link.created_at.as_str());
        let created = crate::usage::parse_timestamp(&link.created_at).map(|_| {
            format!(
                "Created {}",
                crate::settings_scheduled_tasks::relative_label(created_at, now)
            )
        });
        let details = created
            .into_iter()
            .chain([expires])
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let scopes = self.scope_summary(format!("link-{}", link.id), &link.scopes, cx);
        v_flex()
            .px_4()
            .py_3()
            .gap_1()
            .child(
                div().text_sm().font_weight(FontWeight::MEDIUM).child(
                    link.label
                        .clone()
                        .unwrap_or_else(|| "Pairing link".to_owned()),
                ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(div().child(details))
                    .child(scopes),
            )
            .into_any_element()
    }

    fn client_row(&self, session: &ClientSession, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let live = session.current || session.connected;
        let mut title = h_flex()
            .min_h(px(20.))
            .items_center()
            .gap_2()
            .child(
                div()
                    .size(px(8.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(if live {
                        gpui::rgb(0x22c55e).into()
                    } else {
                        theme.muted_foreground.opacity(0.4)
                    }),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(settings_access::client_primary_label(session)),
            );
        if session.current {
            title = title.child(
                div()
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.muted)
                    .px_1()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child("This device"),
            );
        }
        let mut details = settings_access::client_details(&session.client);
        details.push(settings_access::session_age_label(
            session,
            crate::auth::now_ms() as i64,
        ));
        let scopes = self.scope_summary(
            format!("session-{}", session.session_id),
            &session.scopes,
            cx,
        );
        v_flex()
            .px_4()
            .py_3()
            .gap_1()
            .child(title)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(div().child(details.join(" · ")))
                    .child(scopes),
            )
            .into_any_element()
    }

    fn authorized_clients(
        &self,
        environment: &Environment,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let can_read = settings_access::can_read(&environment.permission, environment.connected);
        let can_write = settings_access::can_write(&environment.permission, environment.connected);
        if !can_read && !can_write {
            return None;
        }
        let theme = Tokens::of(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        if !can_read {
            rows.push(
                note_row(
                    "This connection can create access links but cannot view authorized clients.",
                    true,
                    cx,
                )
                .into_any_element(),
            );
        } else if let Some(error) = &self.error {
            rows.push(
                div()
                    .px_4()
                    .py_3()
                    .child(problem(error.clone(), cx))
                    .into_any_element(),
            );
        } else if let Some(snapshot) = &self.snapshot {
            if snapshot.is_empty() {
                rows.push(
                    note_row("No pairing links or client sessions.", true, cx).into_any_element(),
                );
            } else {
                rows.extend(
                    snapshot
                        .pairing_links
                        .iter()
                        .map(|link| self.pairing_link_row(link, cx)),
                );
                rows.extend(
                    snapshot
                        .client_sessions
                        .iter()
                        .map(|session| self.client_row(session, cx)),
                );
            }
        } else {
            rows.push(note_row("Loading…", true, cx).into_any_element());
        }
        let summary = self.snapshot.as_ref().filter(|_| can_read).map(|snapshot| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(snapshot.summary())
                .into_any_element()
        });
        Some(
            section_with_action("Authorized clients", summary, group(rows, cx))
                .id("settings-access-authorized")
                .debug_selector(|| "settings-access-authorized".to_owned())
                .into_any_element(),
        )
    }
}

impl Render for AccessPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let candidates = self.candidates(cx);
        let selected = self.selected_environment(cx);
        let mut children: Vec<AnyElement> = Vec::new();
        if let Some(selected) = selected.as_ref() {
            if candidates.len() > 1 {
                let theme = Tokens::of(cx);
                children.push(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap(px(6.))
                        .px_3()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(div().flex_shrink_0().child("Showing access for"))
                        .child(
                            div()
                                .debug_selector(|| "settings-access-environment".to_owned())
                                .child(self.environment_picker(&candidates, selected, window, cx)),
                        )
                        .into_any_element(),
                );
            }
            children.push(self.environment_section(selected, cx));
            children.extend(self.authorized_clients(selected, cx));
        }
        v_flex().gap(px(24.)).children(children)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement, SessionGrants};
    use crate::projects::MachineKind;
    use crate::settings_labs::ScopeData;

    fn environment(id: &str, connected: bool, permission: PermissionState) -> Environment {
        Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected,
            writable: false,
            permission,
        }
    }

    fn scope_data(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    fn access_permission() -> PermissionState {
        PermissionState::Known(SessionGrants::from_permissions(vec![
            ScopeRequirement::AccessRead.as_str().to_owned(),
            ScopeRequirement::AccessWrite.as_str().to_owned(),
        ]))
    }

    fn open_panel<'a>(
        cx: &'a mut gpui::TestAppContext,
        data: ScopeData,
    ) -> (
        Entity<AccessPanel>,
        Entity<ScopeBar>,
        async_channel::Receiver<Action>,
        &'a mut gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let mut scope = None;
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let bar = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar
            });
            scope = Some(bar.clone());
            AccessPanel::new(actions, bar, window, cx)
        });
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        (panel, scope.expect("scope"), calls, cx)
    }

    fn next_call(calls: &async_channel::Receiver<Action>) -> (u64, Call) {
        while let Ok(action) = calls.try_recv() {
            if let Action::Call { token, call, .. } = action {
                return (token, call);
            }
        }
        panic!("no RPC call");
    }

    fn snapshot(label: &str) -> serde_json::Value {
        json!({
            "version": 1,
            "revision": 1,
            "type": "snapshot",
            "payload": {
                "pairingLinks": [],
                "clientSessions": [{
                    "sessionId": label,
                    "subject": label,
                    "scopes": ["access:read"],
                    "permissions": ["access:read"],
                    "method": "bearer-access-token",
                    "client": {"deviceType": "desktop", "label": label},
                    "issuedAt": "2026-01-01T00:00:00.000Z",
                    "expiresAt": "2026-01-02T00:00:00.000Z",
                    "lastConnectedAt": null,
                    "connected": true,
                    "current": true
                }]
            }
        })
    }

    #[gpui::test]
    fn renders_the_picker_permissions_and_authorized_clients(cx: &mut gpui::TestAppContext) {
        let (panel, _scope, calls, cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, access_permission()),
                environment("offline", false, PermissionState::Unknown),
            ]),
        );
        let (token, _) = next_call(&calls);
        let mut event = snapshot("This Mac");
        event["payload"]["pairingLinks"] = json!([{
            "id": "fixture-link",
            "label": "Fixture link",
            "scopes": ["access:read"],
            "createdAt": "2026-01-01T00:00:00.000Z",
            "expiresAt": "2099-01-01T00:00:00.000Z",
        }]);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, crate::status::CallEvent::Progress(event), cx);
            });
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("settings-access-environment").is_some());
        assert!(cx.debug_bounds("settings-access-permissions").is_some());
        assert!(cx.debug_bounds("settings-access-authorized").is_some());

        let point = cx
            .debug_bounds("settings-access-permissions")
            .unwrap()
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        assert!(cx.update(|_, cx| panel.read(cx).permissions_open));
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.debug_bounds("settings-access-scopes-link-fixture-link")
                .is_some()
        );
        let scopes = cx
            .debug_bounds("settings-access-scopes-session-This Mac")
            .unwrap()
            .center();
        cx.simulate_click(scopes, gpui::Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("settings-access-scope-list").is_some());
    }

    #[gpui::test]
    fn linked_selection_subscribes_on_the_linked_transport(cx: &mut gpui::TestAppContext) {
        let linked = "linked-access";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _scope, primary_calls, cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, access_permission()),
                environment(linked, true, access_permission()),
            ]),
        );
        let (primary_token, primary_call) = next_call(&primary_calls);
        assert_eq!(primary_call, Call::SubscribeAuthAccess);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx);
            });
        });
        let (linked_token, linked_call) = next_call(&linked_calls);
        assert_eq!(linked_call, Call::SubscribeAuthAccess);
        assert_ne!(linked_token, primary_token);
        assert!(
            !primary_calls
                .try_recv()
                .is_ok_and(|action| matches!(action, Action::Call { .. })),
            "selection must not fall back to the primary transport"
        );
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn scope_loss_ends_the_stream_clears_clients_and_ignores_late_replies(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, scope, calls, cx) = open_panel(
            cx,
            scope_data(vec![environment("primary", true, access_permission())]),
        );
        let (token, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Progress(snapshot("one")),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).snapshot.is_some()));

        let write_only = PermissionState::Known(SessionGrants::from_permissions(vec![
            ScopeRequirement::AccessWrite.as_str().to_owned(),
        ]));
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                scope.set_data(
                    scope_data(vec![environment("primary", true, write_only)]),
                    cx,
                );
            });
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Progress(snapshot("revoked")),
                    cx,
                );
                assert!(panel.snapshot.is_none());
            });
        });
        cx.run_until_parked();
        assert!(cx.update(|_, cx| {
            let panel = panel.read(cx);
            panel.request.is_none() && panel.snapshot.is_none()
        }));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    token,
                    crate::status::CallEvent::Progress(snapshot("stale")),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).snapshot.is_none()));
    }

    #[gpui::test]
    fn stale_replies_from_the_previous_environment_are_ignored(cx: &mut gpui::TestAppContext) {
        let linked = "linked-stale";
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (panel, _scope, primary_calls, cx) = open_panel(
            cx,
            scope_data(vec![
                environment("primary", true, access_permission()),
                environment(linked, true, access_permission()),
            ]),
        );
        let (old_token, _) = next_call(&primary_calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.choose_environment(linked.to_owned(), cx)
            });
        });
        let (new_token, _) = next_call(&linked_calls);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    old_token,
                    crate::status::CallEvent::Progress(snapshot("old")),
                    cx,
                );
            });
        });
        assert!(cx.update(|_, cx| panel.read(cx).snapshot.is_none()));

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(
                    new_token,
                    crate::status::CallEvent::Progress(snapshot("new")),
                    cx,
                );
            });
        });
        let label = cx.update(|_, cx| {
            panel
                .read(cx)
                .snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.client_sessions.first())
                .and_then(|session| session.client.label.clone())
        });
        assert_eq!(label.as_deref(), Some("new"));
        crate::environments::set_sender_for_test(linked, None);
    }
}
