//! `ProjectIconPickerDialog`: Icons, Emoji or Monogram, then one `project.update` per scoped
//! checkout on that checkout's own connection. Choosing a file stays with its own control.

use super::*;
use crate::localization::{key_or_text, settings_text as tr};
use crate::projects::{IconKind, ProjectIcon, palette_hex};
use crate::ui::project_icon::project_icon;

impl ProjectsPanel {
    pub(super) fn icon_saving(&self) -> bool {
        self.pending
            .values()
            .any(|failure| *failure == PROJECT_ICON_FAILURE)
            || self.file_icon_reading()
    }

    pub(super) fn open_icon_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.icon_saving() || !self.can_edit_group(cx) {
            return;
        }
        let (kind, fallback) = self.icon_seed(cx);
        let draft = model::IconDraft::opened(kind.as_ref(), &fallback.0, fallback.1);
        let letters = draft.letters.clone();
        self.icon_search.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.icon_letters
            .update(cx, |state, cx| state.set_value(letters, window, cx));
        self.icon_custom_emoji.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.icon_picker = Some(draft);
        cx.notify();
    }

    pub(super) fn reset_project_icon(&mut self, cx: &mut Context<Self>) {
        if self.icon_saving() {
            return;
        }
        let _ = self.write_icon_fields(
            |checkout| model::default_icon_fields(checkout.member.is_scratch),
            cx,
        );
    }

    fn commit_picked_icon(&mut self, cx: &mut Context<Self>) {
        if self.icon_saving() || !self.can_edit_group(cx) {
            return;
        }
        let Some(mut draft) = self.icon_picker.clone() else {
            return;
        };
        draft.letters = self.icon_letters.read(cx).value().to_string();
        let Some(fields) = draft.fields() else {
            return;
        };
        if self.write_icon_fields(move |_| fields.clone(), cx) {
            self.icon_picker = None;
        }
    }

    /// One `project.update` per scoped checkout, on the connection that owns it.
    fn write_icon_fields(
        &mut self,
        fields_for: impl Fn(&Checkout) -> Value,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_edit_group(cx) {
            return false;
        }
        let checkouts = self.checkouts(cx);
        if checkouts.is_empty() {
            return false;
        }
        self.error = None;
        let before = self.pending.len();
        for checkout in &checkouts {
            let payload =
                model::update_payload(&checkout.member.id, command_id(), fields_for(checkout));
            if let Some(token) = self.send_to(
                &checkout.environment,
                &checkout.member.id,
                payload,
                PROJECT_ICON_FAILURE,
            ) {
                self.pending.insert(token, PROJECT_ICON_FAILURE);
            }
        }
        cx.notify();
        self.pending.len() > before
    }

    fn icon_seed(&self, cx: &App) -> (Option<IconKind>, (String, usize)) {
        let unknown = (None, ("PR".to_owned(), 0));
        let Some(checkout) = self.checkouts(cx).into_iter().next() else {
            return self
                .selected(cx)
                .map(|entry| (None, entry.icon.fallback.clone()))
                .unwrap_or(unknown);
        };
        let Some(key) = self.scope.read(cx).search().project.clone() else {
            return unknown;
        };
        let Some(entry) = self.project_on(&checkout.environment, &key) else {
            return unknown;
        };
        let kind = entry
            .members
            .iter()
            .find(|member| member.id == checkout.member.id)
            .and_then(|member| member_kind(entry, member));
        (kind, entry.icon.fallback.clone())
    }

    pub(super) fn icon_picker_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let draft = self.icon_picker.clone()?;
        let letters = self.icon_letters.read(cx).value().to_string();
        let query = self.icon_search.read(cx).value().to_string();
        let monogram = model::monogram_text(&letters);
        let valid_monogram = model::monogram_ok(&monogram);
        let can_save = !self.icon_saving()
            && self.can_edit_group(cx)
            && match draft.mode {
                model::IconMode::Lucide => model::lucide_name_ok(&draft.name),
                model::IconMode::Emoji => model::emoji_ok(&draft.emoji),
                model::IconMode::Monogram => valid_monogram,
            };
        let mut body = vec![self.mode_row(&draft, cx)];
        if draft.mode != model::IconMode::Emoji {
            body.push(color_row(&draft, cx));
        }
        body.push(match draft.mode {
            model::IconMode::Lucide => self.lucide_grid(&draft, &query, window, cx),
            model::IconMode::Emoji => self.emoji_grid(&draft, window, cx),
            model::IconMode::Monogram => self.monogram_fields(&draft, valid_monogram, window, cx),
        });
        if let Some(error) = self.error.clone() {
            body.push(
                div()
                    .debug_selector(|| "project-icon-error".to_owned())
                    .child(problem(error, cx))
                    .into_any_element(),
            );
        }
        let view = cx.entity();
        let cancel = button("project-icon-cancel", Variant::Outline, true, cx)
            .debug_selector(|| "project-icon-cancel".to_owned())
            .child(key_or_text("c4a614427d045f96", "Cancel"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.icon_picker = None;
                cx.notify();
            }));
        let save = button("project-icon-save", Variant::Primary, can_save, cx)
            .debug_selector(|| "project-icon-save".to_owned())
            .child(
                div()
                    .debug_selector(|| format!("project-icon-save-label-{}", tr("Save icon")))
                    .child(tr("Save icon")),
            )
            .when(can_save, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.commit_picked_icon(cx)))
            });
        Some(dialog_of(
            "project-icon-dialog",
            512.,
            tr("Choose project icon"),
            tr("Choose an icon, emoji, or monogram."),
            body,
            vec![cancel.into_any_element(), save.into_any_element()],
            move |_, cx| {
                view.update(cx, |this, cx| {
                    this.icon_picker = None;
                    cx.notify();
                });
            },
            cx,
        ))
    }

    fn mode_row(&self, draft: &model::IconDraft, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let (foreground, muted, accent, border) = (
            theme.foreground,
            theme.muted_foreground,
            theme.accent,
            theme.input,
        );
        let modes = [
            model::IconMode::Lucide,
            model::IconMode::Emoji,
            model::IconMode::Monogram,
        ];
        h_flex()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .children(modes.into_iter().enumerate().map(|(index, mode)| {
                let selected = draft.mode == mode;
                let (id, label) = match mode {
                    model::IconMode::Lucide => ("project-icon-mode-lucide", tr("Icons")),
                    model::IconMode::Emoji => ("project-icon-mode-emoji", tr("Emoji")),
                    model::IconMode::Monogram => ("project-icon-mode-monogram", tr("Monogram")),
                };
                div()
                    .id(id)
                    .debug_selector(|| id.to_owned())
                    .flex_1()
                    .min_w(px(96.))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(14.))
                    .cursor_pointer()
                    .when(index + 1 < modes.len(), |item| {
                        item.border_r_1().border_color(border)
                    })
                    .text_color(if selected { foreground } else { muted })
                    .when(selected, |item| item.bg(accent))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(draft) = this.icon_picker.as_mut() {
                            draft.mode = mode;
                        }
                        cx.notify();
                    }))
            }))
            .into_any_element()
    }

    fn lucide_grid(
        &self,
        draft: &model::IconDraft,
        query: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let (accent, border, muted) = (theme.accent, theme.border, theme.muted_foreground);
        let names = model::matching_icons(query, model::lucide_catalog());
        let color = draft.color;
        let selected_name = draft.name.clone();
        let grid = if names.is_empty() {
            div()
                .py_8()
                .flex()
                .justify_center()
                .text_size(px(14.))
                .text_color(muted)
                .child(tr("No icons found."))
                .into_any_element()
        } else {
            h_flex()
                .flex_wrap()
                .gap_1()
                .children(names.into_iter().map(|name| {
                    let selected = name == selected_name;
                    let id = format!("project-icon-option-{name}");
                    let painted = project_icon(
                        &ProjectIcon {
                            kind: IconKind::Lucide {
                                name: name.clone(),
                                color,
                            },
                            fallback: ("PR".to_owned(), 0),
                            favicon: None,
                        },
                        20.,
                        cx,
                    );
                    div()
                        .id(id.clone())
                        .debug_selector(move || id.clone())
                        .size(px(36.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .border_1()
                        .border_color(if selected {
                            border
                        } else {
                            gpui::transparent_black()
                        })
                        .when(selected, |cell| cell.bg(accent))
                        .hover(move |style| style.bg(accent))
                        .child(painted)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(draft) = this.icon_picker.as_mut() {
                                draft.name = name.clone();
                            }
                            cx.notify();
                        }))
                }))
                .into_any_element()
        };
        v_flex()
            .gap_2()
            .child(sm_field(&self.icon_search, false, false, false, window, cx))
            .child(
                div()
                    .id("project-icon-grid")
                    .h(px(256.))
                    .overflow_y_scroll()
                    .child(grid),
            )
            .into_any_element()
    }

    fn emoji_grid(
        &mut self,
        draft: &model::IconDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let (accent, border, muted) = (theme.accent, theme.border, theme.muted_foreground);
        let selected = draft.emoji.clone();
        v_flex()
            .gap_3()
            .child(
                div()
                    .id("project-icon-emoji-grid")
                    .max_h(px(256.))
                    .overflow_y_scroll()
                    .child(
                        h_flex().flex_wrap().gap_1().children(
                            model::PROJECT_EMOJIS.iter().enumerate().map(
                                |(index, (emoji, label))| {
                                    let emoji = (*emoji).to_owned();
                                    let picked = emoji == selected;
                                    let id = format!("project-icon-emoji-{index}");
                                    div()
                                        .id(id.clone())
                                        .debug_selector(move || id.clone())
                                        .size(px(36.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .text_size(px(20.))
                                        .border_1()
                                        .border_color(if picked {
                                            border
                                        } else {
                                            gpui::transparent_black()
                                        })
                                        .when(picked, |cell| cell.bg(accent))
                                        .hover(move |style| style.bg(accent))
                                        .child(emoji.clone())
                                        .tooltip(tooltip(tr(label)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(draft) = this.icon_picker.as_mut() {
                                                draft.emoji = emoji.clone();
                                            }
                                            cx.notify();
                                        }))
                                },
                            ),
                        ),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(tr("Or paste any emoji")),
                    )
                    .child(sm_field(
                        &self.icon_custom_emoji,
                        false,
                        false,
                        false,
                        window,
                        cx,
                    )),
            )
            .into_any_element()
    }

    fn monogram_fields(
        &self,
        draft: &model::IconDraft,
        valid: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let letters = self.icon_letters.read(cx).value().to_string();
        let shown = if valid {
            model::monogram_text(&letters)
        } else {
            draft.fallback_letters.clone()
        };
        h_flex()
            .gap_4()
            .items_center()
            .child(project_icon(
                &ProjectIcon {
                    kind: IconKind::Monogram {
                        text: shown,
                        color: draft.color,
                    },
                    fallback: ("PR".to_owned(), 0),
                    favicon: None,
                },
                48.,
                cx,
            ))
            .child(
                v_flex()
                    .flex_1()
                    .gap_1()
                    .child(div().text_sm().child(tr("Letters")))
                    .child(sm_field(
                        &self.icon_letters,
                        false,
                        !valid,
                        false,
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr("One or two letters or numbers.")),
                    ),
            )
            .into_any_element()
    }
}

