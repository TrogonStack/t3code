//! `RenameEnvironmentDialog.tsx` from the Sharing & access card.

use super::*;
use crate::localization::settings_text as tr;
use crate::ui::settings::devices_panel::widgets::{button, dialog_of, field, note, problem};
use gpui::Subscription;
use gpui_component::input::{InputEvent, InputState};

const MAX_NAME: usize = 64;

pub(super) struct RenameDialog {
    pub(super) environment: String,
    action_id: String,
    input: Entity<InputState>,
    pub(super) busy: bool,
    pub(super) error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl RenameDialog {
    fn value(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }
}

impl AccessPanel {
    pub(super) fn open_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(environment) = self.selected_environment(cx) else {
            return;
        };
        let action_id = self.action_id(&environment);
        let label = self.effective_label(&environment);
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(label)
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
            environment: environment.id,
            action_id,
            input,
            busy: false,
            error: None,
            _subscriptions: subscriptions,
        });
        self.menu_open = false;
        self.icon_menu = false;
        cx.notify();
    }

    pub(super) fn save_rename(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = &self.rename else {
            return;
        };
        if rename.busy {
            return;
        }
        let Some(environment) = self
            .selected_environment(cx)
            .filter(|environment| environment.id == rename.environment)
        else {
            self.rename = None;
            cx.notify();
            return;
        };
        let facts = self.devices.read(cx).config_facts();
        if let Some(message) = Self::rename_block(&environment, &facts) {
            if let Some(rename) = &mut self.rename {
                rename.error = Some(message.to_owned());
            }
            cx.notify();
            return;
        }
        let trimmed = rename.value(cx).trim().to_owned();
        if trimmed.chars().count() > MAX_NAME {
            if let Some(rename) = &mut self.rename {
                rename.error = Some(format!("Use at most {MAX_NAME} characters."));
            }
            cx.notify();
            return;
        }
        if trimmed == self.effective_label(&environment) {
            self.rename = None;
            cx.notify();
            return;
        }
        let Some(sender) = self.sender_for(&environment.id) else {
            if let Some(rename) = &mut self.rename {
                rename.error = Some(tr("Connect to this environment to rename it.").into());
            }
            cx.notify();
            return;
        };
        let token = settings_access::next_token();
        let action_id = rename.action_id.clone();
        let sent = sender
            .try_send(Action::Call {
                token,
                call: Call::UpdateSettings,
                payload: json!({ "patch": { "environmentName": trimmed } }),
            })
            .is_ok();
        if !sent {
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
        self.environment_pending.insert(
            token,
            PendingEnvironmentAction {
                environment: environment.id,
                generation: self.generation,
                action: EnvironmentAction::Rename {
                    action_id,
                    label: trimmed,
                },
            },
        );
        cx.notify();
    }

    pub(super) fn rename_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(rename) = &self.rename else {
            return div().into_any_element();
        };
        let environment = self
            .selected_environment(cx)
            .filter(|environment| environment.id == rename.environment);
        let facts = self.devices.read(cx).config_facts();
        let blocked = environment
            .as_ref()
            .and_then(|environment| Self::rename_block(environment, &facts));
        let value = rename.value(cx);
        let trimmed = value.trim();
        let unchanged = environment
            .as_ref()
            .is_some_and(|environment| trimmed == self.effective_label(environment));
        let can_save =
            !rename.busy && blocked.is_none() && !unchanged && trimmed.chars().count() <= MAX_NAME;
        let input = field(&rename.input, rename.busy || blocked.is_some(), window, cx);
        let body = v_flex()
            .gap_2()
            .child(
                div()
                    .id("settings-access-rename-name")
                    .debug_selector(|| "settings-access-rename-name".to_owned())
                    .child(input),
            )
            .children(blocked.map(|message| note(message, cx)))
            .children(rename.error.clone().map(|message| problem(message, cx)))
            .into_any_element();
        let save = {
            let panel = cx.entity();
            button(
                "settings-access-rename-save",
                Variant::Primary,
                can_save,
                cx,
            )
            .debug_selector(|| "settings-access-rename-save".to_owned())
            .child(if rename.busy {
                tr("Saving…")
            } else {
                tr("Save")
            })
            .when(can_save, |button| {
                button.on_click(move |_, _, cx| panel.update(cx, |this, cx| this.save_rename(cx)))
            })
            .into_any_element()
        };
        let cancel = {
            let panel = cx.entity();
            button(
                "settings-access-rename-cancel",
                Variant::Outline,
                !rename.busy,
                cx,
            )
            .debug_selector(|| "settings-access-rename-cancel".to_owned())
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
        let dismiss = cx.entity();
        dialog_of(
            "settings-access-rename-dialog",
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
