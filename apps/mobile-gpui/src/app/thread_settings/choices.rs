use super::list::{small, subtle_icon};
use super::sheet::{Page, Prompt};
use super::*;
use crate::model_catalog::options::{Control, Descriptor};
use gpui::Div;

struct Choice {
    id: String,
    label: String,
    description: Option<String>,
    selected: bool,
    disabled: bool,
}

/// The options of the model on screen, with the prompt they are read against.
struct Options {
    descriptors: Vec<Descriptor>,
    chosen: Vec<Value>,
    control: options::PromptControl,
    prompt: String,
}

impl Options {
    fn led_by_prompt(&self, descriptor: &Descriptor) -> bool {
        options::primary(&self.descriptors).is_some_and(|first| first.id == descriptor.id)
    }
}

impl App {
    fn displayed_options(&self, host: &Host, cx: &gpui::App) -> Options {
        let pending = self
            .thread_settings
            .sheet
            .as_ref()
            .and_then(|sheet| sheet.pending.as_ref());
        let prompt = pending
            .and_then(|_| self.staged_prompt(cx).map(str::to_owned))
            .unwrap_or_else(|| self.composer_field().read(cx).text().to_owned());
        let model = pending.or(host.model.as_ref());
        let chosen = model.map(|model| model.options.clone()).unwrap_or_default();
        let descriptors = model
            .and_then(|model| self.catalog(host.owner)?.entry(host.place(), model))
            .map(|entry| options::resolve(&entry.descriptors, &chosen))
            .unwrap_or_default();
        Options {
            control: options::prompt_control(&descriptors, &prompt),
            descriptors,
            chosen,
            prompt,
        }
    }

