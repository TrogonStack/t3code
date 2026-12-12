use super::super::mcp_sign_in_dialog::{McpSignInDialog, McpSignInDialogEvent};
use super::*;

pub(super) struct SignInTarget {
    pub environment: String,
    pub server: String,
}

pub(super) struct SignInSession {
    pub dialog: Entity<McpSignInDialog>,
    environment: String,
    previous_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

impl ToolsPanel {
    pub(super) fn can_start_sign_in(&self, name: &str, cx: &App) -> bool {
        self.active
            && self.sign_in.is_none()
            && self.editor.is_none()
            && self.removal.is_none()
            && self.mutation.is_none()
            && self.target_environment(cx).is_some_and(|environment| {
                environment.connected
                    && environment
                        .permission
                        .grants(ScopeRequirement::ProvidersManage)
            })
            && self
                .mcp
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .is_some_and(|inventory| {
                    inventory.enabled
                        && inventory.servers.iter().any(|server| {
                            server.name == name
                                && server.sign_in == tools::McpSignIn::SignedOut
                                && server.unavailable.is_none()
                        })
                })
    }

    pub(super) fn start_sign_in(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_start_sign_in(name, cx) {
            return;
        }
        let Some(target) = self.target_environment(cx) else {
            return;
        };
        let Some(sender) = self.rpc_sender(&target.id) else {
            cx.emit(Notice {
                title: "Couldn't reach the environment".to_owned(),
                description: None,
                error: true,
            });
            return;
        };
        let previous_focus = window.focused(cx);
        let dialog = cx.new(|cx| McpSignInDialog::new(name, sender, window, cx));
        let subscription = cx.subscribe_in(&dialog, window, |this, dialog, event, window, cx| {
            if !this
                .sign_in
                .as_ref()
                .is_some_and(|session| session.dialog == *dialog)
            {
                return;
            }
            let Some(session) = this.sign_in.take() else {
                return;
            };
            if let Some(focus) = session.previous_focus {
                window.focus(&focus, cx);
            }
            if let McpSignInDialogEvent::SignedIn { server } = event {
                this.refresh_after_mutation(&session.environment, cx);
                cx.emit(Notice {
                    title: format!("Signed in to {server}"),
                    description: None,
                    error: false,
                });
            }
            cx.notify();
        });
        self.sign_in = Some(SignInSession {
            dialog,
            environment: target.id,
            previous_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(super) fn discard_sign_in(&mut self, cx: &mut Context<Self>) {
        self.sign_in_after_save = None;
        if let Some(session) = self.sign_in.take() {
            session.dialog.update(cx, |dialog, cx| dialog.cancel(cx));
            cx.notify();
        }
    }

    pub(super) fn on_sign_in_call(
        &self,
        token: u64,
        event: &CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sign_in.as_ref().is_some_and(|session| {
            session
                .dialog
                .update(cx, |dialog, cx| dialog.on_call(token, event.clone(), cx))
        })
    }

    pub(super) fn open_sign_in_after_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mcp_request.is_some() || !matches!(&self.mcp, Some(Ok(_))) {
            return;
        }
        let Some(target) = self.sign_in_after_save.take() else {
            return;
        };
        if self
            .target_environment(cx)
            .is_some_and(|environment| environment.id == target.environment)
        {
            self.start_sign_in(&target.server, window, cx);
        }
    }
}
