//! Native management for the attached sidebar's Thread groups: the row/heading context menus,
//! the Add/Rename/Ungroup dialog, and the group-wide `thread.group.set` writes behind them.

use super::*;
use crate::ui::settings::tokens::Tokens;
use gpui::{InteractiveElement, KeyDownEvent, Subscription};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::PopupMenuItem;
use gpui_component::{Disableable, Sizable, h_flex, v_flex};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const TOKEN_BASE: u64 = 1 << 31;
const TOKEN_LIMIT: u64 = 1 << 32;
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(TOKEN_BASE);
const MAX_GROUP_NAME: usize = 80;

pub(super) fn owns(token: u64) -> bool {
    (TOKEN_BASE..TOKEN_LIMIT).contains(&token)
}

fn next_token() -> u64 {
    NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
}

/// One thread a group write targets, with the group observed when the menu opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub environment: String,
    pub project: String,
    pub thread: String,
    pub expected_group: Option<ThreadGroup>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Request {
    Add,
    Rename,
    Dissolve,
}

pub(super) struct Dialog {
    request: Request,
    targets: Vec<Target>,
    groups: Vec<ThreadGroup>,
    input: Entity<InputState>,
    error: Option<String>,
    _subscription: Subscription,
}

pub(super) struct Operation {
    pending: usize,
    failed: usize,
    last_error: Option<String>,
}

pub(super) struct Call {
    environment: String,
}

impl MainView {
    /// The attached environment's Labs switch. Linked rows ask their own environment.
    pub(super) fn thread_group_menu_available(&self) -> bool {
        self.connected_environment_id()
            .is_some_and(|environment| self.thread_group_menu_available_for(environment))
    }

    pub(super) fn thread_group_menu_available_for(&self, environment: &str) -> bool {
        if !self.environment_connected(environment) {
            return false;
        }
        let (enabled, supported) = self.environment_group_flags(environment);
        enabled && supported
    }

    /// Group writes need the owning connection's orchestrate scope, like the web's menu lock.
    pub(super) fn can_manage_thread_groups(&self) -> bool {
        self.connected_environment_id()
            .is_some_and(|environment| self.can_manage_thread_groups_for(environment))
    }

    pub(super) fn can_manage_thread_groups_for(&self, environment: &str) -> bool {
        self.thread_group_menu_available_for(environment)
            && self.group_operation.is_none()
            && self
                .session_permissions
                .get(environment)
                .is_some_and(|permission| permission.grants(ScopeRequirement::OrchestrationOperate))
    }

    fn environment_connected(&self, environment: &str) -> bool {
        if self.connected_environment_id() == Some(environment) {
            return true;
        }
        self.environments
            .iter()
            .any(|candidate| candidate.id == environment && candidate.connected)
    }

    fn environment_group_flags(&self, environment: &str) -> (bool, bool) {
        if self.connected_environment_id() == Some(environment) {
            return self.providers.as_ref().map_or((false, false), |catalog| {
                let flags = catalog.labs_flags();
                (flags.thread_groups, flags.thread_groups_supported)
            });
        }
        self.environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .map(|candidate| (candidate.thread_groups, candidate.thread_groups_supported))
            .unwrap_or((false, false))
    }

    pub(super) fn group_target_for_thread(
        &self,
        environment: &str,
        thread_id: &str,
    ) -> Option<Target> {
        let row = self
            .environment_rows(environment)
            .into_iter()
            .find(|row| row.id == thread_id)?;
        Some(Target {
            environment: environment.to_owned(),
            project: row.project_id.clone(),
            thread: row.id.clone(),
            expected_group: row.group.clone(),
        })
    }

    /// The sidebar rows one environment owns. The attached environment is stamped from the
    /// live connection; linked environments publish their rows with `Status::Environment`.
    fn environment_rows(&self, environment: &str) -> Vec<ThreadRow> {
        if self.connected_environment_id() == Some(environment) {
            let Some(shell) = self.shell() else {
                return Vec::new();
            };
            return shell
                .rows
                .iter()
                .cloned()
                .map(|mut row| {
                    row.environment = environment.to_owned();
                    row
                })
                .collect();
        }
        self.environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .map(|candidate| candidate.rows.clone())
            .unwrap_or_default()
    }