    pub(super) fn options_block(&self, host: &Host, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let shown = self.displayed_options(host, cx);
        let pending = self
            .thread_settings
            .sheet
            .as_ref()
            .and_then(|sheet| sheet.pending.as_ref());
        let modes = self.runtime_choices(host, pending);
        let mode = compatible(&modes, &host.runtime);
        let mode = modes.iter().find(|choice| choice.id == mode);
        let mode = mode.map(|choice| self.local(choice.label));
        let manage = self
            .thread_settings
            .sheet
            .as_ref()
            .is_some_and(|sheet| sheet.manage_hidden);
        let heading = |text: &str| {
            div()
                .px(px(17.5))
                .pb(px(7.))
                .text_size(px(14.))
                .line_height(px(19.))
                .font_weight(crate::MEDIUM)
                .text_color(rgb(p.muted))
                .child(self.local(text))
        };
        let card = || {
            div()
                .mx(px(14.))
                .rounded(px(14.))
                .overflow_hidden()
                .bg(rgb(p.panel))
                .flex()
                .flex_col()
        };
        let mut options = card();
        for descriptor in &shown.descriptors {
            let id = descriptor.id.clone();
            options = options.child(match &descriptor.control {
                Control::Select { .. } => {
                    let value = if shown.control.active && shown.led_by_prompt(descriptor) {
                        Some("Ultrathink".to_owned())
                    } else {
                        descriptor.shown_label(&shown.chosen).map(str::to_owned)
                    };
                    self.option_row(&id, &descriptor.label, value, false)
                        .on_click(cx.listener(move |app, _, window, cx| {
                            window.dismiss_virtual_keyboard();
                            app.show_settings_page(Page::Choice(id.clone()), cx);
                        }))
                }
                Control::Toggle(on) => {
                    let on = on.unwrap_or(false);
                    self.switch_row(&id, &descriptor.label, on, false)
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.change_option(&id, &(!on).into(), window, cx);
                        }))
                }
            });
        }
        let runtime = self.local("Runtime");
        options = options.child(self.option_row("runtime", &runtime, mode, true).on_click(
            cx.listener(|app, _, window, cx| {
                window.dismiss_virtual_keyboard();
                app.show_settings_page(Page::Runtime, cx);
            }),
        ));
        div()
            .flex()
            .flex_col()
            .children(self.sharing_row(host, cx))
            .child(heading("Options").pt(px(7.)))
            .child(options)
            .child(heading("Catalog").pt(px(24.5)))
            .child(
                card().child(
                    self.switch_row(
                        "manage-hidden",
                        &self.local("Manage hidden models"),
                        manage,
                        true,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| app.set_manage_hidden(!manage, cx))),
                ),
            )
    }

    fn setting_row(&self, id: &str, label: &str, last: bool) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let id = format!("settings-option-{id}");
        div()
            .id(id.clone())
            .debug_selector(move || id)
            .min_h(px(44.))
            .px(px(14.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.))
            .when(!last, |d| {
                d.border_b_1().border_color(appearance::tint(p.line, 0.7))
            })
            .child(
                div()
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .font_weight(crate::MEDIUM)
                    .child(label.to_owned()),
            )
            .child(div().flex_1())
    }

    fn option_row(
        &self,
        id: &str,
        label: &str,
        value: Option<String>,
        last: bool,
    ) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        self.setting_row(id, label, last)
            .role(gpui::Role::Button)
            .aria_label(label.to_owned())
            .active(|d| d.bg(rgb(p.subtle)))
            .children(value.map(|value| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .text_color(rgb(p.muted))
                    .child(value)
            }))
            .child(icons::feed("chevron.right", 12., subtle_icon(p)))
    }

    fn switch_row(&self, id: &str, label: &str, on: bool, last: bool) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        self.setting_row(id, label, last)
            .role(gpui::Role::Switch)
            .aria_label(label.to_owned())
            .aria_toggled(on.into())
            .min_h(px(38.5))
            .child(controls::switch_track(on, p.accent))
    }

    fn sharing_row(&self, host: &Host, cx: &Context<Self>) -> Option<Div> {
        let model = host.model.as_ref()?;
        let sharing = self.catalog(host.owner)?.sharing(&model.instance_id)?;
        let email = sharing.email.clone();
        let p = self.settings.prefs.appearance.palette();
        Some(
            div()
                .px(px(10.5))
                .py(px(3.5))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.5))
                .child(
                    div()
                        .id("settings-sharing")
                        .debug_selector(|| "settings-sharing".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("ChatGPT token sharing is active"))
                        .min_h(px(38.5))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.))
                        .child(icons::provider_sized("codex", p.light, 14.))
                        .child(small(p.muted).child(self.local("Using ChatGPT plan")))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let lines = [
                                "Eligible usage uses your ChatGPT plan. Credit settings and limits are managed in ChatGPT.",
                                "Fast and Ultrafast are unavailable with this ChatGPT connection. Use an existing Codex CLI login for speed options your account supports.",
                            ];
                            let lines = lines.map(|line| app.local(line));
                            let body: Vec<_> = email.iter().cloned().chain(lines).collect();
                            app.thread_settings.alert = Some(Alert {
                                title: app.local("ChatGPT sharing is on"),
                                message: body.join("\n\n"),
                            });
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("settings-sharing-usage")
                        .debug_selector(|| "settings-sharing-usage".into())
                        .role(gpui::Role::Link)
                        .aria_label(self.local("Manage usage"))
                        .min_h(px(38.5))
                        .flex()
                        .items_center()
                        .child(
                            small(p.link)
                                .font_weight(crate::MEDIUM)
                                .child(self.local("Manage usage")),
                        )
                        .on_click(|_, _, cx| cx.open_url("https://chatgpt.com/#settings/Usage")),
                ),
        )
    }

    /// Without a model waiting for Save, a choice applies at once.
    fn change_option(
        &mut self,
        id: &str,
        value: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.settings_host() else {
            return;
        };
        let shown = self.displayed_options(&host, cx);
        let Some(descriptor) = shown.descriptors.iter().find(|entry| entry.id == id) else {
            return;
        };
        let chosen = options::change(&shown.descriptors, id, value);
        let prompt = (shown.control.active && shown.led_by_prompt(descriptor))
            .then(|| options::without_prefix(&shown.prompt).to_owned())
            .filter(|prompt| *prompt != shown.prompt);
        let source = self.composer_field().read(cx).text().to_owned();
        let Some(sheet) = &mut self.thread_settings.sheet else {
            return;
        };
        if let Some(pending) = &mut sheet.pending {
            pending.options = chosen;
            if let Some(text) = prompt {
                sheet.prompt = Some(Prompt { source, text });
            }
            cx.notify();
        } else if let Some(model) = host.model {
            if let Some(text) = prompt {
                self.write_prompt(&text, window, cx);
            }
            let options = chosen;
            self.apply_model(Model { options, ..model }, cx);
        }
    }

    pub(super) fn choice_page(&self, host: &Host, id: &str, cx: &Context<Self>) -> Div {
        let shown = self.displayed_options(host, cx);
        let Some(descriptor) = shown.descriptors.iter().find(|entry| entry.id == id) else {
            return div();
        };
        let Control::Select {
            choices, injected, ..
        } = &descriptor.control
        else {
            return div();
        };
        let led = shown.led_by_prompt(descriptor);
        let current = if shown.control.active && led {
            Some("ultrathink".to_owned())
        } else {
            descriptor.shown(&shown.chosen)
        };
        let blocked = shown.control.in_body && led;
        let rows = choices
            .iter()
            .filter(|choice| !injected.contains(&choice.id))
            .map(|choice| Choice {
                id: choice.id.clone(),
                label: choice.label.clone(),
                description: choice.description.clone(),
                selected: current.as_ref() == Some(&choice.id),
                disabled: false,
            })
            .collect();
        let option = id.to_owned();
        self.choice_card(rows, cx, move |app, choice, window, cx| {
            if blocked {
                app.thread_settings.alert = Some(Alert {
                    title: app.local("Reasoning controlled by prompt"),
                    message: app.local(
                        r#"Your prompt contains "ultrathink" in the text. Remove it to change this option."#,
                    ),
                });
                cx.notify();
                return;
            }
            app.change_option(&option, &choice.into(), window, cx);
            app.show_settings_page(Page::Models, cx);
        })
    }

    pub(super) fn runtime_page(&self, host: &Host, cx: &Context<Self>) -> Div {
        let pending = self
            .thread_settings
            .sheet
            .as_ref()
            .and_then(|sheet| sheet.pending.as_ref());
        let modes = self.runtime_choices(host, pending);
        let current = compatible(&modes, &host.runtime);
        let rows = modes
            .into_iter()
            .map(|mode| Choice {
                id: mode.id.into(),
                label: self.local(mode.label),
                description: Some(mode.description),
                selected: mode.id == current,
                disabled: mode.disabled,
            })
            .collect();
        self.choice_card(rows, cx, |app, mode, _, cx| {
            app.apply_runtime(mode, cx);
            app.show_settings_page(Page::Models, cx);
        })
    }

    fn choice_card(
        &self,
        rows: Vec<Choice>,
        cx: &Context<Self>,
        choose: impl Fn(&mut Self, &str, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let last = rows.len().saturating_sub(1);
        let rows = rows.into_iter().enumerate().map(|(index, row)| {
            let choose = choose.clone();
            let id = row.id.clone();
            let name = format!("settings-choice-{id}");
            div()
                .id(name.clone())
                .debug_selector(move || name)
                .role(gpui::Role::RadioButton)
                .aria_label(row.label.clone())
                .aria_selected(row.selected)
                .min_h(px(49.))
                .px(px(14.))
                .py(px(10.5))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.5))
                .when(index != last, |d| {
                    d.border_b_1().border_color(appearance::tint(p.line, 0.7))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.75))
                        .when(row.disabled, |d| d.opacity(0.5))
                        .child(
                            div()
                                .text_size(px(16.))
                                .line_height(px(24.3))
                                .font_weight(crate::MEDIUM)
                                .child(row.label),
                        )
                        .children(row.description.map(|text| {
                            div()
                                .text_size(px(14.))
                                .line_height(px(17.5))
                                .text_color(rgb(p.muted))
                                .child(text)
                        })),
                )
                .when(row.selected, |d| d.child(icons::check(16., p.text)))
                .when(!row.disabled, |d| {
                    d.active(|d| d.bg(rgb(p.subtle))).on_click(cx.listener(
                        move |app, _, window, cx| {
                            crate::phone::selection_tick();
                            choose(app, &id, window, cx);
                        },
                    ))
                })
        });
        div().px(px(16.)).pt(px(15.7)).pb(px(46.)).child(
            div()
                .rounded(px(14.))
                .overflow_hidden()
                .bg(rgb(p.panel))
                .children(rows),
        )
    }
}
