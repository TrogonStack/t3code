//! ACP Registry `AcpSessionManagementSection`: project-scoped native sessions and configurable
//! agent providers. All requests go through the environment that owns the selected provider.

use super::super::components::{Menu, SelectTrigger, flat_group, section_with_action, tab_stop};
use super::*;
use crate::localization::settings_text as tr;
use crate::settings_provider_sessions::{
    self as model, ConfigurableProvider, NativeSession, ProviderDraft,
};
use gpui::{Anchor, ElementId, SharedString};
use gpui_component::input::InputState;
use gpui_component::popover::Popover;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProjectChoice {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope {
    environment: String,
    instance_id: String,
    project_id: Option<String>,
}

#[derive(Clone, Debug)]
enum Pending {
    ListSessions {
        scope: Scope,
        generation: u64,
        cursor: Option<String>,
    },
    ImportSession {
        scope: Scope,
        generation: u64,
        session_id: String,
    },
    DeleteSession {
        scope: Scope,
        generation: u64,
        session_id: String,
    },
    ListProviders {
        scope: Scope,
        generation: u64,
        reset_provider_id: Option<String>,
    },
    SetProvider {
        scope: Scope,
        generation: u64,
        provider_id: String,
    },
    DisableProvider {
        scope: Scope,
        generation: u64,
        provider_id: String,
    },
    Logout {
        scope: Scope,
        generation: u64,
    },
}

impl Pending {
    fn scope(&self) -> &Scope {
        match self {
            Self::ListSessions { scope, .. }
            | Self::ImportSession { scope, .. }
            | Self::DeleteSession { scope, .. }
            | Self::ListProviders { scope, .. }
            | Self::SetProvider { scope, .. }
            | Self::DisableProvider { scope, .. }
            | Self::Logout { scope, .. } => scope,
        }
    }

    fn generation(&self) -> u64 {
        match self {
            Self::ListSessions { generation, .. }
            | Self::ImportSession { generation, .. }
            | Self::DeleteSession { generation, .. }
            | Self::ListProviders { generation, .. }
            | Self::SetProvider { generation, .. }
            | Self::DisableProvider { generation, .. }
            | Self::Logout { generation, .. } => *generation,
        }
    }
}

pub(super) struct Sessions {
    instance: Option<(String, String)>,
    scope: Option<Scope>,
    selected_projects: HashMap<(String, String), String>,
    sessions: Vec<NativeSession>,
    next_cursor: Option<String>,
    loading: bool,
    importing: Option<String>,
    deleting: Option<String>,
    logging_out: bool,
    providers: Vec<ConfigurableProvider>,
    provider_drafts: HashMap<String, ProviderDraft>,
    provider_base_inputs: HashMap<String, Entity<InputState>>,
    provider_header_inputs: HashMap<String, Entity<InputState>>,
    loading_providers: bool,
    saving_provider: Option<String>,
    project_menu: bool,
    protocol_menu: Option<String>,
    calls: HashMap<u64, Pending>,
    generation: u64,
    deleted_during_list: HashSet<String>,
    ownership_during_list: HashMap<String, (Option<String>, bool)>,
}

impl Default for Sessions {
    fn default() -> Self {
        Self {
            instance: None,
            scope: None,
            selected_projects: HashMap::new(),
            sessions: Vec::new(),
            next_cursor: None,
            loading: false,
            importing: None,
            deleting: None,
            logging_out: false,
            providers: Vec::new(),
            provider_drafts: HashMap::new(),
            provider_base_inputs: HashMap::new(),
            provider_header_inputs: HashMap::new(),
            loading_providers: false,
            saving_provider: None,
            project_menu: false,
            protocol_menu: None,
            calls: HashMap::new(),
            generation: 0,
            deleted_during_list: HashSet::new(),
            ownership_during_list: HashMap::new(),
        }
    }
}

impl Sessions {
    fn clear_content(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.sessions.clear();
        self.next_cursor = None;
        self.loading = false;
        self.importing = None;
        self.deleting = None;
        self.logging_out = false;
        self.providers.clear();
        self.provider_drafts.clear();
        self.provider_base_inputs.clear();
        self.provider_header_inputs.clear();
        self.loading_providers = false;
        self.saving_provider = None;
        self.project_menu = false;
        self.protocol_menu = None;
        self.calls.clear();
        self.deleted_during_list.clear();
        self.ownership_during_list.clear();
    }

    pub(super) fn reset(&mut self) {
        self.instance = None;
        self.scope = None;
        self.selected_projects.clear();
        self.clear_content();
    }

    pub(super) fn sync(
        &mut self,
        environment: &str,
        instance_id: &str,
        projects: &[ProjectChoice],
    ) {
        let key = (environment.to_owned(), instance_id.to_owned());
        if self.instance.as_ref() != Some(&key) {
            self.instance = Some(key.clone());
            self.scope = None;
            self.clear_content();
        }
        let selected = self
            .selected_projects
            .get(&key)
            .filter(|id| projects.iter().any(|project| project.id == **id))
            .cloned()
            .or_else(|| projects.first().map(|project| project.id.clone()));
        if self.scope.as_ref().map(|scope| &scope.project_id) != Some(&selected) {
            self.scope = Some(Scope {
                environment: environment.to_owned(),
                instance_id: instance_id.to_owned(),
                project_id: selected,
            });
            self.clear_content();
        }
    }

    fn select_project(&mut self, project_id: String) {
        let Some(scope) = self.scope.as_mut() else {
            return;
        };
        if scope.project_id.as_deref() == Some(project_id.as_str()) {
            self.project_menu = false;
            return;
        }
        self.selected_projects.insert(
            (scope.environment.clone(), scope.instance_id.clone()),
            project_id.clone(),
        );
        scope.project_id = Some(project_id);
        self.clear_content();
    }

    fn base_input(
        &mut self,
        provider_id: &str,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<ProvidersPanel>,
    ) -> Entity<InputState> {
        self.provider_base_inputs
            .entry(provider_id.to_owned())
            .or_insert_with(|| {
                cx.new(|cx| {
                    let mut input =
                        InputState::new(window, cx).placeholder("https://api.example.com");
                    input.set_value(initial, window, cx);
                    input
                })
            })
            .clone()
    }

    fn header_input(
        &mut self,
        provider_id: &str,
        window: &mut Window,
        cx: &mut Context<ProvidersPanel>,
    ) -> Entity<InputState> {
        self.provider_header_inputs
            .entry(provider_id.to_owned())
            .or_insert_with(|| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("Write-only headers JSON")
                        .masked(true)
                })
            })
            .clone()
    }

    #[cfg(test)]
    pub(super) fn set_provider_inputs_for_test(
        &mut self,
        provider_id: &str,
        base_url: &str,
        headers: &str,
        window: &mut Window,
        cx: &mut Context<ProvidersPanel>,
    ) {
        let base = self.base_input(provider_id, "", window, cx);
        base.update(cx, |input, cx| input.set_value(base_url, window, cx));
        let headers_input = self.header_input(provider_id, window, cx);
        headers_input.update(cx, |input, cx| input.set_value(headers, window, cx));
    }

    #[cfg(test)]
    pub(super) fn provider_header_value_for_test(&self, provider_id: &str, cx: &App) -> String {
        self.provider_header_inputs
            .get(provider_id)
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default()
    }
}