    /// Every environment the sidebar can group right now. Offline environments keep their
    /// stored groups but cannot be written, so they are not offered as targets.
    fn group_environments(&self) -> Vec<String> {
        let mut environments = Vec::new();
        if let Some(environment) = self.connected_environment_id()
            && self.thread_group_menu_available_for(environment)
        {
            environments.push(environment.to_owned());
        }
        for environment in &self.environments {
            if environment.connected
                && self.thread_group_menu_available_for(&environment.id)
                && !environments.contains(&environment.id)
            {
                environments.push(environment.id.clone());
            }
        }
        environments
    }

    /// Environments whose active group membership a write should account for. This includes an
    /// offline linked machine's last known rows so the operation can report that machine as
    /// failed instead of pretending its members do not exist.
    fn group_write_environments(&self) -> Vec<String> {
        let mut environments = self.group_environments();
        for environment in &self.environments {
            if environment.thread_groups
                && environment.thread_groups_supported
                && !environment.rows.is_empty()
                && !environments.contains(&environment.id)
            {
                environments.push(environment.id.clone());
            }
        }
        environments
    }

    /// Every active member of a group on every machine that has Thread groups on, across
    /// projects and hidden rows. `archive_threads` is the shell's active set, not the Archive
    /// panel's snapshot, so Rename and Ungroup never reach archived threads.
    pub(super) fn group_targets_for_group(&self, group_id: &str) -> Vec<Target> {
        let mut targets = Vec::new();
        for environment in self.group_write_environments() {
            let mut seen = HashSet::new();
            for row in self
                .environment_rows(&environment)
                .into_iter()
                .filter(|row| row.group.as_ref().is_some_and(|group| group.id == group_id))
            {
                if seen.insert(row.id.clone()) {
                    targets.push(Target {
                        environment: environment.clone(),
                        project: row.project_id.clone(),
                        thread: row.id.clone(),
                        expected_group: row.group.clone(),
                    });
                }
            }
            for thread in self
                .environment_group_threads(&environment)
                .iter()
                .filter(|thread| {
                    thread.archived_at.is_none()
                        && thread
                            .group
                            .as_ref()
                            .is_some_and(|group| group.id == group_id)
                })
            {
                if seen.insert(thread.id.clone()) {
                    targets.push(Target {
                        environment: environment.clone(),
                        project: thread.project_id.clone(),
                        thread: thread.id.clone(),
                        expected_group: thread.group.clone(),
                    });
                }
            }
        }
        targets
    }

    fn environment_group_threads(
        &self,
        environment: &str,
    ) -> std::sync::Arc<[crate::settings_archive::Thread]> {
        if self.connected_environment_id() == Some(environment) {
            return self
                .shell()
                .map(|shell| shell.archive_threads.clone())
                .unwrap_or_default();
        }
        self.environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .map(|candidate| candidate.group_threads.clone())
            .unwrap_or_default()
    }

