//! `RenameEnvironmentDialog.tsx`: rename the environment on its server, so every device sees it.

use super::*;
use crate::localization::settings_text as tr;
use crate::ui::settings::devices_panel::widgets::{dialog_of, field};
use gpui::Subscription;
use gpui_component::input::{InputEvent, InputState};

/// `ENVIRONMENT_NAME_MAX_LENGTH` (packages/contracts environment.ts).
const MAX_NAME: usize = 64;

pub(super) struct RenameDialog {
    pub(super) environment: String,
    input: Entity<InputState>,
    pub(super) busy: bool,
    pub(super) error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl RenameDialog {
    pub(super) fn value(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }
}

impl ConnectionsPanel {
    pub(super) fn open_rename(
        &mut self,
        environment: &EnvState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(environment.label.clone())
                .placeholder(tr("Machine name"))
        });
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(&input, window, {
            move |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    if let Some(rename) = &mut this.rename {
                        rename.error = None;
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.save_rename(cx),
                _ => {}
            }
        }));
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.rename = Some(RenameDialog {
            environment: environment.id.clone(),
            input,
            busy: false,
            error: None,
            _subscriptions: subscriptions,
        });
        self.menu = None;
        self.icon_menu = false;
        cx.notify();
    }

    /// `RenameEnvironmentForm`'s blocked message.
    pub(super) fn rename_block(&self, env: &EnvState) -> Option<&'static str> {
        if env.phase != Phase::Connected {
            return Some("Connect to this environment to rename it.");
        }
        if !env.environment_name {
            return Some("Update T3 Code on this environment to rename it.");
        }
        if !env
            .permission
            .grants(crate::permissions::ScopeRequirement::SettingsWrite)
        {
            return Some("Your session on this environment cannot change its settings.");
        }
        None
    }

    pub(super) fn save_rename(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = &self.rename else {
            return;
        };
        if rename.busy {
            return;
        }
        let Some(env) = self
            .envs
            .iter()
            .find(|env| env.id == rename.environment)
            .cloned()
        else {
            self.rename = None;
            cx.notify();
            return;
        };
        let trimmed = rename.value(cx).trim().to_owned();
        if let Some(message) = self.rename_block(&env) {
            if let Some(rename) = &mut self.rename {
                rename.error = Some(message.to_owned());
            }
            cx.notify();
            return;
        }
        if trimmed.chars().count() > MAX_NAME {
            if let Some(rename) = &mut self.rename {
                rename.error = Some(format!("Use at most {MAX_NAME} characters."));
            }
            cx.notify();
            return;
        }
        if trimmed == env.label {
            self.rename = None;
            cx.notify();
            return;
        }
        let Some(sender) = crate::environments::sender(&env.id) else {
            if let Some(rename) = &mut self.rename {
                rename.error = Some(tr("Connect to this environment to rename it.").into());
            }
            cx.notify();
            return;
        };
        let token = super::next_token();
        let action = crate::connection::Action::Call {
            token,
            call: crate::connection::Call::UpdateSettings,
            payload: serde_json::json!({ "patch": { "environmentName": trimmed } }),
        };
        if sender.try_send(action).is_err() {
            if let Some(rename) = &mut self.rename {
                rename.error = Some(tr("This environment is not connected.").into());
            }
            cx.notify();
            return;
        }
        if let Some(rename) = &mut self.rename {
            rename.busy = true;
            rename.error = None;
        }
        self.pending.insert(token, super::Pending::Rename);
        cx.notify();
    }

    pub(super) fn rename_view(
        &mut self,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(rename) = &self.rename else {
            return div().into_any_element();
        };
        let env = self
            .envs
            .iter()
            .find(|env| env.id == rename.environment)
            .cloned();
        let blocked = env.as_ref().and_then(|env| self.rename_block(env));
        let value = rename.value(cx);
        let trimmed = value.trim();
        let unchanged = env.as_ref().is_some_and(|env| trimmed == env.label);
        let can_save =
            !rename.busy && blocked.is_none() && !unchanged && trimmed.chars().count() <= MAX_NAME;
        let input = field(&rename.input, rename.busy || blocked.is_some(), window, cx);
        let body = v_flex()
            .gap_2()
            .child(
                div()
                    .id("rename-environment-name")
                    .debug_selector(|| "rename-environment-name".to_owned())
                    .child(input),
            )
            .children(blocked.map(|message| note(message, cx)))
            .children(rename.error.clone().map(|message| problem(message, cx)))
            .into_any_element();
        let save = {
            let panel = view.clone();
            button("rename-environment-save", Variant::Primary, can_save, cx)
                .debug_selector(|| "rename-environment-save".to_owned())
                .child(if rename.busy {
                    tr("Saving…")
                } else {
                    tr("Save")
                })
                .when(can_save, |button| {
                    button
                        .on_click(move |_, _, cx| panel.update(cx, |this, cx| this.save_rename(cx)))
                })
                .into_any_element()
        };
        let cancel = {
            let panel = view.clone();
            button(
                "rename-environment-cancel",
                Variant::Outline,
                !rename.busy,
                cx,
            )
            .debug_selector(|| "rename-environment-cancel".to_owned())
            .child(tr("Cancel"))
            .when(!rename.busy, |button| {
                button.on_click(move |_, _, cx| {
                    panel.update(cx, |this, cx| {
                        this.rename = None;
                        cx.notify();
                    })
                })
            })
            .into_any_element()
        };
        let dismiss = view.clone();
        dialog_of(
            "rename-environment-dialog",
            448.,
            "Rename environment",
            "",
            vec![body],
            vec![cancel, save],
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    if !this.rename.as_ref().is_some_and(|rename| rename.busy) {
                        this.rename = None;
                        cx.notify();
                    }
                })
            },
            cx,
        )
    }
}
