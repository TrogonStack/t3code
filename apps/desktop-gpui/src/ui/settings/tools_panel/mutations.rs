use super::super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::super::mcp_server_dialog::{McpServerDialog, McpServerDialogEvent};
use super::*;
use crate::connection::McpGatewayRpc;
use crate::settings_tools::mcp_server_form::{McpServerFormMode, McpServerSave};
use crate::settings_tools::{McpServerConfig, McpTransport};

pub(super) struct Editor {
    dialog: Entity<McpServerDialog>,
    environment: String,
    original: Option<McpServerConfig>,
    previous_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

pub(super) struct Removal {
    environment: String,
    name: String,
    original: McpServerConfig,
}

enum Change {
    Save(McpServerSave),
    Remove,
    SignOut,
}

#[derive(PartialEq, Eq)]
enum Stage {
    SignOut,
    Update,
}

pub(super) struct Mutation {
    token: u64,
    stage: Stage,
    environment: String,
    name: String,
    original: Option<McpServerConfig>,
    change: Change,
}

impl Mutation {
    fn settings_patch(&self) -> Value {
        let config = match &self.change {
            Change::Save(save) => json!(save.config),
            Change::Remove => Value::Null,
            Change::SignOut => unreachable!(),
        };
        json!({ "patch": { "mcpServers": { (&self.name): config } } })
    }
}

impl ToolsPanel {
    pub(super) fn can_edit(&self, cx: &App) -> bool {
        self.target_environment(cx)
            .is_some_and(|environment| environment.connected)
            && self.can_manage(cx)
            && self.can_write(cx)
            && !self.project_scoped(cx)
            && self.selected_config(cx).is_some()
    }

    pub(super) fn add_lock(&self, cx: &App) -> Option<String> {
        let policy = self.selected_config(cx)?.managed_policy.as_ref()?;
        policy
            .locks_exactly("mcpServers")
            .then(|| policy.managed_message())
    }