    /// The web's `joinableGroups`: active, visible groups that do not already hold every target.
    /// A target whose machine has Thread groups off gets no group items, as on the web.
    fn joinable_groups(&self, targets: &[Target]) -> Vec<ThreadGroup> {
        if targets
            .iter()
            .any(|target| !self.thread_group_menu_available_for(&target.environment))
        {
            return Vec::new();
        }
        let mut groups: Vec<ThreadGroup> = Vec::new();
        for group in self
            .group_environments()
            .iter()
            .flat_map(|environment| self.environment_rows(environment))
            .filter_map(|row| row.group)
        {
            if targets
                .iter()
                .any(|target| target.expected_group.as_ref().map(|g| &g.id) != Some(&group.id))
                && !groups.iter().any(|known| known.id == group.id)
            {
                groups.push(group);
            }
        }
        groups.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        });
        groups
    }

    fn group_named(&self, name: &str) -> Option<ThreadGroup> {
        let name = name.trim().to_lowercase();
        self.group_environments()
            .iter()
            .flat_map(|environment| self.environment_rows(environment))
            .filter_map(|row| row.group)
            .find(|group| group.name.to_lowercase() == name)
    }

    pub(super) fn thread_menu_state(&self, target: &Target) -> (bool, bool, Vec<ThreadGroup>) {
        (
            self.thread_group_menu_available_for(&target.environment),
            self.can_manage_thread_groups_for(&target.environment),
            self.joinable_groups(std::slice::from_ref(target)),
        )
    }

    pub(super) fn thread_context_menu(
        menu: PopupMenu,
        target: Target,
        groups: Vec<ThreadGroup>,
        enabled: bool,
        view: Entity<Self>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let grouped = target.expected_group.is_some();
        let mut menu = menu;
        if groups.is_empty() {
            let (view, target) = (view.clone(), target.clone());
            menu = menu.item(
                PopupMenuItem::new(if grouped {
                    "Move to group…"
                } else {
                    "Add to group…"
                })
                .icon(Icon::new(Icons::ListTree))
                .disabled(!enabled)
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        this.open_add_dialog(target.clone(), window, cx)
                    });
                }),
            );
        } else {
            let submenu = PopupMenu::build(window, cx, {
                let (view, target) = (view.clone(), target.clone());
                move |submenu, _, _| {
                    let mut submenu = submenu;
                    for group in groups {
                        let (view, target, group_id) =
                            (view.clone(), target.clone(), group.id.clone());
                        submenu = submenu.item(
                            PopupMenuItem::new(group.name).disabled(!enabled).on_click(
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.join_group(target.clone(), group_id.clone(), cx)
                                    });
                                },
                            ),
                        );
                    }
                    let (view, target) = (view, target);
                    submenu.separator().item(
                        PopupMenuItem::new("New group…")
                            .disabled(!enabled)
                            .on_click(move |_, window, cx| {
                                view.update(cx, |this, cx| {
                                    this.open_add_dialog(target.clone(), window, cx)
                                });
                            }),
                    )
                }
            });
            menu = menu.item(
                PopupMenuItem::submenu(
                    if grouped {
                        "Move to group"
                    } else {
                        "Add to group"
                    },
                    submenu,
                )
                .icon(Icon::new(Icons::ListTree))
                .disabled(!enabled),
            );
        }
        if grouped {
            let (view, target) = (view, target);
            menu = menu.item(
                PopupMenuItem::new("Remove from group")
                    .icon(Icon::new(Icons::Ungroup))
                    .disabled(!enabled)
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.start_group_changes(vec![(target.clone(), None)], cx);
                        });
                    }),
            );
        }
        menu
    }

    pub(super) fn group_heading_context_menu(
        &self,
        menu: PopupMenu,
        group_id: String,
        view: Entity<Self>,
    ) -> PopupMenu {
        let targets = self.group_targets_for_group(&group_id);
        if targets.is_empty()
            || !targets
                .iter()
                .any(|target| self.thread_group_menu_available_for(&target.environment))
        {
            return menu;
        }
        let enabled = self.group_operation.is_none()
            && targets
                .iter()
                .any(|target| self.can_manage_thread_groups_for(&target.environment));
        let rename = group_id.clone();
        let mut menu = menu.item(
            PopupMenuItem::new("Rename group")
                .icon(Icon::new(Icons::Pencil))
                .disabled(!enabled)
                .on_click({
                    let view = view.clone();
                    move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.open_group_dialog(Request::Rename, &rename, window, cx)
                        });
                    }
                }),
        );
        menu = menu.item(
            PopupMenuItem::new("Ungroup threads")
                .icon(Icon::new(Icons::Ungroup))
                .disabled(!enabled)
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| {
                        this.open_group_dialog(Request::Dissolve, &group_id, window, cx)
                    });
                }),
        );
        menu
    }

    fn open_add_dialog(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_manage_thread_groups_for(&target.environment) || self.group_operation.is_some()
        {
            return;
        }
        let groups = self.joinable_groups(std::slice::from_ref(&target));
        self.open_dialog(Request::Add, vec![target], groups, window, cx);
    }

    fn open_group_dialog(
        &mut self,
        request: Request,
        group_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.group_targets_for_group(group_id);
        if self.group_operation.is_some()
            || !targets
                .iter()
                .any(|target| self.can_manage_thread_groups_for(&target.environment))
        {
            return;
        }
        let group = targets
            .first()
            .and_then(|target| target.expected_group.clone());
        self.open_dialog(request, targets, group.into_iter().collect(), window, cx);
    }

    fn open_dialog(
        &mut self,
        request: Request,
        targets: Vec<Target>,
        groups: Vec<ThreadGroup>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match request {
            Request::Add => String::new(),
            Request::Rename | Request::Dissolve => groups
                .first()
                .map(|group| group.name.clone())
                .unwrap_or_default(),
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(name)
                .placeholder("Group name")
        });
        let subscription = cx.subscribe_in(&input, window, {
            move |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    if let Some(dialog) = &mut this.group_dialog {
                        dialog.error = None;
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.submit_group_dialog(cx),
                _ => {}
            }
        });
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.group_dialog = Some(Dialog {
            request,
            targets,
            groups,
            input,
            error: None,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(super) fn cancel_group_dialog(&mut self, cx: &mut Context<Self>) {
        if self.group_operation.is_some() {
            return;
        }
        self.group_dialog = None;
        cx.notify();
    }

    fn join_group(&mut self, target: Target, group_id: String, cx: &mut Context<Self>) {
        if !self.can_manage_thread_groups_for(&target.environment) || self.group_operation.is_some()
        {
            return;
        }
        let Some(group) = self
            .group_environments()
            .iter()
            .flat_map(|environment| self.environment_rows(environment))
            .filter_map(|row| row.group)
            .find(|group| group.id == group_id)
        else {
            return;
        };
        self.start_group_changes(vec![(target, Some(group))], cx);
    }

    fn join_dialog_group(&mut self, group: ThreadGroup, cx: &mut Context<Self>) {
        let Some(dialog) = &self.group_dialog else {
            return;
        };
        if dialog.request != Request::Add || self.group_operation.is_some() {
            return;
        }
        let changes = dialog
            .targets
            .iter()
            .cloned()
            .map(|target| (target, Some(group.clone())))
            .collect();
        self.start_group_changes(changes, cx);
    }

    fn submit_group_dialog(&mut self, cx: &mut Context<Self>) {
        if self.group_operation.is_some() {
            return;
        }
        let Some(dialog) = &self.group_dialog else {
            return;
        };
        if !dialog
            .targets
            .iter()
            .any(|target| self.can_manage_thread_groups_for(&target.environment))
        {
            self.group_dialog_error("This connection cannot change thread groups.", cx);
            return;
        }
        let name = dialog.input.read(cx).value().trim().to_owned();
        if dialog.request != Request::Dissolve {
            if name.is_empty() {
                self.group_dialog_error("Enter a group name.", cx);
                return;
            }
            if name.encode_utf16().count() > MAX_GROUP_NAME {
                self.group_dialog_error(&format!("Use at most {MAX_GROUP_NAME} characters."), cx);
                return;
            }
            if name.chars().any(char::is_control) {
                self.group_dialog_error("Use a single line for the group name.", cx);
                return;
            }
        }
        let changes = match dialog.request {
            Request::Add => {
                let group = self.group_named(&name).unwrap_or_else(|| ThreadGroup {
                    id: format!(
                        "group-{}",
                        crate::connection::command_id().trim_start_matches("gpui-")
                    ),
                    name: name.clone(),
                });
                dialog
                    .targets
                    .iter()
                    .cloned()
                    .map(|target| (target, Some(group.clone())))
                    .collect()
            }
            Request::Rename => {
                let Some(mut group) = dialog.groups.first().cloned() else {
                    self.group_dialog = None;
                    cx.notify();
                    return;
                };
                group.name = name;
                dialog
                    .targets
                    .iter()
                    .cloned()
                    .map(|target| (target, Some(group.clone())))
                    .collect()
            }
            Request::Dissolve => dialog
                .targets
                .iter()
                .cloned()
                .map(|target| (target, None))
                .collect(),
        };
        if !self.start_group_changes(changes, cx) {
            self.group_dialog = None;
            cx.notify();
        }
    }

    fn group_dialog_error(&mut self, message: &str, cx: &mut Context<Self>) {
        if let Some(dialog) = &mut self.group_dialog {
            dialog.error = Some(message.to_owned());
        }
        cx.notify();
    }

    pub(super) fn connected_environment_id(&self) -> Option<&str> {
        match &self.status {
            Status::Connected { environment_id, .. } => Some(environment_id),
            _ => None,
        }
    }

    /// A thread id is only unique within its environment. If the row is still present, it must
    /// also still belong to the project the menu captured.
    fn target_project_matches(&self, target: &Target) -> bool {
        self.environment_rows(&target.environment)
            .iter()
            .find(|row| row.id == target.thread)
            .map(|row| row.project_id == target.project)
            .or_else(|| {
                self.environment_group_threads(&target.environment)
                    .iter()
                    .find(|thread| thread.id == target.thread)
                    .map(|thread| {
                        thread.archived_at.is_none() && thread.project_id == target.project
                    })
            })
            .unwrap_or(false)
    }

    fn environment_label(&self, environment: &str) -> String {
        if self.connected_environment_id() == Some(environment) {
            return match &self.status {
                Status::Connected { label, .. } if !label.trim().is_empty() => label.clone(),
                _ => "This machine".to_owned(),
            };
        }
        self.environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .map(|candidate| {
                if candidate.label.trim().is_empty() {
                    "The other machine".to_owned()
                } else {
                    candidate.label.clone()
                }
            })
            .unwrap_or_else(|| "The other machine".to_owned())
    }

    /// Sends one fenced command per affected thread to the environment that owns it. A failed
    /// send or server rejection is reported after all members settle; successful writes are
    /// never rolled back.
    fn start_group_changes(
        &mut self,
        changes: Vec<(Target, Option<ThreadGroup>)>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.group_operation.is_some() {
            return false;
        }
        let mut operation = Operation {
            pending: 0,
            failed: 0,
            last_error: None,
        };
        let attached = self.connected_environment_id().map(str::to_owned);
        let mut calls = Vec::new();
        for (target, group) in changes {
            if target.expected_group == group {
                continue;
            }
            let label = self.environment_label(&target.environment);
            if !self.target_project_matches(&target) {
                operation.failed += 1;
                operation.last_error =
                    Some(format!("A thread on {label} changed before this update."));
                continue;
            }
            if !self.environment_connected(&target.environment) {
                operation.failed += 1;
                operation.last_error =
                    Some(format!("{label} is offline; its threads were not updated."));
                continue;
            }
            if !self.thread_group_menu_available_for(&target.environment) {
                operation.failed += 1;
                operation.last_error = Some(format!(
                    "Thread groups is off or unsupported on {label}; its threads were not updated."
                ));
                continue;
            }
            if !self.environment_has_group_permission(&target.environment) {
                operation.failed += 1;
                operation.last_error = Some(format!("{label} is read-only for thread groups."));
                continue;
            }
            let sender = if attached.as_deref() == Some(target.environment.as_str()) {
                Some(self.actions.clone())
            } else {
                crate::environments::sender(&target.environment)
            };
            let Some(sender) = sender else {
                operation.failed += 1;
                operation.last_error =
                    Some(format!("{label} is offline; its threads were not updated."));
                continue;
            };
            let token = next_token();
            let payload = crate::send::group_payload(
                &crate::connection::command_id(),
                &target.thread,
                group.as_ref(),
                target.expected_group.as_ref(),
            );
            calls.push((token, sender, target.environment.clone(), payload));
        }
        if calls.is_empty() && operation.failed == 0 {
            return false;
        }
        operation.pending = calls.len();
        self.group_operation = Some(operation);
        for (token, sender, environment, payload) in calls {
            let action = Action::Call {
                token,
                call: crate::connection::Call::DispatchCommand,
                payload,
            };
            if sender.try_send(action).is_ok() {
                self.group_calls.insert(token, Call { environment });
            } else if let Some(operation) = &mut self.group_operation {
                operation.pending = operation.pending.saturating_sub(1);
                operation.failed += 1;
                operation.last_error = Some("The connection is not ready.".to_owned());
            }
        }
        if self
            .group_operation
            .as_ref()
            .is_some_and(|operation| operation.pending == 0)
        {
            self.finish_group_operation(cx);
        } else {
            cx.notify();
        }
        true
    }

    pub(super) fn on_group_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        let Some(_call) = self.group_calls.remove(&token) else {
            return;
        };
        let Some(operation) = &mut self.group_operation else {
            return;
        };
        operation.pending = operation.pending.saturating_sub(1);
        if let CallEvent::Failed(error) = event {
            operation.failed += 1;
            operation.last_error = Some(error);
        }
        if operation.pending == 0 {
            self.finish_group_operation(cx);
        } else {
            cx.notify();
        }
    }

    fn finish_group_operation(&mut self, cx: &mut Context<Self>) {
        let Some(operation) = self.group_operation.take() else {
            return;
        };
        self.group_dialog = None;
        if operation.failed > 0 {
            self.error_toast(
                "Some threads could not be updated",
                operation
                    .last_error
                    .unwrap_or_else(|| "Check the connection and try again.".to_owned()),
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn reset_group_operations(&mut self, cx: &mut Context<Self>) {
        self.group_calls.clear();
        self.group_operation = None;
        self.group_dialog = None;
        cx.notify();
    }

    /// An environment going offline cannot answer its in-flight group writes. Settle those
    /// calls as failures rather than leaving the dialog busy forever.
    pub(super) fn fail_group_environment(&mut self, environment: &str, cx: &mut Context<Self>) {
        let tokens: Vec<u64> = self
            .group_calls
            .iter()
            .filter(|(_, call)| call.environment == environment)
            .map(|(token, _)| *token)
            .collect();
        if tokens.is_empty() {
            return;
        }
        let label = self.environment_label(environment);
        let Some(operation) = self.group_operation.as_mut() else {
            self.group_calls
                .retain(|_, call| call.environment != environment);
            return;
        };
        for token in tokens {
            self.group_calls.remove(&token);
            operation.pending = operation.pending.saturating_sub(1);
            operation.failed += 1;
        }
        operation.last_error = Some(format!(
            "{label} went offline; its threads were not updated."
        ));
        let done = operation.pending == 0;
        if done {
            self.finish_group_operation(cx);
        } else {
            cx.notify();
        }
    }

    fn environment_has_group_permission(&self, environment: &str) -> bool {
        self.session_permissions
            .get(environment)
            .is_some_and(|permission| permission.grants(ScopeRequirement::OrchestrationOperate))
    }

    #[cfg(test)]
    pub(super) fn group_dialog_input(&self) -> Option<Entity<InputState>> {
        self.group_dialog
            .as_ref()
            .map(|dialog| dialog.input.clone())
    }

    #[cfg(test)]
    pub(super) fn group_dialog_request(&self) -> Option<Request> {
        self.group_dialog.as_ref().map(|dialog| dialog.request)
    }

    pub(super) fn group_dialog_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.group_dialog.as_ref()?;
        let theme = Tokens::of(cx);
        let busy = self.group_operation.is_some();
        let title = match dialog.request {
            Request::Add => "Add to group",
            Request::Rename => "Rename group",
            Request::Dissolve => "Ungroup threads",
        };
        let name = dialog.input.read(cx).value();
        let trimmed = name.trim();
        let can_submit = !busy
            && (dialog.request == Request::Dissolve
                || (!trimmed.is_empty() && trimmed.chars().count() <= MAX_GROUP_NAME));
        let view = cx.entity();
        let input = dialog.input.clone();
        let mut body = v_flex().gap_3();
        if dialog.request == Request::Dissolve {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Threads stay in their current lists."),
            );
        } else {
            body = body.child(
                div()
                    .id("thread-group-name")
                    .debug_selector(|| "thread-group-name".to_owned())
                    .w_full()
                    .h(px(32.))
                    .px(px(11.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.input)
                    .bg(theme.background)
                    .text_size(px(14.))
                    .child(
                        Input::new(&input)
                            .appearance(false)
                            .bordered(false)
                            .disabled(busy)
                            .h(px(30.))
                            .px_0(),
                    ),
            );
        }
        if dialog.request == Request::Add && !dialog.groups.is_empty() {
            let query = trimmed.to_lowercase();
            let mut list = v_flex().gap_1();
            for group in &dialog.groups {
                if !query.is_empty() && !group.name.to_lowercase().contains(&query) {
                    continue;
                }
                let label = group.name.clone();
                let view = view.clone();
                let group = group.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!(
                            "thread-group-join-{}",
                            group.id
                        )))
                        .debug_selector({
                            let id = format!("thread-group-join-{}", group.id);
                            move || id.clone()
                        })
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(36.))
                        .px_2()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.accent))
                        .child(
                            Icon::new(Icons::ListTree)
                                .size_3p5()
                                .text_color(theme.muted_foreground),
                        )
                        .child(div().truncate().child(label))
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| this.join_dialog_group(group.clone(), cx));
                        }),
                );
            }
            body = body.child(list);
        }
        if let Some(error) = &dialog.error {
            body = body.child(
                div()
                    .id("thread-group-error")
                    .text_xs()
                    .text_color(theme.destructive)
                    .child(error.clone()),
            );
        }
        let cancel = Button::new("thread-group-cancel")
            .small()
            .outline()
            .label("Cancel")
            .disabled(busy)
            .on_click({
                let view = view.clone();
                move |_, _, cx| view.update(cx, |this, cx| this.cancel_group_dialog(cx))
            });
        let confirm_label = match dialog.request {
            Request::Dissolve => "Ungroup threads",
            Request::Rename => "Save",
            Request::Add if self.group_named(trimmed).is_some() => "Add to group",
            Request::Add => "Create group",
        };
        let confirm = Button::new("thread-group-confirm")
            .small()
            .primary()
            .label(confirm_label)
            .disabled(!can_submit)
            .on_click({
                let view = view.clone();
                move |_, _, cx| view.update(cx, |this, cx| this.submit_group_dialog(cx))
            });
        let dialog_id = "thread-group-dialog";
        let close = {
            let view = view.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| this.cancel_group_dialog(cx))
            }
        };
        Some(
            div()
                .id(dialog_id)
                .debug_selector(|| dialog_id.to_owned())
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("thread-group-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(theme.backdrop())
                        .on_click(close),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_4()
                        .child(
                            v_flex()
                                .id("thread-group-card")
                                .occlude()
                                .w(px(448.))
                                .max_w_full()
                                .rounded(px(16.))
                                .border_1()
                                .border_color(theme.border)
                                .bg(theme.background)
                                .shadow_lg()
                                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if event.keystroke.key == "escape"
                                        && this.group_operation.is_none()
                                    {
                                        cx.stop_propagation();
                                        this.cancel_group_dialog(cx);
                                    }
                                }))
                                .child(
                                    v_flex().gap_2().px_6().pt_6().pb_3().child(
                                        div()
                                            .text_xl()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(title),
                                    ),
                                )
                                .child(v_flex().px_6().py_2().child(body))
                                .child(
                                    h_flex()
                                        .justify_end()
                                        .gap_2()
                                        .px_6()
                                        .py_4()
                                        .border_t_1()
                                        .border_color(theme.border)
                                        .bg(theme.accent)
                                        .child(
                                            div()
                                                .debug_selector(|| "thread-group-cancel".to_owned())
                                                .child(cancel),
                                        )
                                        .child(
                                            div()
                                                .debug_selector(|| {
                                                    "thread-group-confirm".to_owned()
                                                })
                                                .child(confirm),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}
