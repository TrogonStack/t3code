use super::*;
use gpui::Div;

impl App {
    fn unavailable(&self) -> Option<Unavailable> {
        let (env, project) = self.composer_env()?;
        if env.status != Status::Connected {
            return None;
        }
        let place = Place {
            project: &project.id,
            cwd: None,
            lock: None,
        };
        env.info
            .as_ref()?
            .catalog
            .unavailable(place, &self.composer_model()?)
    }

    pub(in crate::app) fn model_missing(&self) -> bool {
        self.unavailable().is_some()
    }

    /// Why the server would turn the next message down.
    pub(in crate::app) fn model_refusal(&self) -> Option<String> {
        let Some(problem) = self.unavailable() else {
            return self.mode_denial();
        };
        let (title, detail) = match problem {
            Unavailable::NotAllowed {
                organization,
                provider,
            } => {
                let message = match organization {
                    Some(organization) => self
                        .local("{organization}'s policy does not allow the {label} provider.")
                        .replace("{organization}", &organization),
                    None => {
                        self.local("Your organization policy does not allow the {label} provider.")
                    }
                };
                (
                    self.local("Provider not allowed"),
                    self.local("{message} Choose another model.")
                        .replace("{message}", &message.replace("{label}", &provider)),
                )
            }
            Unavailable::TurnedOff => (
                self.local("Model turned off for this project"),
                self.local("Turn it back on from web or desktop, or choose another model."),
            ),
            Unavailable::Antigravity => (
                self.local("{provider} model unavailable")
                    .replace("{provider}", "Antigravity"),
                self.local("Set up {provider} on web or desktop, or choose another model.")
                    .replace("{provider}", "Antigravity"),
            ),
        };
        Some(format!("{title}. {detail}"))
    }

    fn mode_denial(&self) -> Option<String> {
        if !matches!(self.screen, Screen::Thread { .. }) {
            return None;
        }
        let host = self.settings_host()?;
        let catalog = self
            .catalog(host.owner)
            .filter(|catalog| catalog.above_ceiling(&host.runtime))?;
        Some(
            self.local(catalog.ceiling_message()?)
                .replace("{organization}", &self.organization(catalog)),
        )
    }

    /// Shown while the thread's mode is above what its environment allows.
    pub(in crate::app) fn mode_notice(&self, cx: &Context<Self>) -> Option<Div> {
        let (env, _) = self.composer_env()?;
        if !env.access.operate {
            return None;
        }
        let denial = self.mode_denial()?;
        let p = self.settings.prefs.appearance.palette();
        let model = self.composer_model();
        let target = model
            .and_then(|model| Some(self.catalog(env.id)?.modes(&model.instance_id)))
            .and_then(|modes| modes.into_iter().rev().find(|mode| !mode.disabled));
        Some(
            div()
                .debug_selector(|| "mode-notice".into())
                .flex()
                .flex_col()
                .items_start()
                .gap(px(7.))
                .px(px(14.))
                .pb(px(10.5))
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .text_color(rgb(p.muted))
                        .child(
                            self.local("{denial} Switch this thread's mode to continue.")
                                .replace("{denial}", &denial),
                        ),
                )
                .children(target.map(|mode| {
                    let label = self
                        .local("Switch to {mode}")
                        .replace("{mode}", &self.local(mode.label));
                    pill("switch-mode", label)
                        .bg(rgb(if p.light { 0xfafafa } else { 0x111111 }))
                        .on_click(cx.listener(move |app, _, _, cx| app.apply_runtime(mode.id, cx)))
                })),
        )
    }

    /// What is wrong with the chosen model, right above the composer.
    pub(in crate::app) fn model_notices(&self, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        let p = self.settings.prefs.appearance.palette();
        let advisory = self.composer_model().and_then(|model| {
            let (env, _) = self.composer_env()?;
            self.catalog(env.id)?.advisory(&model.instance_id).cloned()
        });
        let advisory = advisory.map(|advisory| {
            div()
                .debug_selector(|| "model-advisory".into())
                .px(px(10.5))
                .py(px(7.))
                .text_size(px(13.))
                .line_height(px(17.))
                .text_color(rgb(p.text))
                .when(advisory.broken, |d| {
                    d.bg(rgb(p.danger_bg)).text_color(rgb(p.danger))
                })
                .child(advisory.message)
                .into_any_element()
        });
        let missing = self.model_missing().then(|| {
            pill(
                "model-unavailable",
                self.local("Model unavailable. Open model settings."),
            )
            .self_start()
            .text_color(rgb(p.link))
            .on_click(cx.listener(|app, _, window, cx| app.open_thread_settings(window, cx)))
            .into_any_element()
        });
        advisory.into_iter().chain(missing).collect()
    }

    /// The choices beside the model's name on its chip, such as `High Fast`.
    pub(in crate::app) fn model_summary(&self, model: &Model, cx: &gpui::App) -> String {
        let entry = self.composer_env().and_then(|(env, project)| {
            let place = Place {
                project: &project.id,
                cwd: None,
                lock: None,
            };
            env.info.as_ref()?.catalog.entry(place, model)
        });
        let Some(entry) = entry else {
            return String::new();
        };
        let resolved = options::resolve(&entry.descriptors, &model.options);
        let field = self.composer_field();
        let control = options::prompt_control(&resolved, &field.read(cx).text());
        options::summary(
            &resolved,
            &model.options,
            control,
            &self.local("{label} On"),
            &self.local("{label} Off"),
            &self.local("Normal"),
        )
    }
}

fn pill(id: &'static str, label: String) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .min_h(px(44.))
        .px(px(21.))
        .rounded_full()
        .flex()
        .items_center()
        .text_size(px(16.))
        .line_height(px(23.))
        .font_weight(crate::MEDIUM)
        .child(label)
}