    pub(super) fn open_editor(
        &mut self,
        mode: McpServerFormMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mutation.is_some() || !self.can_edit(cx) {
            return;
        }
        let original = match &mode {
            McpServerFormMode::Edit { name, config } if self.managed_reason(name, cx).is_none() => {
                Some(config.clone())
            }
            McpServerFormMode::Edit { .. } => return,
            _ if self.add_lock(cx).is_some() => return,
            _ => None,
        };
        let Some(target) = self.target_environment(cx) else {
            return;
        };
        let Some(config) = self.selected_config(cx) else {
            return;
        };
        let names: Vec<_> = config.tools.mcp_servers.keys().cloned().collect();
        let previous_focus = window.focused(cx);
        let dialog = cx.new(|cx| McpServerDialog::new(mode, names, window, cx));
        let subscription = cx.subscribe_in(&dialog, window, |this, dialog, event, window, cx| {
            if !this
                .editor
                .as_ref()
                .is_some_and(|editor| editor.dialog == *dialog)
            {
                return;
            }
            match event {
                McpServerDialogEvent::Save(save) => this.save_editor(save.clone(), cx),
                McpServerDialogEvent::Cancel => {
                    let previous = this
                        .editor
                        .as_ref()
                        .and_then(|editor| editor.previous_focus.clone());
                    this.close_overlay(cx);
                    if let Some(previous) = previous {
                        window.focus(&previous, cx);
                    }
                }
            }
        });
        self.editor = Some(Editor {
            dialog,
            environment: target.id,
            original,
            previous_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(super) fn edit_server(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(config) = self
            .selected_config(cx)
            .and_then(|config| config.tools.mcp_servers.get(&name))
            .cloned()
        {
            self.open_editor(McpServerFormMode::Edit { name, config }, window, cx);
        }
    }

    pub(super) fn import_server(
        &mut self,
        server: &AgentMcpServer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(config) = self.selected_config(cx) else {
            return;
        };
        let servers = &config.tools.mcp_servers;
        if tools::is_agent_mcp_server_in_t3(server, servers) {
            return;
        }
        let name = tools::suggested_mcp_server_name(&server.name, servers);
        if let Some(mode) = McpServerFormMode::import(name, server) {
            self.open_editor(mode, window, cx);
        }
    }

    fn still_editable(
        &self,
        environment: &str,
        name: &str,
        original: Option<&McpServerConfig>,
        cx: &App,
    ) -> bool {
        self.target_environment(cx)
            .is_some_and(|target| target.id == environment)
            && self.can_edit(cx)
            && self.managed_reason(name, cx).is_none()
            && (original.is_some() || self.add_lock(cx).is_none())
            && self
                .selected_config(cx)
                .is_some_and(|config| config.tools.mcp_servers.get(name) == original)
    }

    fn save_editor(&mut self, save: McpServerSave, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        if self.mutation.is_some() {
            return;
        }
        let dialog = editor.dialog.clone();
        if !self.still_editable(
            &editor.environment,
            &save.name,
            editor.original.as_ref(),
            cx,
        ) {
            dialog.update(cx, |dialog, cx| {
                dialog.set_save_state(
                    false,
                    Some(
                        "The server or its permissions changed. Reopen this dialog and try again.",
                    ),
                    cx,
                );
            });
            return;
        }
        let must_sign_out = match editor.original.as_ref().map(|config| &config.transport) {
            Some(McpTransport::Http { url, .. }) => {
                !matches!(&save.config.transport, McpTransport::Http { url: next, .. } if next == url)
            }
            _ => false,
        };
        let mutation = Mutation {
            token: 0,
            stage: if must_sign_out {
                Stage::SignOut
            } else {
                Stage::Update
            },
            environment: editor.environment.clone(),
            name: save.name.clone(),
            original: editor.original.clone(),
            change: Change::Save(save),
        };
        dialog.update(cx, |dialog, cx| dialog.set_save_state(true, None, cx));
        self.dispatch_mutation(mutation, cx);
    }

    pub(super) fn confirm_removal(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(target) = self.target_environment(cx) else {
            return;
        };
        let Some(original) = self
            .selected_config(cx)
            .and_then(|config| config.tools.mcp_servers.get(&name))
            .cloned()
        else {
            return;
        };
        if self.mutation.is_none() && self.still_editable(&target.id, &name, Some(&original), cx) {
            self.removal = Some(Removal {
                environment: target.id,
                name,
                original,
            });
            cx.notify();
        }
    }

    pub(super) fn remove_server(&mut self, cx: &mut Context<Self>) {
        let Some(removal) = &self.removal else {
            return;
        };
        if self.mutation.is_some() {
            return;
        }
        if !self.still_editable(
            &removal.environment,
            &removal.name,
            Some(&removal.original),
            cx,
        ) {
            self.removal = None;
            self.notice("Couldn't remove the MCP server", true, cx);
            return;
        }
        let mutation = Mutation {
            token: 0,
            stage: if removal.original.transport.is_stdio() {
                Stage::Update
            } else {
                Stage::SignOut
            },
            environment: removal.environment.clone(),
            name: removal.name.clone(),
            original: Some(removal.original.clone()),
            change: Change::Remove,
        };
        self.dispatch_mutation(mutation, cx);
    }

    pub(super) fn sign_out(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(environment) = self.target_environment(cx) else {
            return;
        };
        if !environment.connected || !self.can_manage(cx) || self.mutation.is_some() {
            return;
        }
        self.dispatch_mutation(
            Mutation {
                token: 0,
                stage: Stage::SignOut,
                environment: environment.id,
                name,
                original: None,
                change: Change::SignOut,
            },
            cx,
        );
    }

    pub(super) fn signing_out(&self, name: &str) -> bool {
        self.mutation.as_ref().is_some_and(|mutation| {
            matches!(mutation.change, Change::SignOut) && mutation.name == name
        })
    }

    pub(super) fn settle_disconnected_mutation(&mut self, cx: &mut Context<Self>) {
        let disconnected = self.mutation.as_ref().is_some_and(|mutation| {
            !self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .any(|environment| environment.id == mutation.environment && environment.connected)
        });
        if disconnected && let Some(mutation) = self.mutation.take() {
            self.mutation_failed(mutation, cx);
        }
    }

    fn dispatch_mutation(&mut self, mut mutation: Mutation, cx: &mut Context<Self>) {
        let token = match mutation.stage {
            Stage::SignOut => self
                .rpc_sender(&mutation.environment)
                .and_then(|sender| McpGatewayRpc::new(sender).sign_out(&mutation.name).ok()),
            Stage::Update => self.send(
                &mutation.environment,
                Call::UpdateSettings,
                mutation.settings_patch(),
            ),
        };
        if let Some(token) = token {
            mutation.token = token;
            self.mutation = Some(mutation);
        } else {
            self.mutation_failed(mutation, cx);
        }
        cx.notify();
    }

    pub(super) fn mutation_completed(
        &mut self,
        token: u64,
        event: &CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .mutation
            .as_ref()
            .is_some_and(|mutation| mutation.token == token)
        {
            return false;
        }
        let mutation = self.mutation.take().expect("matching mutation");
        let CallEvent::Done(value) = event else {
            self.mutation_failed(mutation, cx);
            return true;
        };
        if mutation.stage == Stage::SignOut && !matches!(mutation.change, Change::SignOut) {
            if self.still_editable(
                &mutation.environment,
                &mutation.name,
                mutation.original.as_ref(),
                cx,
            ) {
                self.dispatch_mutation(
                    Mutation {
                        stage: Stage::Update,
                        ..mutation
                    },
                    cx,
                );
            } else {
                self.mutation_failed(mutation, cx);
            }
            return true;
        }

        if let Some(config) = self.configs.get_mut(&mutation.environment)
            && config.tools.mcp_servers.get(&mutation.name) == mutation.original.as_ref()
            && let Some(servers) = value.get("mcpServers").and_then(Value::as_object)
        {
            if let Some(server) = servers.get(&mutation.name) {
                if let Ok(server) = serde_json::from_value(server.clone()) {
                    config
                        .tools
                        .mcp_servers
                        .insert(mutation.name.clone(), server);
                }
            } else {
                config.tools.mcp_servers.remove(&mutation.name);
            }
        }
        match mutation.change {
            Change::Save(save) => {
                self.editor = None;
                if save.sign_in_after_save
                    && self.active
                    && self
                        .target_environment(cx)
                        .is_some_and(|target| target.id == mutation.environment)
                {
                    self.sign_in_after_save = Some(SignInTarget {
                        environment: mutation.environment.clone(),
                        server: mutation.name,
                    });
                }
                self.notice(
                    if mutation.original.is_some() {
                        "MCP server saved"
                    } else {
                        "MCP server added"
                    },
                    false,
                    cx,
                );
            }
            Change::Remove => {
                self.removal = None;
                self.notice("MCP server removed", false, cx);
            }
            Change::SignOut => self.notice("Signed out of the MCP server", false, cx),
        }
        self.refresh_after_mutation(&mutation.environment, cx);
        true
    }

    fn mutation_failed(&mut self, mutation: Mutation, cx: &mut Context<Self>) {
        if mutation.stage == Stage::Update || matches!(mutation.change, Change::SignOut) {
            self.refresh_after_mutation(&mutation.environment, cx);
        }
        match mutation.change {
            Change::Save(_) => {
                if let Some(editor) = &self.editor {
                    editor.dialog.update(cx, |dialog, cx| {
                        dialog.set_save_state(
                            false,
                            Some(
                                "Couldn't save the MCP server. Check the connection and try again.",
                            ),
                            cx,
                        );
                    });
                }
            }
            Change::Remove => {
                self.removal = None;
                self.notice("Couldn't remove the MCP server", true, cx);
            }
            Change::SignOut => self.notice("Couldn't sign out of the MCP server", true, cx),
        }
        cx.notify();
    }

    pub(super) fn refresh_after_mutation(&mut self, environment: &str, cx: &mut Context<Self>) {
        if self.active
            && self
                .target_environment(cx)
                .is_some_and(|target| target.id == environment)
        {
            self.mcp_request = None;
            self.mcp = None;
            self.refresh(cx);
        }
    }

    fn notice(&self, title: &'static str, error: bool, cx: &mut Context<Self>) {
        cx.emit(Notice {
            title: title.into(),
            description: None,
            error,
        });
    }

    pub(in crate::ui::settings) fn close_overlay(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(sign_in) = &self.sign_in {
            sign_in.dialog.update(cx, |dialog, cx| dialog.cancel(cx));
            return true;
        }
        if self.editor.is_none() && self.removal.is_none() {
            return false;
        }
        if self.mutation.is_none() {
            self.editor = None;
            self.removal = None;
            cx.notify();
        }
        true
    }

    pub(in crate::ui::settings) fn overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.active {
            return None;
        }
        self.open_sign_in_after_save(window, cx);
        if let Some(sign_in) = &self.sign_in {
            return Some(sign_in.dialog.clone().into_any_element());
        }
        if let Some(editor) = &self.editor
            && self
                .target_environment(cx)
                .is_some_and(|target| target.id == editor.environment)
        {
            return Some(editor.dialog.clone().into_any_element());
        }
        let removal = self.removal.as_ref()?;
        if !self
            .target_environment(cx)
            .is_some_and(|target| target.id == removal.environment)
        {
            return None;
        }
        let confirm = cx.entity();
        let cancel = confirm.clone();
        Some(confirm_dialog(
            ConfirmSpec::titled(
                "tools-remove-server",
                format!("Remove {}?", removal.name),
                "This server will be removed from T3 Code. Your agents' own settings stay as they are.",
            )
            .destructive()
            .confirm_label(crate::localization::settings_text("Remove"))
            .busy(self.mutation.is_some()),
            move |_, cx| confirm.update(cx, |this, cx| this.remove_server(cx)),
            move |_, cx| cancel.update(cx, |this, cx| { this.close_overlay(cx); }),
            window,
            cx,
        ))
    }
}
