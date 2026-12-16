use super::super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::super::devices_panel::widgets::{button, dialog_of, field, labeled, note, problem};
use super::super::wizard::{
    StepHandler, wizard_footer, wizard_header, wizard_panel, wizard_popup, wizard_steps,
};
use super::*;
use crate::localization::settings_text as tr;
use gpui::{ImageSource, RenderImage, img};
use gpui_component::Disableable as _;
use gpui_component::checkbox::Checkbox;
use image::{Frame, RgbaImage};
use std::rc::Rc;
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
        if self.tailscale_setup.is_some() {
            return Some(self.tailscale_setup_view(window, cx));
        }
        if self.confirm.is_some() {
            return Some(self.confirm_view(window, cx));
        }
        if self.rename.is_some() {
            return Some(self.rename_view(window, cx));
        }
        if self.create_dialog.is_some() {
            return Some(self.create_dialog_view(window, cx));
        }
        if self.mcp_wizard.is_some() {
            return Some(self.mcp_wizard_view(cx));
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
            .confirm_label(tr("Revoke others"))
            .busy(self.mutation_pending(MutationTarget::Others)),
            AccessConfirm::RevokeClient { label, .. } => ConfirmSpec::titled(
                "access-revoke-client",
                format!("Revoke {label}?"),
                "This client will need a new pairing link before reconnecting.",
            )
            .destructive()
            .confirm_label(tr("Revoke"))
            .busy(
                self.mutation_pending(MutationTarget::Client(match &confirm {
                    AccessConfirm::RevokeClient { session_id, .. } => session_id.clone(),
                        _ => String::new(),
                })),
            ),
            AccessConfirm::NetworkAccess(mode) => ConfirmSpec::titled(
                "network-access-confirm",
                match mode {
                    ServerExposureMode::NetworkAccessible => "Enable network access?",
                    ServerExposureMode::LocalOnly => "Disable network access?",
                },
                match mode {
                    ServerExposureMode::NetworkAccessible => {
                        "After you restart T3 Code, other devices on your network can connect. Pair each device to give it access."
                    }
                    ServerExposureMode::LocalOnly => {
                        "After you restart T3 Code, devices on your local network will lose direct access. Existing tunnels can still connect."
                    }
                },
            )
            .confirm_label(match mode {
                ServerExposureMode::NetworkAccessible => "Enable on restart",
                ServerExposureMode::LocalOnly => "Disable on restart",
            })
            .busy(self.exposure.updating),
            AccessConfirm::TailscaleDisable => ConfirmSpec::titled(
                "tailscale-disable-confirm",
                "Disable Tailscale HTTPS?",
                "Restart T3 Code after saving to run the local backend without Tailscale Serve.",
            )
            .destructive()
            .confirm_label("Disable on restart")
            .busy(self.exposure.updating),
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
                        .child(tr("Terminal commands can read or change files within the server account’s permissions.")),
                );
            }
            if relay_admin && scope == "relay:configure" {
                details = details.child(
                    div()
                        .text_xs()
                        .text_color(super::super::devices_panel::widgets::warning(&Tokens::of(
                            cx,
                        )))
                        .child(tr(
                            "This client can change who can issue pairing credentials.",
                        )),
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
                tr("Client label (optional)"),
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
                                        .child(tr("Permissions")),
                                )
                                .child(note(tr("Limit what the paired client can do."), cx)),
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
                                    .child(tr("Read only"))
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
                                    .child(tr("Standard"))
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
                    .child(tr("Select at least one permission."))
                    .into_any_element(),
            );
        } else if access_write {
            body.push(
                div()
                    .text_xs()
                    .text_color(super::super::devices_panel::widgets::warning(&Tokens::of(
                        cx,
                    )))
                    .child(tr(
                        "This client can create or revoke access for other devices.",
                    ))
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
        .child(tr("Cancel"))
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
            tr("Creating…")
        } else {
            tr("Create link")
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
                                .child(tr("Reach this machine via")),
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
            .child(tr("Done"))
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
                    .child(tr("Copy link"))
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
                .child(tr("Copy code"))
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
    fn mcp_wizard_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(wizard) = self.mcp_wizard.clone() else {
            return div().into_any_element();
        };
        let Some(environment) = self.selected_environment(cx) else {
            return div().into_any_element();
        };
        if environment.id != wizard.environment {
            return div().into_any_element();
        }
        let theme = Tokens::of(cx);
        let label = self.effective_label(&environment);
        let facts = self.devices.read(cx).config_facts();
        let policy = facts.managed_policy.clone();
        let mut routes = settings_mcp::routes(&environment, &facts.direct_endpoints);
        if let Some(tunnel) = self
            .cloud_link_facts()
            .and_then(CloudLinkFacts::mcp_url)
            .and_then(settings_mcp::McpRoute::tunnel)
        {
            if !routes.iter().any(|route| route.url == tunnel.url) {
                routes.insert(0, tunnel);
            }
        }
        let view = cx.entity();
        let dismiss = {
            let view = view.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.mcp_wizard = None;
                    cx.notify();
                });
            })
        };
        let title = format!("Use T3 Code in another app (MCP) · {label}");

        let can_discover = environment
            .permission
            .grants(crate::permissions::ScopeRequirement::OrchestrationRead);
        let gate: Option<(&'static str, String, Vec<String>)> = if !environment.connected {
            Some((
                "settings-mcp-disconnected",
                format!("Connect to {label} first."),
                vec![tr("This environment is not connected.")],
            ))
        } else if !facts.loaded && !can_discover {
            Some((
                "settings-mcp-no-config",
                format!("Can't check {label}"),
                vec!["This device needs the View environment permission.".to_owned()],
            ))
        } else if !facts.loaded {
            Some((
                "settings-mcp-checking",
                format!("Checking {label}…"),
                vec![if facts.discovery_failed {
                    "The environment's configuration could not be read. Reopen this to retry."
                        .to_owned()
                } else {
                    "Reading the environment's advertised routes and MCP support.".to_owned()
                }],
            ))
        } else if !facts.mcp_approval_codes {
            Some((
                "settings-mcp-update",
                format!("Update T3 Code on {label}"),
                vec!["This environment cannot approve another app's sign-in yet.".to_owned()],
            ))
        } else if let Some(reason) = policy
            .as_ref()
            .and_then(crate::providers::ManagedPolicy::remote_clients_denial)
        {
            Some((
                "settings-mcp-managed",
                format!(
                    "Managed by {}",
                    policy
                        .as_ref()
                        .map(|p| p.organization.as_str())
                        .unwrap_or("")
                ),
                vec![reason],
            ))
        } else if routes.is_empty() {
            Some((
                "settings-mcp-missing-route",
                format!("No MCP route for {label}"),
                vec![
                    "This environment does not advertise an HTTPS or loopback route for an MCP client."
                        .to_owned(),
                ],
            ))
        } else {
            None
        };

        if let Some((selector, title, lines)) = gate {
            let header = wizard_header(title.clone(), None, div().into_any_element(), cx);
            let body = v_flex()
                .gap_2()
                .child(
                    div()
                        .id(selector)
                        .debug_selector(move || selector.to_owned())
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(title.clone()),
                )
                .children(lines.into_iter().map(|line| {
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(line)
                }))
                .into_any_element();
            let close = button("settings-mcp-close", Variant::Primary, true, cx)
                .debug_selector(|| "settings-mcp-close".to_owned())
                .child(tr("Done"))
                .on_click({
                    let view = view.clone();
                    move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.mcp_wizard = None;
                            cx.notify();
                        });
                    }
                })
                .into_any_element();
            return wizard_popup(
                "settings-mcp-wizard",
                [
                    header,
                    wizard_panel(body, cx),
                    wizard_footer(None, vec![close]),
                ],
                dismiss,
                cx,
            );
        }

        let current = wizard.step.index();
        let on_step: StepHandler = {
            let view = view.clone();
            Rc::new(move |index, _, cx| {
                let Some(step) = McpStep::from_index(index) else {
                    return;
                };
                view.update(cx, |this, cx| {
                    if let Some(wizard) = &this.mcp_wizard
                        && step.index() < wizard.step.index()
                    {
                        this.set_mcp_step(step, cx);
                    }
                });
            })
        };
        let header = wizard_header(
            title,
            None,
            wizard_steps(
                "settings-mcp-steps",
                &["App", "Access", "Connect"],
                current,
                on_step,
                cx,
            ),
            cx,
        );
        let selected_access = self.mcp_access(&environment, &wizard, cx);
        let access_denial = |access: PeerLinkAccess| {
            settings_mcp::access_denial(
                &environment.permission,
                environment.connected,
                policy.as_ref(),
                access,
                &label,
            )
        };
        let body = match wizard.step {
            McpStep::App => {
                let mut cards = h_flex().flex_wrap().gap_2();
                for target in settings_mcp::TARGETS {
                    let selected = matches!(
                        &wizard.choice,
                        Some(McpChoice::App(id)) if *id == target.id
                    );
                    let id = target.id;
                    let view = view.clone();
                    cards = cards.child(
                        div()
                            .id(SharedString::from(format!("settings-mcp-target-{id}")))
                            .debug_selector(move || format!("settings-mcp-target-{id}"))
                            .w(px(168.))
                            .min_h(px(68.))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap_1()
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(if selected {
                                theme.primary
                            } else {
                                theme.border
                            })
                            .bg(if selected {
                                theme.primary.opacity(0.08)
                            } else {
                                gpui::transparent_black()
                            })
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.accent))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(target.name),
                            )
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                match target.handoff {
                                    settings_mcp::McpHandoff::Commands { .. } => "Commands",
                                    settings_mcp::McpHandoff::Open { .. } => "Opens the app",
                                    settings_mcp::McpHandoff::CopyUrl { .. } => "Copies the URL",
                                    settings_mcp::McpHandoff::CopyMessage { .. } => {
                                        "Copies a message"
                                    }
                                },
                            ))
                            .on_click(move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.set_mcp_choice(McpChoice::App(id), cx)
                                });
                            }),
                    );
                }
                let selected = matches!(wizard.choice, Some(McpChoice::Other));
                let view = view.clone();
                v_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr("Which app?")),
                    )
                    .child(cards)
                    .child(
                        div()
                            .id("settings-mcp-target-other")
                            .debug_selector(|| "settings-mcp-target-other".to_owned())
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(if selected {
                                theme.primary
                            } else {
                                theme.border
                            })
                            .bg(if selected {
                                theme.primary.opacity(0.08)
                            } else {
                                gpui::transparent_black()
                            })
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.accent))
                            .child(div().text_sm().child(tr("Something else…")))
                            .on_click(move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.set_mcp_choice(McpChoice::Other, cx)
                                });
                            }),
                    )
                    .into_any_element()
            }
            McpStep::Access => {
                let mut rows = v_flex().gap_1();
                for access in PeerLinkAccess::ALL {
                    let denial = access_denial(access);
                    let selected = selected_access == Some(access);
                    let wire = access.wire();
                    let mut row = h_flex()
                        .id(SharedString::from(format!("settings-mcp-access-{wire}")))
                        .debug_selector(move || format!("settings-mcp-access-{wire}"))
                        .w_full()
                        .items_start()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if selected {
                            theme.primary
                        } else {
                            theme.border.opacity(0.5)
                        })
                        .bg(if selected {
                            theme.primary.opacity(0.06)
                        } else {
                            gpui::transparent_black()
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(access.label()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .line_height(px(16.))
                                        .text_color(theme.muted_foreground)
                                        .child(access.description()),
                                ),
                        );
                    if let Some(reason) = denial {
                        row = row.opacity(0.64).child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(reason),
                        );
                    } else {
                        let view = view.clone();
                        row = row.cursor_pointer().on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| this.set_mcp_access(access, cx));
                        });
                    }
                    rows = rows.child(row);
                }
                v_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr("What can the app do?")),
                    )
                    .child(rows)
                    .into_any_element()
            }
            McpStep::Connect => {
                let target = wizard.choice.as_ref().and_then(McpChoice::target);
                let compatible = settings_mcp::target_routes(target, &routes);
                let default_key = self.saved_endpoint_key(&environment);
                let selected_route = settings_mcp::select_route(
                    &compatible,
                    wizard.route_id.as_deref(),
                    default_key.as_deref(),
                );
                let mut body = v_flex().gap_4();
                let Some(route) = selected_route else {
                    let title = match target {
                        Some(target) => format!("No route for {}", target.name),
                        None => format!("No MCP route for {label}"),
                    };
                    let line = if routes.is_empty() {
                        format!(
                            "{label} does not advertise an HTTPS or loopback route for an MCP client."
                        )
                    } else {
                        format!(
                            "{label} has no public HTTPS route. Choose a command-line app or connect from an HTTPS route."
                        )
                    };
                    return wizard_popup(
                        "settings-mcp-wizard",
                        [
                            header,
                            wizard_panel(
                                v_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("settings-mcp-no-route")
                                            .debug_selector(|| "settings-mcp-no-route".to_owned())
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.muted_foreground)
                                            .child(line),
                                    )
                                    .into_any_element(),
                                cx,
                            ),
                            wizard_footer(
                                None,
                                vec![
                                    button("settings-mcp-done", Variant::Primary, true, cx)
                                        .debug_selector(|| "settings-mcp-done".to_owned())
                                        .child(tr("Done"))
                                        .on_click({
                                            let view = view.clone();
                                            move |_, _, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.mcp_wizard = None;
                                                    cx.notify();
                                                });
                                            }
                                        })
                                        .into_any_element(),
                                ],
                            ),
                        ],
                        dismiss,
                        cx,
                    );
                };
                let selected_endpoint_id = route.endpoint_id.clone();
                if compatible.len() > 1 {
                    let mut choices = v_flex().gap_1();
                    for (index, route) in compatible.iter().enumerate() {
                        let selected = route.endpoint_id == selected_endpoint_id;
                        let endpoint_id = route.endpoint_id.clone();
                        let view = view.clone();
                        choices = choices.child(
                            div()
                                .id(SharedString::from(format!("settings-mcp-route-{index}")))
                                .debug_selector(move || format!("settings-mcp-route-{index}"))
                                .cursor_pointer()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(if selected {
                                    theme.foreground.opacity(0.6)
                                } else {
                                    theme.border.opacity(0.5)
                                })
                                .bg(if selected {
                                    theme.muted.opacity(0.3)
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
                                                .child(route.label.clone()),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(route.url.clone()),
                                        ),
                                )
                                .on_click(move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.set_mcp_route(endpoint_id.clone(), cx)
                                    });
                                }),
                        );
                    }
                    body = body.child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr("Reach this environment via")),
                            )
                            .child(choices),
                    );
                }
                let copy_url = route.url.clone();
                body = body.child(
                    h_flex()
                        .id("settings-mcp-url")
                        .debug_selector(|| "settings-mcp-url".to_owned())
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.input)
                        .bg(theme.muted.opacity(0.25))
                        .px_3()
                        .py_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(tr("URL")),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .font_family("monospace")
                                .text_sm()
                                .child(route.url.clone()),
                        )
                        .child(
                            button("settings-mcp-copy-url", Variant::Ghost, true, cx)
                                .debug_selector(|| "settings-mcp-copy-url".to_owned())
                                .child(tr("Copy"))
                                .on_click({
                                    let view = view.clone();
                                    move |_, _, cx| {
                                        view.update(cx, |this, cx| {
                                            this.copy_mcp_text(
                                                copy_url.clone(),
                                                "MCP URL copied",
                                                cx,
                                            );
                                        });
                                    }
                                }),
                        ),
                );

                let mut setup = v_flex().gap_3();
                if let Some(target) = target {
                    if wizard.another_way {
                        if let Some(message) = settings_mcp::message(target, &route.url) {
                            let copy = message.clone();
                            setup = setup.child(
                                h_flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(tr("Message")),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_sm()
                                            .child(message),
                                    )
                                    .child(
                                        button(
                                            "settings-mcp-copy-message",
                                            Variant::Ghost,
                                            true,
                                            cx,
                                        )
                                        .debug_selector(|| "settings-mcp-copy-message".to_owned())
                                        .child(tr("Copy"))
                                        .on_click({
                                            let view = view.clone();
                                            move |_, _, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.copy_mcp_text(
                                                        copy.clone(),
                                                        "Message copied",
                                                        cx,
                                                    );
                                                });
                                            }
                                        }),
                                    ),
                            );
                        }
                        setup = setup.child(mcp_steps(target.steps, theme.muted_foreground));
                        if let Some(note) = target.note {
                            setup = setup.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(note),
                            );
                        }
                        if let Some(docs) = target.docs {
                            let docs = docs.to_owned();
                            let view = view.clone();
                            setup = setup.child(
                                button("settings-mcp-docs", Variant::Ghost, true, cx)
                                    .debug_selector(|| "settings-mcp-docs".to_owned())
                                    .child(format!("{} help", target.name))
                                    .on_click(move |_, _, cx| {
                                        view.update(cx, |this, cx| {
                                            this.open_mcp_url(docs.clone(), cx)
                                        });
                                    }),
                            );
                        }
                        let view = view.clone();
                        setup = setup.child(
                            button("settings-mcp-another-way", Variant::Ghost, true, cx)
                                .debug_selector(|| "settings-mcp-another-way".to_owned())
                                .child(
                                    if matches!(
                                        target.handoff,
                                        settings_mcp::McpHandoff::Commands { .. }
                                    ) {
                                        "Back to commands"
                                    } else {
                                        "Back to one click"
                                    },
                                )
                                .on_click(move |_, _, cx| {
                                    view.update(cx, |this, cx| this.set_mcp_another_way(false, cx));
                                }),
                        );
                    } else {
                        if let Some(McpPrimaryAction::Open {
                            label,
                            link,
                            app_link,
                            copy,
                            copy_title,
                        }) = settings_mcp::primary_action(target, &route.url)
                        {
                            let view = view.clone();
                            setup = setup.child(
                                button("settings-mcp-open-target", Variant::Primary, true, cx)
                                    .debug_selector(|| "settings-mcp-open-target".to_owned())
                                    .child(label)
                                    .on_click(move |_, _, cx| {
                                        view.update(cx, |this, cx| {
                                            if let Some(copy) = copy.clone() {
                                                this.copy_mcp_text(copy, copy_title, cx);
                                            }
                                            this.open_mcp_url(
                                                app_link.clone().unwrap_or_else(|| link.clone()),
                                                cx,
                                            );
                                        });
                                    }),
                            );
                        } else {
                            let commands = settings_mcp::commands(target, &route.url);
                            for (index, command) in commands.into_iter().enumerate() {
                                let copy = command.clone();
                                let view = view.clone();
                                setup = setup.child(
                                    h_flex()
                                        .min_w_0()
                                        .items_center()
                                        .gap_2()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(theme.input)
                                        .bg(theme.muted.opacity(0.25))
                                        .px_3()
                                        .py_2()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .truncate()
                                                .font_family("monospace")
                                                .text_xs()
                                                .child(command),
                                        )
                                        .child(
                                            xs_button(
                                                SharedString::from(format!(
                                                    "settings-mcp-copy-command-{index}"
                                                )),
                                                Variant::Ghost,
                                                true,
                                                cx,
                                            )
                                            .debug_selector({
                                                let selector =
                                                    format!("settings-mcp-copy-command-{index}");
                                                move || selector.clone()
                                            })
                                            .child(tr("Copy"))
                                            .on_click(
                                                move |_, _, cx| {
                                                    view.update(cx, |this, cx| {
                                                        this.copy_mcp_text(
                                                            copy.clone(),
                                                            "Command copied",
                                                            cx,
                                                        );
                                                    });
                                                },
                                            ),
                                        ),
                                );
                            }
                        }
                        if let Some(note) = target.note {
                            setup = setup.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(note),
                            );
                        }
                        let view = view.clone();
                        setup = setup.child(
                            button("settings-mcp-another-way", Variant::Ghost, true, cx)
                                .debug_selector(|| "settings-mcp-another-way".to_owned())
                                .child(tr("Set up another way"))
                                .on_click(move |_, _, cx| {
                                    view.update(cx, |this, cx| this.set_mcp_another_way(true, cx));
                                }),
                        );
                    }
                } else {
                    setup =
                        setup
                            .child(mcp_steps(settings_mcp::OTHER_STEPS, theme.muted_foreground))
                            .child(div().text_xs().text_color(theme.muted_foreground).child(tr(
                                "Apps that require their own client ID cannot connect.",
                            )));
                }
                body = body.child(setup);

                let mut approval = v_flex().gap_2();
                let access = selected_access;
                let denial = access.and_then(access_denial);
                let can_mint = access.is_some() && denial.is_none();
                let minting = wizard.minting || self.mutation_pending(MutationTarget::McpApproval);
                if let Some(approval_code) = &wizard.approval {
                    let expired = crate::usage::parse_timestamp(&approval_code.expires_at)
                        .is_none_or(|expires| expires <= crate::auth::now_ms() as i64);
                    let credential = approval_code.credential.clone();
                    let value = approval_code.credential.clone();
                    approval = approval.child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr("Code")),
                            )
                            .child(
                                div()
                                    .id("settings-mcp-code")
                                    .debug_selector(|| "settings-mcp-code".to_owned())
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .font_family("monospace")
                                    .text_sm()
                                    .child(value),
                            )
                            .child(
                                button("settings-mcp-copy-code", Variant::Ghost, true, cx)
                                    .debug_selector(|| "settings-mcp-copy-code".to_owned())
                                    .child(tr("Copy"))
                                    .on_click({
                                        let view = view.clone();
                                        move |_, _, cx| {
                                            view.update(cx, |this, cx| {
                                                this.copy_mcp_text(
                                                    credential.clone(),
                                                    "Approval code copied",
                                                    cx,
                                                );
                                            });
                                        }
                                    }),
                            ),
                    );
                    approval =
                        approval.child(div().text_xs().text_color(theme.muted_foreground).child(
                            if expired {
                                tr("The code expired.")
                            } else {
                                format!(
                                    "Expires {} · one use",
                                    mcp_expiry_countdown(&approval_code.expires_at)
                                )
                            },
                        ));
                    if expired {
                        let view = view.clone();
                        approval = approval.child(
                            button("settings-mcp-get-code", Variant::Outline, true, cx)
                                .debug_selector(|| "settings-mcp-get-code".to_owned())
                                .child(tr("New code"))
                                .on_click(move |_, _, cx| {
                                    view.update(cx, |this, cx| this.mint_mcp_approval(cx));
                                }),
                        );
                    }
                } else {
                    let label = access
                        .map(PeerLinkAccess::label)
                        .unwrap_or("this access level");
                    let get = button(
                        "settings-mcp-get-code",
                        Variant::Outline,
                        can_mint && !minting,
                        cx,
                    )
                    .debug_selector(|| "settings-mcp-get-code".to_owned())
                    .child(if minting {
                        tr("Getting code…")
                    } else {
                        tr("Get code")
                    })
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| this.mint_mcp_approval(cx));
                        }
                    });
                    approval = approval.child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_sm().child(format!("Code to approve {label}")))
                            .child(get),
                    );
                    if let Some(reason) = denial {
                        approval = approval.child(
                            div()
                                .id("settings-mcp-access-denied")
                                .debug_selector(|| "settings-mcp-access-denied".to_owned())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(reason),
                        );
                    }
                }
                if let Some(error) = &wizard.error {
                    approval = approval.child(
                        div()
                            .id("settings-mcp-error")
                            .debug_selector(|| "settings-mcp-error".to_owned())
                            .text_xs()
                            .text_color(theme.destructive)
                            .child(error.clone()),
                    );
                }
                body = body.child(approval);
                body.into_any_element()
            }
        };
        let footer = match wizard.step {
            McpStep::App => {
                let enabled = wizard.choice.is_some();
                wizard_footer(
                    None,
                    vec![
                        button("settings-mcp-next", Variant::Primary, enabled, cx)
                            .debug_selector(|| "settings-mcp-next".to_owned())
                            .child(tr("Next"))
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        if this
                                            .mcp_wizard
                                            .as_ref()
                                            .is_some_and(|wizard| wizard.choice.is_some())
                                        {
                                            this.set_mcp_step(McpStep::Access, cx);
                                        }
                                    });
                                }
                            })
                            .into_any_element(),
                    ],
                )
            }
            McpStep::Access => {
                let enabled = selected_access.is_some_and(|access| access_denial(access).is_none());
                wizard_footer(
                    None,
                    vec![
                        button("settings-mcp-back", Variant::Outline, true, cx)
                            .debug_selector(|| "settings-mcp-back".to_owned())
                            .child(tr("Back"))
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| this.set_mcp_step(McpStep::App, cx));
                                }
                            })
                            .into_any_element(),
                        button("settings-mcp-next", Variant::Primary, enabled, cx)
                            .debug_selector(|| "settings-mcp-next".to_owned())
                            .child(tr("Next"))
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.set_mcp_step(McpStep::Connect, cx)
                                    });
                                }
                            })
                            .into_any_element(),
                    ],
                )
            }
            McpStep::Connect => wizard_footer(
                None,
                vec![
                    button("settings-mcp-done", Variant::Primary, true, cx)
                        .debug_selector(|| "settings-mcp-done".to_owned())
                        .child(tr("Done"))
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.mcp_wizard = None;
                                    cx.notify();
                                });
                            }
                        })
                        .into_any_element(),
                ],
            ),
        };
        wizard_popup(
            "settings-mcp-wizard",
            [header, wizard_panel(body, cx), footer],
            dismiss,
            cx,
        )
    }
}

fn mcp_steps(steps: &[&str], muted: gpui::Hsla) -> AnyElement {
    let mut list = v_flex().gap_1();
    for (index, step) in steps.iter().enumerate() {
        list = list.child(
            h_flex()
                .items_start()
                .gap_2()
                .text_sm()
                .child(div().flex_shrink_0().child(format!("{}.", index + 1)))
                .child(div().text_color(muted).child((*step).to_owned())),
        );
    }
    list.into_any_element()
}

fn mcp_expiry_countdown(expires_at: &str) -> String {
    let Some(expires) = crate::usage::parse_timestamp(expires_at) else {
        return "soon".to_owned();
    };
    let left = (expires - crate::auth::now_ms() as i64).max(0) / 1000;
    format!("{}:{:02}", left / 60, left % 60)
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
