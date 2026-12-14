use super::super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::super::devices_panel::widgets::{button, dialog_of, field, labeled, note, problem};
use super::*;
use gpui::{ImageSource, RenderImage, img};
use gpui_component::Disableable as _;
use gpui_component::checkbox::Checkbox;
use image::{Frame, RgbaImage};
use std::sync::Arc;

/// A QR code for the pairing URL, rendered locally so the credential never leaves the app.
fn qr_image(value: &str) -> Option<Arc<RenderImage>> {
    let code = qrcode::QrCode::new(value.as_bytes()).ok()?;
    let modules = code.width() as u32;
    let scale = 4u32;
    let margin = 2u32;
    let side = (modules + margin * 2) * scale;
    let mut pixels = vec![255u8; (side * side * 4) as usize];
    for (index, color) in code.to_colors().into_iter().enumerate() {
        if color != qrcode::Color::Dark {
            continue;
        }
        let x = (index as u32 % modules + margin) * scale;
        let y = (index as u32 / modules + margin) * scale;
        for dy in 0..scale {
            for dx in 0..scale {
                let at = (((y + dy) * side + x + dx) * 4) as usize;
                pixels[at] = 0;
                pixels[at + 1] = 0;
                pixels[at + 2] = 0;
                pixels[at + 3] = 255;
            }
        }
    }
    let image = RgbaImage::from_raw(side, side, pixels)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(
        image
    )])))
}