fn member_kind(entry: &ProjectEntry, member: &Member) -> Option<IconKind> {
    if member.icon.is_none() {
        return None;
    }
    if member.id == entry.id {
        return match &entry.icon.kind {
            IconKind::Auto => None,
            kind => Some(kind.clone()),
        };
    }
    model::kind_from_summary(member.icon.as_deref()?)
}

fn color_row(draft: &model::IconDraft, cx: &mut Context<ProjectsPanel>) -> AnyElement {
    let theme = Tokens::of(cx);
    let (foreground, muted) = (theme.foreground, theme.muted_foreground);
    let dark = theme.dark;
    let selected = draft.color;
    v_flex()
        .gap(px(8.))
        .child(div().text_xs().text_color(muted).child(tr("Color")))
        .child(
            h_flex().flex_wrap().gap(px(6.)).children(
                crate::projects::COLORS
                    .iter()
                    .enumerate()
                    .map(|(index, (name, ..))| {
                        let picked = index == selected;
                        let id = format!("project-icon-color-{name}");
                        div()
                            .id(id.clone())
                            .debug_selector(move || id.clone())
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_pointer()
                            .border_1()
                            .border_color(if picked {
                                foreground.opacity(0.64)
                            } else {
                                gpui::transparent_black()
                            })
                            .child(
                                div()
                                    .size(px(16.))
                                    .rounded_full()
                                    .bg(gpui::rgb(palette_hex(index, dark))),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(draft) = this.icon_picker.as_mut() {
                                    draft.color = index;
                                }
                                cx.notify();
                            }))
                    }),
            ),
        )
        .into_any_element()
}