impl ProvidersPanel {
    #[cfg(test)]
    pub(super) fn list_sessions_for_test(&mut self, cx: &mut Context<ProvidersPanel>) {
        if let Some(scope) = self.sessions.scope.clone() {
            self.load_sessions_for(scope, None, cx);
        }
    }

    #[cfg(test)]
    pub(super) fn load_more_sessions_for_test(&mut self, cx: &mut Context<ProvidersPanel>) {
        if let Some(scope) = self.sessions.scope.clone()
            && let Some(cursor) = self.sessions.next_cursor.clone()
        {
            self.load_sessions_for(scope, Some(cursor), cx);
        }
    }

    #[cfg(test)]
    pub(super) fn import_session_for_test(
        &mut self,
        session_id: &str,
        cx: &mut Context<ProvidersPanel>,
    ) {
        self.import_session(session_id, cx);
    }

    #[cfg(test)]
    pub(super) fn delete_session_for_test(
        &mut self,
        session_id: &str,
        cx: &mut Context<ProvidersPanel>,
    ) {
        self.delete_session(session_id, cx);
    }

    #[cfg(test)]
    pub(super) fn list_providers_for_test(&mut self, cx: &mut Context<ProvidersPanel>) {
        if let Some(scope) = self.sessions.scope.clone() {
            self.load_providers_for(scope, None, cx);
        }
    }

    #[cfg(test)]
    pub(super) fn save_provider_for_test(
        &mut self,
        provider_id: &str,
        cx: &mut Context<ProvidersPanel>,
    ) {
        self.save_provider(provider_id, cx);
    }

    #[cfg(test)]
    pub(super) fn disable_provider_for_test(
        &mut self,
        provider_id: &str,
        cx: &mut Context<ProvidersPanel>,
    ) {
        self.disable_provider(provider_id, cx);
    }

    #[cfg(test)]
    pub(super) fn logout_for_test(&mut self, cx: &mut Context<ProvidersPanel>) {
        self.logout_acp(cx);
    }