impl AccessPanel {
    /// The Sharing & access dialog above the settings page.
    pub(in crate::ui::settings) fn overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.confirm.is_some() {
            return Some(self.confirm_view(window, cx));
        }
        if self.rename.is_some() {
            return Some(self.rename_view(window, cx));
        }
        if self.create_dialog.is_some() {
            return Some(self.create_dialog_view(window, cx));
        }
        if let Some(reveal) = &self.reveal {
            if self.live_pairing(&reveal.link_id).is_some() {
                return Some(self.reveal_view(cx));
            }
            self.reveal = None;
        }
        self.devices
            .update(cx, |devices, cx| devices.overlay(window, cx))
    }

    fn confirm_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(confirm) = self.confirm.clone() else {
            return div().into_any_element();
        };
        let spec = match &confirm {
            AccessConfirm::RevokeOthers => ConfirmSpec::titled(
                "access-revoke-others",
                "Revoke all other clients?",
                "Other paired clients will need a new pairing link before reconnecting.",
            )
            .destructive()
            .confirm_label("Revoke others")
            .busy(self.mutation_pending(MutationTarget::Others)),
            AccessConfirm::RevokeClient { label, .. } => ConfirmSpec::titled(
                "access-revoke-client",
                format!("Revoke {label}?"),
                "This client will need a new pairing link before reconnecting.",
            )
            .destructive()
            .confirm_label("Revoke")
            .busy(
                self.mutation_pending(MutationTarget::Client(match &confirm {
                    AccessConfirm::RevokeClient { session_id, .. } => session_id.clone(),
                    AccessConfirm::RevokeOthers => String::new(),
                })),
            ),
        };
        let accept = cx.entity();
        let dismiss = cx.entity();
        confirm_dialog(
            spec,
            move |_, cx| accept.update(cx, |this, cx| this.confirm_current(cx)),
            move |_, cx| dismiss.update(cx, |this, cx| this.cancel_confirm(cx)),
            window,
            cx,
        )
    }

    fn create_dialog_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(dialog) = self.create_dialog.clone() else {
            return div().into_any_element();
        };
        let Some(environment) = self.selected_environment(cx) else {
            return div().into_any_element();
        };
        let creating = self.mutation_pending(MutationTarget::Create);
        let selected = dialog
            .scopes
            .iter()
            .filter(|scope| environment.permission.grants_named(scope))
            .cloned()
            .collect::<Vec<_>>();
        let terminal = selected.iter().any(|scope| scope == "terminal:operate");
        let relay_admin = selected.iter().any(|scope| scope == "relay:configure");
        let access_write = selected.iter().any(|scope| scope == "access:write");
        let view = cx.entity();

        let mut scope_rows = Vec::new();
        for (scope, title) in settings_access::SCOPE_OPTIONS {
            if !environment.permission.grants_named(scope) {
                continue;
            }
            let checked = dialog.scopes.iter().any(|selected| selected == scope);
            let scope = (*scope).to_owned();
            let mut details = v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .child(*title),
                )
                .child(
                    div()
                        .text_xs()
                        .line_height(px(16.))
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(settings_access::scope_description(&scope)),
                );
            if terminal && scope == "terminal:operate" {
                details = details.child(
                    div()
                        .text_xs()
                        .text_color(super::super::devices_panel::widgets::warning(&Tokens::of(cx)))
                        .child("Terminal commands can read or change files within the server account's permissions."),
                );
            }
            if relay_admin && scope == "relay:configure" {
                details = details.child(
                    div()
                        .text_xs()
                        .text_color(super::super::devices_panel::widgets::warning(&Tokens::of(
                            cx,
                        )))
                        .child("This client can change who can issue pairing credentials."),
                );
            }
            let row = h_flex()
                .w_full()
                .items_start()
                .gap_3()
                .px_3()
                .py(px(10.))
                .child(
                    Checkbox::new(SharedString::from(format!("settings-access-scope-{scope}")))
                        .checked(checked)
                        .disabled(creating)
                        .debug_selector({
                            let scope = scope.clone();
                            move || format!("settings-access-scope-{scope}")
                        })
                        .on_click({
                            let view = view.clone();
                            let scope = scope.clone();
                            move |checked, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.toggle_dialog_scope(&scope, *checked, cx)
                                });
                            }
                        }),
                )
                .child(details);
            scope_rows.push(row.into_any_element());
        }
        let scope_rows = if scope_rows.is_empty() {
            vec![note("This session has no permissions it can delegate.", cx).into_any_element()]
        } else {
            scope_rows
        };

        let mut body = vec![
            labeled(
                "Client label (optional)",
                div()
                    .id("settings-access-pairing-label")
                    .debug_selector(|| "settings-access-pairing-label".to_owned())
                    .child(field(&dialog.label, creating, window, cx)),
            )
            .into_any_element(),
            v_flex()
                .gap_2()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child("Permissions"),
                                )
                                .child(note("Limit what the paired client can do.", cx)),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .child(
                                    xs_button(
                                        "settings-access-preset-read-only",
                                        Variant::Outline,
                                        !creating,
                                        cx,
                                    )
                                    .debug_selector(|| {
                                        "settings-access-preset-read-only".to_owned()
                                    })
                                    .child("Read only")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, _, cx| {
                                            view.update(cx, |this, cx| {
                                                this.set_dialog_preset(true, cx)
                                            });
                                        }
                                    }),
                                )
                                .child(
                                    xs_button(
                                        "settings-access-preset-standard",
                                        Variant::Outline,
                                        !creating,
                                        cx,
                                    )
                                    .debug_selector(|| "settings-access-preset-standard".to_owned())
                                    .child("Standard")
                                    .on_click({
                                        let view = view.clone();
                                        move |_, _, cx| {
                                            view.update(cx, |this, cx| {
                                                this.set_dialog_preset(false, cx)
                                            });
                                        }
                                    }),
                                ),
                        ),
                )
                .child(
                    v_flex()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(Tokens::of(cx).input)
                        .bg(Tokens::of(cx).muted.opacity(0.25))
                        .children(scope_rows),
                )
                .into_any_element(),
        ];
        if selected.is_empty() {
            body.push(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).destructive)
                    .child("Select at least one permission.")
                    .into_any_element(),
            );
        } else if access_write {
            body.push(
                div()
                    .text_xs()
                    .text_color(super::super::devices_panel::widgets::warning(&Tokens::of(
                        cx,
                    )))
                    .child("This client can create or revoke access for other devices.")
                    .into_any_element(),
            );
        }
        if let Some(error) = &self.mutation_error {
            body.push(problem(error.clone(), cx).into_any_element());
        }
        let cancel = button(
            "settings-access-create-cancel",
            Variant::Outline,
            !creating,
            cx,
        )
        .child("Cancel")
        .on_click({
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| {
                    if !this.mutation_pending(MutationTarget::Create) {
                        this.create_dialog = None;
                        cx.notify();
                    }
                });
            }
        });
        let create = button(
            "settings-access-create-submit",
            Variant::Primary,
            !creating && !selected.is_empty(),
            cx,
        )
        .debug_selector(|| "settings-access-create-submit".to_owned())
        .child(if creating {
            "Creating…"
        } else {
            "Create link"
        })
        .on_click({
            let view = view.clone();
            move |_, _, cx| view.update(cx, |this, cx| this.create_pairing(cx))
        });
        let dismiss = view.clone();
        let element = dialog_of(
            "settings-access-create-dialog",
            560.,
            "Create pairing link",
            "Generate a one-time link that another device can use to pair with this backend as an authorized client.",
            body,
            vec![cancel.into_any_element(), create.into_any_element()],
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    if !this.mutation_pending(MutationTarget::Create) {
                        this.create_dialog = None;
                        cx.notify();
                    }
                });
            },
            cx,
        );
        if dialog.focus_label {
            let handle = dialog.label.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
            if let Some(dialog) = self.create_dialog.as_mut() {
                dialog.focus_label = false;
            }
        }
        element
    }

    fn reveal_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.sync_reveal(cx);
        let Some(reveal) = self.reveal.clone() else {
            return div().into_any_element();
        };
        let title = if reveal.is_url {
            "Pairing link"
        } else {
            "Pairing code"
        };
        let description = if reveal.is_url {
            "Open or copy this pairing URL on the device you want to connect."
        } else if reveal.mode == RevealMode::Share {
            "This endpoint only works on this machine. Use the pairing code here."
        } else {
            "Copy this one-time code into another client."
        };
        let mut body = Vec::new();
        if reveal.mode == RevealMode::Share
            && let Some(environment) = self.selected_environment(cx)
        {
            let inventory = self.endpoint_inventory(&environment, cx);
            let options = inventory
                .all
                .iter()
                .filter(|endpoint| endpoint.status != settings_access::EndpointStatus::Unavailable)
                .collect::<Vec<_>>();
            if options.len() > 1 {
                let mut choices = v_flex().gap_1();
                for (index, endpoint) in options.into_iter().enumerate() {
                    let selected = reveal.endpoint_id.as_deref() == Some(endpoint.id.as_str());
                    let id = endpoint.id.clone();
                    let link_id = reveal.link_id.clone();
                    let view = cx.entity();
                    choices = choices.child(
                        div()
                            .id(SharedString::from(format!(
                                "settings-access-share-endpoint-{index}"
                            )))
                            .debug_selector({
                                let id = format!("settings-access-share-endpoint-{index}");
                                move || id.clone()
                            })
                            .cursor_pointer()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(if selected {
                                Tokens::of(cx).foreground.opacity(0.6)
                            } else {
                                Tokens::of(cx).border.opacity(0.5)
                            })
                            .bg(if selected {
                                Tokens::of(cx).muted.opacity(0.3)
                            } else {
                                gpui::transparent_black()
                            })
                            .px_3()
                            .py(px(6.))
                            .child(
                                h_flex()
                                    .items_baseline()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(endpoint.label.clone()),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(Tokens::of(cx).muted_foreground)
                                            .child(settings_access::endpoint_share_hint(endpoint)),
                                    ),
                            )
                            .on_click(move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.select_reveal_endpoint(&link_id, id.clone(), cx)
                                });
                            }),
                    );
                }
                body.push(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(Tokens::of(cx).muted_foreground)
                                .child("Reach this machine via"),
                        )
                        .child(choices)
                        .into_any_element(),
                );
            }
        }
        body.push(
            div()
                .id("settings-access-reveal-value")
                .debug_selector(|| "settings-access-reveal-value".to_owned())
                .rounded(px(8.))
                .border_1()
                .border_color(Tokens::of(cx).input)
                .bg(Tokens::of(cx).muted.opacity(0.25))
                .p_3()
                .text_xs()
                .line_height(px(18.))
                .child(reveal.value.clone())
                .into_any_element(),
        );
        if reveal.is_url {
            if let Some(qr) = qr_image(&reveal.value) {
                body.push(
                    div()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .rounded(px(8.))
                                .bg(gpui::white())
                                .p_3()
                                .child(img(ImageSource::Render(qr)).size(px(168.))),
                        )
                        .into_any_element(),
                );
            }
        }
        body.push(
            note(
                "Anyone with this value can pair once before it expires. Share it only with the device you intend to connect.",
                cx,
            )
            .into_any_element(),
        );
        let view = cx.entity();
        let done = button("settings-access-reveal-done", Variant::Outline, true, cx)
            .child("Done")
            .on_click({
                let view = view.clone();
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.reveal = None;
                        cx.notify();
                    });
                }
            });
        let mut footer = vec![done.into_any_element()];
        if reveal.is_url {
            footer.push(
                button("settings-access-copy-link", Variant::Outline, true, cx)
                    .debug_selector(|| "settings-access-copy-link".to_owned())
                    .child("Copy link")
                    .on_click({
                        let view = view.clone();
                        let id = reveal.link_id.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.copy_reveal(&id, true, cx));
                        }
                    })
                    .into_any_element(),
            );
        }
        footer.push(
            button("settings-access-copy-code", Variant::Primary, true, cx)
                .debug_selector(|| "settings-access-copy-code".to_owned())
                .child("Copy code")
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.copy_reveal(&reveal.link_id, false, cx));
                })
                .into_any_element(),
        );
        let dismiss = cx.entity();
        dialog_of(
            "settings-access-reveal-dialog",
            520.,
            title,
            description,
            body,
            footer,
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.reveal = None;
                    cx.notify();
                });
            },
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_urls_render_as_local_qr_codes() {
        assert!(qr_image("https://fixture.example/pair#token=FIXTURE-CODE").is_some());
        assert!(qr_image("").is_some());
    }
}