    fn project_picker(
        &mut self,
        projects: &[ProjectChoice],
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(scope) = self.sessions.scope.clone() else {
            return div().into_any_element();
        };
        let selected = scope.project_id.as_deref();
        let label = selected
            .and_then(|id| projects.iter().find(|project| project.id == id))
            .map(|project| project.title.clone())
            .unwrap_or_else(|| "Select project".to_owned());
        let view = cx.entity();
        let open = self.sessions.project_menu;
        let handle = tab_stop(&ElementId::from("acp-session-project"), window, cx);
        let on_key: KeyHandler = {
            let view = view.clone();
            Rc::new(move |event, _, cx| {
                if enabled
                    && matches!(
                        event.keystroke.key.as_str(),
                        "enter" | "space" | "down" | "up"
                    )
                {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| {
                        this.sessions.project_menu = true;
                        cx.notify();
                    });
                }
            })
        };
        let labels: Vec<SharedString> = projects
            .iter()
            .map(|project| SharedString::from(project.title.clone()))
            .collect();
        let selected_index = selected
            .and_then(|id| projects.iter().position(|project| project.id == id))
            .unwrap_or(0);
        let menu = Menu {
            id: "acp-project-menu",
            labels,
            icons: vec![None; projects.len()],
            headings: Vec::new(),
            descriptions: Vec::new(),
            selected: selected_index,
            highlighted: selected_index,
            width: 220.,
            on_pick: {
                let view = view.clone();
                let ids: Vec<String> = projects.iter().map(|project| project.id.clone()).collect();
                Rc::new(move |index, _, cx| {
                    let Some(project_id) = ids.get(index).cloned() else {
                        return;
                    };
                    view.update(cx, |this, cx| {
                        this.sessions.select_project(project_id);
                        cx.notify();
                    });
                })
            },
            on_hover: Rc::new(|_, _| {}),
        };
        let trigger = SelectTrigger::new("acp-session-project", label, 176., handle, on_key)
            .debug_id("acp-session-project");
        Popover::new("acp-session-project-popover")
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change(move |next, _, cx| {
                let next = enabled && *next;
                view.update(cx, |this, cx| {
                    this.sessions.project_menu = next;
                    cx.notify();
                });
            })
            .trigger(trigger)
            .content(move |_, _, cx| select_menu(&menu, cx))
            .into_any_element()
    }

    fn protocol_picker(
        &mut self,
        provider: &ConfigurableProvider,
        draft: &ProviderDraft,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let provider_id = provider.provider_id.clone();
        let open = self.sessions.protocol_menu.as_deref() == Some(provider_id.as_str());
        let view = cx.entity();
        let handle = tab_stop(
            &ElementId::from(format!("acp-protocol-{provider_id}")),
            window,
            cx,
        );
        let on_key: KeyHandler = {
            let view = view.clone();
            let provider_id = provider_id.clone();
            Rc::new(move |event, _, cx| {
                if enabled
                    && matches!(
                        event.keystroke.key.as_str(),
                        "enter" | "space" | "down" | "up"
                    )
                {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| {
                        this.sessions.protocol_menu = Some(provider_id.clone());
                        cx.notify();
                    });
                }
            })
        };
        let label = if draft.api_type.is_empty() {
            tr("Protocol")
        } else {
            draft.api_type.clone()
        };
        let labels: Vec<SharedString> = provider
            .supported
            .iter()
            .map(|protocol| SharedString::from(protocol.clone()))
            .collect();
        let selected = provider
            .supported
            .iter()
            .position(|protocol| protocol == &draft.api_type)
            .unwrap_or(0);
        let menu = Menu {
            id: "acp-protocol-menu",
            labels,
            icons: vec![None; provider.supported.len()],
            headings: Vec::new(),
            descriptions: Vec::new(),
            selected,
            highlighted: selected,
            width: 160.,
            on_pick: {
                let view = view.clone();
                let provider_id = provider_id.clone();
                let protocols = provider.supported.clone();
                Rc::new(move |index, _, cx| {
                    let Some(protocol) = protocols.get(index).cloned() else {
                        return;
                    };
                    view.update(cx, |this, cx| {
                        if let Some(draft) = this.sessions.provider_drafts.get_mut(&provider_id) {
                            draft.api_type = protocol;
                        }
                        this.sessions.protocol_menu = None;
                        cx.notify();
                    });
                })
            },
            on_hover: Rc::new(|_, _| {}),
        };
        let trigger = SelectTrigger::new(
            format!("acp-protocol-{provider_id}"),
            label,
            144.,
            handle,
            on_key,
        );
        Popover::new(ElementId::from(format!(
            "acp-protocol-popover-{provider_id}"
        )))
        .anchor(Anchor::TopRight)
        .offset(px(4.))
        .open(open)
        .p_0()
        .appearance(false)
        .on_open_change({
            let provider_id = provider_id.clone();
            move |next, _, cx| {
                let next = enabled && *next;
                view.update(cx, |this, cx| {
                    this.sessions.protocol_menu = next.then(|| provider_id.clone());
                    cx.notify();
                });
            }
        })
        .trigger(trigger)
        .content(move |_, _, cx| select_menu(&menu, cx))
        .into_any_element()
    }

    fn native_sessions_section(
        &mut self,
        instance: &InstanceRow,
        projects: &[ProjectChoice],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let native = instance.native_sessions.clone().unwrap_or_default();
        let can_list = native.can_list;
        let can_logout = instance.auth.can_logout == Some(true)
            && !instance
                .setup
                .as_ref()
                .is_some_and(|setup| setup.can_authenticate);
        if !can_list && !can_logout {
            return None;
        }
        let environment = self.sessions.scope.as_ref()?.environment.clone();
        let read = self.sessions_permission(&environment, ScopeRequirement::OrchestrationRead, cx);
        let operate =
            self.sessions_permission(&environment, ScopeRequirement::OrchestrationOperate, cx);
        let manage = self.sessions_permission(&environment, ScopeRequirement::ProvidersManage, cx);
        let loading = self.sessions.loading;
        let mut controls = Vec::new();
        if can_logout {
            controls.push(
                xs_button(
                    "acp-logout",
                    Variant::Outline,
                    manage && !self.sessions.logging_out,
                    cx,
                )
                .debug_selector(|| "acp-logout".to_owned())
                .child(if self.sessions.logging_out {
                    tr("Logging out")
                } else {
                    tr("Log out")
                })
                .on_click(cx.listener(|this, _, _, cx| this.logout_acp(cx)))
                .into_any_element(),
            );
        }
        if can_list && !projects.is_empty() {
            controls.push(self.project_picker(projects, read, window, cx));
            let label = if loading {
                "Loading"
            } else if self.sessions.sessions.is_empty() {
                "List sessions"
            } else {
                "Refresh"
            };
            controls.push(
                xs_button(
                    "acp-session-list",
                    Variant::Outline,
                    read && !loading
                        && self
                            .sessions
                            .scope
                            .as_ref()
                            .is_some_and(|s| s.project_id.is_some()),
                    cx,
                )
                .debug_selector(|| "acp-session-list".to_owned())
                .child(label)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(scope) = this.sessions.scope.clone() {
                        this.load_sessions_for(scope, None, cx);
                    }
                }))
                .into_any_element(),
            );
        }
        let status = (can_list && projects.is_empty())
            .then(|| SharedString::from("Add a project before importing sessions."));
        let mut list = v_flex();
        if can_list && (!self.sessions.sessions.is_empty() || self.sessions.next_cursor.is_some()) {
            let mut rows = v_flex()
                .border_t_1()
                .border_b_1()
                .border_color(Tokens::of(cx).border.opacity(0.6))
                .children(
                    self.sessions
                        .sessions
                        .iter()
                        .map(|session| self.session_row(session, operate, &native, cx)),
                );
            if let Some(cursor) = self.sessions.next_cursor.clone() {
                rows = rows.child(
                    xs_button(
                        "acp-session-more",
                        Variant::GhostMuted,
                        read && !loading,
                        cx,
                    )
                    .debug_selector(|| "acp-session-more".to_owned())
                    .child(if loading {
                        tr("Loading")
                    } else {
                        tr("Load more")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(scope) = this.sessions.scope.clone() {
                            this.load_sessions_for(scope, Some(cursor.clone()), cx);
                        }
                    })),
                );
            }
            list = list.child(rows);
        }
        let control = h_flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .children(controls)
            .into_any_element();
        let mut content = v_flex().gap_2().px_4().py_3().child(
            div()
                .text_xs()
                .text_color(Tokens::of(cx).muted_foreground)
                .child(tr("Resume agent-owned conversations as T3 threads.")),
        );
        if let Some(status) = status {
            content = content.child(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(status),
            );
        }
        content = content.child(list);
        Some(
            section_with_action(
                tr("Native sessions"),
                Some(control),
                flat_group(vec![content.into_any_element()], cx),
            )
            .into_any_element(),
        )
    }

    fn session_row(
        &self,
        session: &NativeSession,
        operate: bool,
        native: &crate::providers::NativeSessions,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = session
            .title
            .clone()
            .unwrap_or_else(|| session.session_id.clone());
        let import_enabled = operate
            && native.can_import()
            && session.needs_import()
            && self.sessions.importing.is_none();
        let delete_enabled = operate
            && native.can_delete
            && session.imported_thread_id.is_none()
            && self.sessions.deleting.is_none();
        let import_label = if !session.needs_import() {
            "Imported"
        } else if self.sessions.importing.as_deref() == Some(session.session_id.as_str()) {
            "Importing"
        } else {
            "Import"
        };
        let delete_label = if self.sessions.deleting.as_deref() == Some(session.session_id.as_str())
        {
            "Deleting"
        } else {
            "Delete"
        };
        h_flex()
            .min_w_0()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py_2()
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(div().truncate().text_xs().child(title))
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(session.session_id.clone()),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .child(
                        xs_button(
                            format!("acp-import-{}", session.session_id),
                            Variant::GhostMuted,
                            import_enabled,
                            cx,
                        )
                        .debug_selector({
                            let id = session.session_id.clone();
                            move || format!("acp-import-{id}")
                        })
                        .child(import_label)
                        .on_click({
                            let id = session.session_id.clone();
                            cx.listener(move |this, _, _, cx| this.import_session(&id, cx))
                        }),
                    )
                    .children(native.can_delete.then(|| {
                        xs_button(
                            format!("acp-delete-{}", session.session_id),
                            Variant::GhostMuted,
                            delete_enabled,
                            cx,
                        )
                        .debug_selector({
                            let id = session.session_id.clone();
                            move || format!("acp-delete-{id}")
                        })
                        .child(delete_label)
                        .on_click({
                            let id = session.session_id.clone();
                            cx.listener(move |this, _, _, cx| this.delete_session(&id, cx))
                        })
                        .into_any_element()
                    })),
            )
            .into_any_element()
    }

    fn agent_providers_section(
        &mut self,
        instance: &InstanceRow,
        projects: &[ProjectChoice],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !instance.configurable_providers {
            return None;
        }
        let environment = self.sessions.scope.as_ref()?.environment.clone();
        let read = self.sessions_permission(&environment, ScopeRequirement::OrchestrationRead, cx);
        let manage = self.sessions_permission(&environment, ScopeRequirement::ProvidersManage, cx);
        let loading = self.sessions.loading_providers;
        let list_label = if loading {
            "Loading"
        } else if self.sessions.providers.is_empty() {
            "List providers"
        } else {
            "Refresh"
        };
        let list_button = xs_button(
            "acp-provider-list",
            Variant::Outline,
            read && !loading
                && self
                    .sessions
                    .scope
                    .as_ref()
                    .is_some_and(|s| s.project_id.is_some()),
            cx,
        )
        .debug_selector(|| "acp-provider-list".to_owned())
        .child(list_label)
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(scope) = this.sessions.scope.clone() {
                this.load_providers_for(scope, None, cx);
            }
        }))
        .into_any_element();
        let show_project_picker = instance
            .native_sessions
            .as_ref()
            .is_none_or(|native| !native.can_list)
            && projects.len() > 1;
        let project_picker =
            show_project_picker.then(|| self.project_picker(projects, read, window, cx));
        let mut content = v_flex().gap_3().px_4().py_3().child(
            div()
                .text_xs()
                .text_color(Tokens::of(cx).muted_foreground)
                .child(tr("Configure non-secret routing. Headers are write-only.")),
        );
        if let Some(project_picker) = project_picker {
            content = content.child(project_picker);
        }
        if !self.sessions.providers.is_empty() {
            let mut providers = v_flex()
                .border_t_1()
                .border_b_1()
                .border_color(Tokens::of(cx).border.opacity(0.6));
            for provider in self.sessions.providers.clone() {
                let draft = self
                    .sessions
                    .provider_drafts
                    .get(&provider.provider_id)
                    .cloned()
                    .unwrap_or_else(|| ProviderDraft::for_provider(&provider));
                let base_input =
                    self.sessions
                        .base_input(&provider.provider_id, &draft.base_url, window, cx);
                let header_input = self
                    .sessions
                    .header_input(&provider.provider_id, window, cx);
                let saving =
                    self.sessions.saving_provider.as_deref() == Some(provider.provider_id.as_str());
                let save_enabled = manage
                    && !loading
                    && self.sessions.saving_provider.is_none()
                    && !draft.api_type.is_empty()
                    && !base_input.read(cx).value().is_empty();
                let status = if provider.current.is_none() {
                    "Disabled"
                } else {
                    "Configured"
                };
                let status = if provider.required {
                    format!("{status} · Required")
                } else {
                    status.to_owned()
                };
                let save = xs_button(
                    format!("acp-provider-save-{}", provider.provider_id),
                    Variant::Outline,
                    save_enabled,
                    cx,
                )
                .debug_selector({
                    let id = provider.provider_id.clone();
                    move || format!("acp-provider-save-{id}")
                })
                .child(if saving { tr("Saving") } else { tr("Save") })
                .on_click({
                    let id = provider.provider_id.clone();
                    cx.listener(move |this, _, _, cx| this.save_provider(&id, cx))
                });
                let disable =
                    (manage && !provider.required && provider.current.is_some()).then(|| {
                        xs_button(
                            format!("acp-provider-disable-{}", provider.provider_id),
                            Variant::GhostMuted,
                            !loading && self.sessions.saving_provider.is_none(),
                            cx,
                        )
                        .debug_selector({
                            let id = provider.provider_id.clone();
                            move || format!("acp-provider-disable-{id}")
                        })
                        .child(tr("Disable"))
                        .on_click({
                            let id = provider.provider_id.clone();
                            cx.listener(move |this, _, _, cx| this.disable_provider(&id, cx))
                        })
                        .into_any_element()
                    });
                let protocol = self.protocol_picker(&provider, &draft, manage, window, cx);
                providers = providers.child(
                    v_flex()
                        .gap_2()
                        .px_4()
                        .py_3()
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    v_flex()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(provider.provider_id.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(Tokens::of(cx).muted_foreground)
                                                .child(status),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .gap_1()
                                        .child(save)
                                        .children(disable),
                                ),
                        )
                        .child(
                            h_flex().items_center().gap_2().child(protocol).child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .debug_selector({
                                        let id = provider.provider_id.clone();
                                        move || format!("acp-provider-base-{id}")
                                    })
                                    .child(sm_field(
                                        &base_input,
                                        false,
                                        false,
                                        !manage || saving,
                                        window,
                                        cx,
                                    )),
                            ),
                        )
                        .child(
                            div()
                                .debug_selector({
                                    let id = provider.provider_id.clone();
                                    move || format!("acp-provider-headers-{id}")
                                })
                                .child(sm_field(
                                    &header_input,
                                    false,
                                    false,
                                    !manage || saving,
                                    window,
                                    cx,
                                )),
                        ),
                );
            }
            content = content.child(providers);
        }
        Some(
            section_with_action(
                tr("Agent providers"),
                Some(list_button),
                flat_group(vec![content.into_any_element()], cx),
            )
            .into_any_element(),
        )
    }

    pub(super) fn sessions_sections(
        &mut self,
        environment: &str,
        instance: &InstanceRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if instance.driver != "acpRegistry" {
            return None;
        }
        let projects = self.acp_projects(environment);
        self.sessions.sync(environment, &instance.id, &projects);
        let native = self.native_sessions_section(instance, &projects, window, cx);
        let providers = self.agent_providers_section(instance, &projects, window, cx);
        if native.is_none() && providers.is_none() {
            return None;
        }
        Some(
            v_flex()
                .gap_6()
                .children(native)
                .children(providers)
                .into_any_element(),
        )
    }

    pub(super) fn environment_has_permission(
        &self,
        environment: &str,
        requirement: ScopeRequirement,
        cx: &App,
    ) -> bool {
        self.scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
            .is_some_and(|candidate| {
                candidate.connected && candidate.permission.grants(requirement)
            })
    }

    fn acp_projects(&self, environment: &str) -> Vec<ProjectChoice> {
        let mut projects = Vec::new();
        let mut seen = HashSet::new();
        for entry in self
            .projects
            .get(environment)
            .into_iter()
            .flatten()
            .filter(|entry| !entry.archived)
        {
            let mut add = |id: &str, title: &str, archived: bool, scratch: bool| {
                if archived || scratch || id.is_empty() || !seen.insert(id.to_owned()) {
                    return;
                }
                projects.push(ProjectChoice {
                    id: id.to_owned(),
                    title: title.to_owned(),
                });
            };
            if entry.members.is_empty() {
                add(&entry.id, &entry.title, entry.archived, entry.scratch);
            } else {
                for member in &entry.members {
                    add(
                        &member.id,
                        &member.title,
                        member.archived,
                        member.is_scratch,
                    );
                }
            }
        }
        projects.sort_by(|left, right| {
            left.title
                .to_lowercase()
                .cmp(&right.title.to_lowercase())
                .then_with(|| left.title.cmp(&right.title))
        });
        projects
    }

    fn sessions_permission(
        &self,
        environment: &str,
        requirement: ScopeRequirement,
        cx: &App,
    ) -> bool {
        self.environment_has_permission(environment, requirement, cx)
            && self.sender_for(environment).is_some()
    }

    fn send_session_call(&mut self, environment: &str, call: Call, payload: Value) -> Option<u64> {
        let sender = self.sender_for(environment)?;
        let token = self.next_token;
        self.next_token += 1;
        sender
            .try_send(Action::Call {
                token,
                call,
                payload,
            })
            .ok()
            .map(|()| token)
    }

    fn load_sessions_for(&mut self, scope: Scope, cursor: Option<String>, cx: &mut Context<Self>) {
        if self.sessions.loading || scope.project_id.is_none() {
            return;
        }
        if !self.sessions_permission(&scope.environment, ScopeRequirement::OrchestrationRead, cx) {
            return;
        }
        let Some(instance) = self
            .environment_instances(&scope.environment)
            .and_then(|instances| instances.iter().find(|row| row.id == scope.instance_id))
        else {
            return;
        };
        if instance
            .native_sessions
            .as_ref()
            .is_none_or(|native| !native.can_list)
        {
            return;
        }
        let generation = self.sessions.generation;
        let mut payload = json!({
            "instanceId": scope.instance_id,
            "projectId": scope.project_id,
        });
        if let Some(cursor) = cursor.as_ref() {
            payload["cursor"] = json!(cursor);
        }
        self.sessions.loading = true;
        self.sessions.deleted_during_list.clear();
        self.sessions.ownership_during_list.clear();
        match self.send_session_call(&scope.environment, Call::ListAcpSessions, payload) {
            Some(token) => {
                self.sessions.calls.insert(
                    token,
                    Pending::ListSessions {
                        scope,
                        generation,
                        cursor,
                    },
                );
            }
            None => {
                self.sessions.loading = false;
                self.toast(
                    cx,
                    "Could not list ACP sessions",
                    Some("The session list request could not be sent.".to_owned()),
                    true,
                );
            }
        }
        cx.notify();
    }

    fn import_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(scope) = self.sessions.scope.clone() else {
            return;
        };
        let Some(session) = self
            .sessions
            .sessions
            .iter()
            .find(|session| session.session_id == session_id)
            .cloned()
        else {
            return;
        };
        if self.sessions.importing.is_some()
            || !session.needs_import()
            || scope.project_id.is_none()
            || !self.sessions_permission(
                &scope.environment,
                ScopeRequirement::OrchestrationOperate,
                cx,
            )
        {
            return;
        }
        let Some(instance) = self
            .environment_instances(&scope.environment)
            .and_then(|instances| instances.iter().find(|row| row.id == scope.instance_id))
        else {
            return;
        };
        if instance
            .native_sessions
            .as_ref()
            .is_none_or(|native| !native.can_import())
        {
            return;
        }
        let generation = self.sessions.generation;
        let payload = json!({
            "instanceId": scope.instance_id,
            "projectId": scope.project_id,
            "sessionId": session.session_id,
            "title": session.title,
            "updatedAt": session.updated_at,
        });
        self.sessions.importing = Some(session_id.to_owned());
        match self.send_session_call(&scope.environment, Call::ImportAcpSession, payload) {
            Some(token) => {
                self.sessions.calls.insert(
                    token,
                    Pending::ImportSession {
                        scope,
                        generation,
                        session_id: session_id.to_owned(),
                    },
                );
            }
            None => {
                self.sessions.importing = None;
                self.toast(
                    cx,
                    "Could not import ACP session",
                    Some("The import request could not be sent.".to_owned()),
                    true,
                );
            }
        }
        cx.notify();
    }

    fn delete_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(scope) = self.sessions.scope.clone() else {
            return;
        };
        let Some(session) = self
            .sessions
            .sessions
            .iter()
            .find(|session| session.session_id == session_id)
            .cloned()
        else {
            return;
        };
        if self.sessions.deleting.is_some()
            || session.imported_thread_id.is_some()
            || scope.project_id.is_none()
            || !self.sessions_permission(
                &scope.environment,
                ScopeRequirement::OrchestrationOperate,
                cx,
            )
        {
            return;
        }
        let Some(instance) = self
            .environment_instances(&scope.environment)
            .and_then(|instances| instances.iter().find(|row| row.id == scope.instance_id))
        else {
            return;
        };
        if instance
            .native_sessions
            .as_ref()
            .is_none_or(|native| !native.can_delete)
        {
            return;
        }
        self.confirm = Some(Confirm {
            id: session_id.to_owned(),
            action: ConfirmAction::DeleteNativeSession {
                environment: scope.environment,
                instance_id: scope.instance_id,
                project_id: scope.project_id.unwrap_or_default(),
                session_id: session_id.to_owned(),
                title: session
                    .title
                    .clone()
                    .unwrap_or_else(|| session_id.to_owned()),
            },
        });
        cx.notify();
    }

    pub(super) fn delete_session_confirmed(
        &mut self,
        environment: &str,
        instance_id: &str,
        project_id: &str,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.sessions_permission(environment, ScopeRequirement::OrchestrationOperate, cx)
            || self.sessions.deleting.is_some()
            || self
                .sessions
                .sessions
                .iter()
                .find(|session| session.session_id == session_id)
                .is_none_or(|session| session.imported_thread_id.is_some())
        {
            return;
        }
        let scope = Scope {
            environment: environment.to_owned(),
            instance_id: instance_id.to_owned(),
            project_id: Some(project_id.to_owned()),
        };
        let generation = self.sessions.generation;
        let payload = json!({
            "instanceId": instance_id,
            "projectId": project_id,
            "sessionId": session_id,
        });
        self.sessions.deleting = Some(session_id.to_owned());
        match self.send_session_call(environment, Call::DeleteAcpSession, payload) {
            Some(token) => {
                self.sessions.calls.insert(
                    token,
                    Pending::DeleteSession {
                        scope,
                        generation,
                        session_id: session_id.to_owned(),
                    },
                );
            }
            None => {
                self.sessions.deleting = None;
                self.toast(
                    cx,
                    "Could not delete ACP session",
                    Some("The delete request could not be sent.".to_owned()),
                    true,
                );
            }
        }
        cx.notify();
    }

    fn load_providers_for(
        &mut self,
        scope: Scope,
        reset_provider_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.sessions.loading_providers || scope.project_id.is_none() {
            return;
        }
        if !self.sessions_permission(&scope.environment, ScopeRequirement::OrchestrationRead, cx) {
            return;
        }
        let generation = self.sessions.generation;
        let payload = json!({
            "instanceId": scope.instance_id,
            "projectId": scope.project_id,
        });
        self.sessions.loading_providers = true;
        match self.send_session_call(&scope.environment, Call::ListAcpProviders, payload) {
            Some(token) => {
                self.sessions.calls.insert(
                    token,
                    Pending::ListProviders {
                        scope,
                        generation,
                        reset_provider_id,
                    },
                );
            }
            None => {
                self.sessions.loading_providers = false;
                self.toast(
                    cx,
                    "Could not list ACP providers",
                    Some("The provider list request could not be sent.".to_owned()),
                    true,
                );
            }
        }
        cx.notify();
    }

    fn save_provider(&mut self, provider_id: &str, cx: &mut Context<Self>) {
        let Some(scope) = self.sessions.scope.clone() else {
            return;
        };
        let Some(provider) = self
            .sessions
            .providers
            .iter()
            .find(|provider| provider.provider_id == provider_id)
            .cloned()
        else {
            return;
        };
        if self.sessions.saving_provider.is_some()
            || self.sessions.loading_providers
            || scope.project_id.is_none()
            || !self.sessions_permission(&scope.environment, ScopeRequirement::ProvidersManage, cx)
        {
            return;
        }
        let draft = self
            .sessions
            .provider_drafts
            .get(provider_id)
            .cloned()
            .unwrap_or_else(|| ProviderDraft::for_provider(&provider));
        let base_url = self
            .sessions
            .provider_base_inputs
            .get(provider_id)
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or(draft.base_url);
        let headers_text = self
            .sessions
            .provider_header_inputs
            .get(provider_id)
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or(draft.headers);
        if draft.api_type.is_empty() || base_url.is_empty() {
            return;
        }
        let headers = match model::parse_headers(&headers_text) {
            Ok(headers) => headers,
            Err(error) => {
                self.toast(cx, "Invalid provider headers", Some(error), true);
                return;
            }
        };
        let generation = self.sessions.generation;
        let mut payload = json!({
            "instanceId": scope.instance_id,
            "projectId": scope.project_id,
            "providerId": provider.provider_id,
            "apiType": draft.api_type,
            "baseUrl": base_url,
        });
        if let Some(headers) = headers {
            payload["headers"] = json!(headers);
        }
        self.sessions.saving_provider = Some(provider_id.to_owned());
        match self.send_session_call(&scope.environment, Call::SetAcpProvider, payload) {
            Some(token) => {
                self.sessions.calls.insert(
                    token,
                    Pending::SetProvider {
                        scope,
                        generation,
                        provider_id: provider_id.to_owned(),
                    },
                );
            }
            None => {
                self.sessions.saving_provider = None;
                self.toast(
                    cx,
                    "Could not configure ACP provider",
                    Some("The provider configuration request could not be sent.".to_owned()),
                    true,
                );
            }
        }
        cx.notify();
    }

    fn disable_provider(&mut self, provider_id: &str, cx: &mut Context<Self>) {
        let Some(scope) = self.sessions.scope.clone() else {
            return;
        };
        let Some(provider) = self
            .sessions
            .providers
            .iter()
            .find(|provider| provider.provider_id == provider_id)
        else {
            return;
        };
        if self.sessions.saving_provider.is_some()
            || self.sessions.loading_providers
            || provider.required
            || provider.current.is_none()
            || scope.project_id.is_none()
            || !self.sessions_permission(&scope.environment, ScopeRequirement::ProvidersManage, cx)
        {
            return;
        }
        self.confirm = Some(Confirm {
            id: provider_id.to_owned(),
            action: ConfirmAction::DisableAcpProvider {
                environment: scope.environment,
                instance_id: scope.instance_id,
                project_id: scope.project_id.unwrap_or_default(),
                provider_id: provider_id.to_owned(),
            },
        });
        cx.notify();
    }

    pub(super) fn disable_provider_confirmed(
        &mut self,
        environment: &str,
        instance_id: &str,
        project_id: &str,
        provider_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.sessions_permission(environment, ScopeRequirement::ProvidersManage, cx)
            || self.sessions.saving_provider.is_some()
            || self
                .sessions
                .providers
                .iter()
                .find(|provider| provider.provider_id == provider_id)
                .is_none_or(|provider| provider.required || provider.current.is_none())
        {
            return;
        }
        let scope = Scope {
            environment: environment.to_owned(),
            instance_id: instance_id.to_owned(),
            project_id: Some(project_id.to_owned()),
        };
        let generation = self.sessions.generation;
        let payload = json!({
            "instanceId": instance_id,
            "projectId": project_id,
            "providerId": provider_id,
        });
        self.sessions.saving_provider = Some(provider_id.to_owned());
        match self.send_session_call(environment, Call::DisableAcpProvider, payload) {
            Some(token) => {
                self.sessions.calls.insert(
                    token,
                    Pending::DisableProvider {
                        scope,
                        generation,
                        provider_id: provider_id.to_owned(),
                    },
                );
            }
            None => {
                self.sessions.saving_provider = None;
                self.toast(
                    cx,
                    "Could not disable ACP provider",
                    Some("The provider disable request could not be sent.".to_owned()),
                    true,
                );
            }
        }
        cx.notify();
    }

    fn logout_acp(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.sessions.scope.clone() else {
            return;
        };
        if self.sessions.logging_out
            || !self.sessions_permission(&scope.environment, ScopeRequirement::ProvidersManage, cx)
        {
            return;
        }
        let Some(instance) = self
            .environment_instances(&scope.environment)
            .and_then(|instances| instances.iter().find(|row| row.id == scope.instance_id))
        else {
            return;
        };
        if instance.auth.can_logout != Some(true)
            || instance
                .setup
                .as_ref()
                .is_some_and(|setup| setup.can_authenticate)
        {
            return;
        }
        let generation = self.sessions.generation;
        self.sessions.logging_out = true;
        match self.send_session_call(
            &scope.environment,
            Call::LogoutAcpRegistry,
            json!({ "instanceId": scope.instance_id }),
        ) {
            Some(token) => {
                self.sessions
                    .calls
                    .insert(token, Pending::Logout { scope, generation });
            }
            None => {
                self.sessions.logging_out = false;
                self.toast(
                    cx,
                    "Could not log out of ACP agent",
                    Some("The logout request could not be sent.".to_owned()),
                    true,
                );
            }
        }
        cx.notify();
    }

    pub(super) fn sessions_on_call(
        &mut self,
        token: u64,
        event: CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pending) = self.sessions.calls.remove(&token) else {
            return false;
        };
        if pending.generation() != self.sessions.generation {
            return true;
        }
        let scope = pending.scope().clone();
        match pending {
            Pending::ListSessions {
                cursor: request_cursor,
                ..
            } => {
                self.sessions.loading = false;
                match event {
                    CallEvent::Done(value) => {
                        match serde_json::from_value::<model::SessionPage>(value) {
                            Ok(page) => {
                                let next_cursor = page.cursor();
                                let listed: Vec<NativeSession> = page
                                    .sessions
                                    .into_iter()
                                    .filter(|session| {
                                        !self
                                            .sessions
                                            .deleted_during_list
                                            .contains(&session.session_id)
                                    })
                                    .map(|mut session| {
                                        if let Some((thread_id, pending)) = self
                                            .sessions
                                            .ownership_during_list
                                            .get(&session.session_id)
                                        {
                                            session.imported_thread_id = thread_id.clone();
                                            session.native_history_pending = *pending;
                                        }
                                        session
                                    })
                                    .collect();
                                self.sessions.sessions = if request_cursor.is_some() {
                                    let mut sessions = std::mem::take(&mut self.sessions.sessions);
                                    sessions.extend(listed);
                                    sessions
                                } else {
                                    listed
                                };
                                self.sessions.next_cursor = next_cursor;
                                self.sessions.deleted_during_list.clear();
                                self.sessions.ownership_during_list.clear();
                            }
                            Err(error) => self.toast(
                                cx,
                                "Could not list ACP sessions",
                                Some(error.to_string()),
                                true,
                            ),
                        }
                    }
                    CallEvent::Failed(message) => {
                        self.toast(cx, "Could not list ACP sessions", Some(message), true)
                    }
                    CallEvent::Progress(_) => {}
                }
            }
            Pending::ImportSession { session_id, .. } => {
                self.sessions.importing = None;
                match event {
                    CallEvent::Done(value) => {
                        let thread_id = value["threadId"].as_str().map(str::to_owned);
                        let imported = value["imported"].as_bool() == Some(true);
                        if let Some(thread_id) = thread_id {
                            if self.sessions.loading {
                                self.sessions
                                    .ownership_during_list
                                    .insert(session_id.clone(), (Some(thread_id.clone()), false));
                            }
                            if let Some(session) = self
                                .sessions
                                .sessions
                                .iter_mut()
                                .find(|session| session.session_id == session_id)
                            {
                                session.imported_thread_id = Some(thread_id);
                                session.native_history_pending = false;
                            }
                            self.toast(
                                cx,
                                if imported {
                                    "ACP session imported"
                                } else {
                                    "ACP session already imported"
                                },
                                None,
                                false,
                            );
                        }
                    }
                    CallEvent::Failed(message) => {
                        self.toast(cx, "Could not import ACP session", Some(message), true)
                    }
                    CallEvent::Progress(_) => {}
                }
            }
            Pending::DeleteSession { session_id, .. } => {
                self.sessions.deleting = None;
                match event {
                    CallEvent::Done(_) => {
                        if self.sessions.loading {
                            self.sessions.deleted_during_list.insert(session_id.clone());
                        }
                        self.sessions
                            .sessions
                            .retain(|session| session.session_id != session_id);
                    }
                    CallEvent::Failed(message) => {
                        self.toast(cx, "Could not delete ACP session", Some(message), true)
                    }
                    CallEvent::Progress(_) => {}
                }
            }
            Pending::ListProviders {
                reset_provider_id, ..
            } => {
                self.sessions.loading_providers = false;
                match event {
                    CallEvent::Done(value) => {
                        match serde_json::from_value::<model::ProviderList>(value) {
                            Ok(listed) => {
                                let mut drafts = HashMap::new();
                                for provider in &listed.providers {
                                    let keep = reset_provider_id.as_deref()
                                        != Some(provider.provider_id.as_str());
                                    let draft = if keep {
                                        self.sessions
                                            .provider_drafts
                                            .get(&provider.provider_id)
                                            .cloned()
                                    } else {
                                        None
                                    }
                                    .unwrap_or_else(|| ProviderDraft::for_provider(provider));
                                    if !keep {
                                        self.sessions
                                            .provider_base_inputs
                                            .remove(&provider.provider_id);
                                        self.sessions
                                            .provider_header_inputs
                                            .remove(&provider.provider_id);
                                    }
                                    drafts.insert(provider.provider_id.clone(), draft);
                                }
                                self.sessions.provider_drafts = drafts;
                                self.sessions.providers = listed.providers;
                            }
                            Err(error) => self.toast(
                                cx,
                                "Could not list ACP providers",
                                Some(error.to_string()),
                                true,
                            ),
                        }
                    }
                    CallEvent::Failed(message) => {
                        self.toast(cx, "Could not list ACP providers", Some(message), true)
                    }
                    CallEvent::Progress(_) => {}
                }
            }
            Pending::SetProvider { provider_id, .. } => {
                self.sessions.saving_provider = None;
                match event {
                    CallEvent::Done(_) => {
                        self.sessions.provider_base_inputs.remove(&provider_id);
                        self.sessions.provider_header_inputs.remove(&provider_id);
                        self.load_providers_for(scope, Some(provider_id), cx);
                    }
                    CallEvent::Failed(message) => {
                        self.toast(cx, "Could not configure ACP provider", Some(message), true)
                    }
                    CallEvent::Progress(_) => {}
                }
            }
            Pending::DisableProvider { provider_id, .. } => {
                self.sessions.saving_provider = None;
                match event {
                    CallEvent::Done(_) => {
                        self.sessions.provider_base_inputs.remove(&provider_id);
                        self.sessions.provider_header_inputs.remove(&provider_id);
                        self.load_providers_for(scope, Some(provider_id), cx);
                    }
                    CallEvent::Failed(message) => {
                        self.toast(cx, "Could not disable ACP provider", Some(message), true)
                    }
                    CallEvent::Progress(_) => {}
                }
            }
            Pending::Logout { .. } => {
                self.sessions.logging_out = false;
                match event {
                    CallEvent::Done(_) => {
                        self.sessions.sessions.clear();
                        self.sessions.next_cursor = None;
                        self.sessions.generation = self.sessions.generation.wrapping_add(1);
                        self.sessions.calls.retain(|_, pending| {
                            !matches!(
                                pending,
                                Pending::ListSessions { .. }
                                    | Pending::ImportSession { .. }
                                    | Pending::DeleteSession { .. }
                            )
                        });
                        self.sessions.loading = false;
                        self.sessions.importing = None;
                        self.sessions.deleting = None;
                    }
                    CallEvent::Failed(message) => {
                        self.toast(cx, "Could not log out of ACP agent", Some(message), true)
                    }
                    CallEvent::Progress(_) => {}
                }
            }
        }
        cx.notify();
        true
    }
}
