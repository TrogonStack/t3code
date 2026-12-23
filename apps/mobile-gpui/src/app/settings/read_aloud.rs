//! Which voice reads replies aloud.
use super::*;
use crate::app::read_aloud::{Preferences as Aloud, Provider, SPEEDS, player, speed_label};
use crate::net::thread_calls::Answer;
use std::time::Duration;

const CLOUD: [(Provider, &str); 3] = [
    (Provider::Xai, "xAI"),
    (Provider::OpenRouter, "OpenRouter"),
    (Provider::ElevenLabs, "ElevenLabs"),
];
const WORD_TIMING: &str = "word-timing";
const TRANSFER_SECONDS: u64 = 1800;

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Provider,
    Model,
    Voice,
    Speed,
}

#[derive(Default)]
pub(in crate::app) struct State {
    open: Option<Field>,
    catalog: Option<Value>,
    voices: Vec<(String, String)>,
    /// The model whose download this app is waiting for.
    installing: Option<String>,
    error: String,
    task: Option<gpui::Task<()>>,
}

impl State {
    fn moves(&self) -> bool {
        let moves = |install: &Value| {
            matches!(install["state"].as_str(), Some("downloading" | "verifying"))
        };
        self.catalog.as_ref().is_some_and(|catalog| {
            let models = catalog["models"].as_array().into_iter().flatten();
            moves(&catalog["wordTimingModel"]) || models.into_iter().any(|m| moves(&m["install"]))
        }) || self.installing.is_some()
    }

    fn model<'a>(&'a self, prefs: &'a Aloud) -> (&'a str, Option<&'a Value>) {
        let catalog = self.catalog.as_ref();
        let default = catalog.and_then(|catalog| catalog["defaultModel"].as_str());
        let id = match prefs.model.as_str() {
            "" => default.unwrap_or_default(),
            id => id,
        };
        let models = catalog.and_then(|catalog| catalog["models"].as_array());
        (
            id,
            models.and_then(|all| all.iter().find(|m| m["id"] == id)),
        )
    }
}

/// The voices of the phone that speak a language, English, or are chosen already.
fn spoken_in(voices: &[(String, String)], lang: &str, chosen: &str) -> Vec<(String, String)> {
    let lang = lang.split('-').next().unwrap_or(lang);
    let speaks = |name: &str| {
        let tag = name.rsplit('(').next().unwrap_or_default();
        let tag = tag.split(['-', ')']).next().unwrap_or_default();
        tag == lang || tag == "en"
    };
    let kept = voices
        .iter()
        .filter(|(id, name)| id == chosen || speaks(name));
    kept.cloned().collect()
}

impl App {
    fn change_aloud(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Aloud)) {
        self.stop_reading(cx);
        let old = self.settings.prefs.read_aloud.clone();
        change(&mut self.settings.prefs.read_aloud);
        let new = &self.settings.prefs.read_aloud;
        if (old.provider, &old.environment) != (new.provider, &new.environment) {
            self.aloud.panel = State::default();
            self.load_speech(cx);
        }
        self.aloud.panel.open = None;
        self.save_preferences(cx);
    }

    /// Asks what the chosen environment can speak with, again and again while it downloads a model.
    pub(super) fn load_speech(&mut self, cx: &mut Context<Self>) {
        let prefs = &self.settings.prefs.read_aloud;
        let provider = prefs.provider;
        match provider {
            Provider::Off => return,
            Provider::System => {
                self.aloud.panel.voices = player::voices();
                return;
            }
            _ => {}
        }
        self.aloud.panel.task = Some(cx.spawn(async move |this, cx| {
            loop {
                let asked = this.update(cx, |app, _| app.ask_catalog());
                let Ok(asked) = asked else { return };
                let answer = match asked {
                    Some(asked) => asked.recv().await.ok(),
                    None => None,
                };
                let again = this.update(cx, |app, cx| {
                    app.learn_catalog(answer);
                    cx.notify();
                    app.aloud.panel.moves()
                        && matches!(app.screen, Screen::SettingsPage(Page::Voice))
                });
                if !matches!(again, Ok(true)) {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        }));
    }

    fn ask_catalog(&self) -> Option<async_channel::Receiver<Answer>> {
        let prefs = &self.settings.prefs.read_aloud;
        let path = format!("/api/voice/synthesis/{}/models", prefs.provider.id());
        self.ask_speech(prefs.environment.as_deref(), json!({"path": path}))
    }

    fn learn_catalog(&mut self, answer: Option<Answer>) {
        let failed = self.local(
            "Could not load speech models. Check the environment connection and speech server setup.",
        );
        let panel = &mut self.aloud.panel;
        match answer {
            Some(Ok(catalog)) => {
                if panel.error == failed {
                    panel.error.clear();
                }
                panel.catalog = Some(catalog);
            }
            _ => {
                panel.catalog = None;
                panel.error = failed;
            }
        }
    }

    fn change_install(&mut self, action: &'static str, model: String, cx: &mut Context<Self>) {
        let base = self.settings.prefs.read_aloud.environment.clone();
        let request = json!({
            "path": format!("/api/voice/synthesis/local/models/{action}"),
            "body": {"modelId": model},
            "seconds": TRANSFER_SECONDS,
        });
        let Some(answer) = self.ask_speech(base.as_deref(), request) else {
            return;
        };
        let loads = action == "download";
        self.aloud.panel.error.clear();
        if loads {
            self.aloud.panel.installing = Some(model.clone());
        }
        cx.spawn(async move |this, cx| {
            let answer = answer.recv().await;
            let _ = this.update(cx, |app, cx| {
                if app.settings.prefs.read_aloud.environment != base {
                    return;
                }
                if loads && app.aloud.panel.installing.as_ref() == Some(&model) {
                    app.aloud.panel.installing = None;
                }
                let error = match answer {
                    Ok(Ok(_)) => None,
                    Ok(Err(failure)) if failure.message == "speech_busy" => Some(app.local(
                        "Only one model can be downloaded or changed at a time. Wait for the current one to finish, then try again.",
                    )),
                    Ok(Err(failure))
                        if loads
                            && failure.tag.as_deref() == Some("EnvironmentInternalError")
                            && !failure.message.is_empty() =>
                    {
                        Some(failure.message)
                    }
                    _ if loads => Some(app.local(
                        "Could not download the model. Check the environment’s connection and disk space.",
                    )),
                    _ => Some(app.local("Could not change the model. Try again.")),
                };
                if let Some(error) = error {
                    app.aloud.panel.error = error;
                }
                app.load_speech(cx);
                cx.notify();
            });
        })
        .detach();
        if loads {
            self.load_speech(cx);
        }
        cx.notify();
    }

    fn choose_cloud(
        &mut self,
        (provider, company): (Provider, &'static str),
        base: String,
        environment: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefs = &self.settings.prefs.read_aloud;
        self.aloud.panel.open = None;
        cx.notify();
        if prefs.provider == provider && prefs.environment.as_ref() == Some(&base) {
            return;
        }
        let label = provider.label();
        let title = self.local("Read replies aloud with {name}?");
        let message = self.local("Replies you play are sent to {company} through {environment}, which bills its API key. The key is shared with dictation.");
        let agreed = self.ask(
            &title.replace("{name}", label),
            &message
                .replace("{company}", company)
                .replace("{environment}", environment),
            &self.local("Use {provider}").replace("{provider}", label),
            window,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if agreed.await {
                let _ = this.update(cx, |app, cx| app.speak_with(provider, Some(base), cx));
            }
        })
        .detach();
    }

    fn speak_with(&mut self, provider: Provider, base: Option<String>, cx: &mut Context<Self>) {
        self.change_aloud(cx, |prefs| {
            prefs.provider = provider;
            prefs.environment = base;
            prefs.model.clear();
            prefs.voice.clear();
        });
    }

    fn field_row(
        &self,
        (field, id, title): (Field, &'static str, &str),
        detail: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let open = self.aloud.panel.open == Some(field);
        p.row(id, self.local(title), detail, None)
            .debug_selector(move || id.into())
            .aria_expanded(open)
            .when(field != Field::Provider, |d| {
                d.border_t_1().border_color(rgb(p.line))
            })
            .child(crate::icons::feed(
                if open {
                    "chevron.down"
                } else {
                    "chevron.right"
                },
                12.,
                p.muted,
            ))
            .on_click(cx.listener(move |app, _, _, cx| {
                let shown = &mut app.aloud.panel.open;
                *shown = (*shown != Some(field)).then_some(field);
                cx.notify();
            }))
    }

    fn speech_providers(&self, mut group: Div, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let prefs = &self.settings.prefs.read_aloud;
        for provider in [Provider::Off, Provider::System] {
            let id = format!("aloud-{}", provider.id());
            let chosen = prefs.provider == provider;
            group = group.child(
                p.choice(id, self.local(provider.label()), "", chosen, true)
                    .on_click(cx.listener(move |app, _, _, cx| app.speak_with(provider, None, cx))),
            );
        }
        for env in &self.environments {
            let here = prefs.environment.as_ref() == Some(&env.base);
            let (base, label) = (env.base.clone(), name(env));
            group = group.child(
                p.choice(
                    format!("aloud-local-{}", env.id),
                    self.local("Local model"),
                    &label,
                    here && prefs.provider == Provider::Local,
                    true,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.speak_with(Provider::Local, Some(base.clone()), cx);
                })),
            );
            for cloud in CLOUD {
                let (base, label) = (env.base.clone(), label.clone());
                let via = self.local("Cloud via {environment}");
                group = group.child(
                    p.choice(
                        format!("aloud-{}-{}", cloud.0.id(), env.id),
                        cloud.0.label(),
                        &via.replace("{environment}", &label),
                        here && prefs.provider == cloud.0,
                        true,
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.choose_cloud(cloud, base.clone(), &label, window, cx);
                    })),
                );
            }
        }
        group
    }

    /// The model or voice choices, as ids and names.
    fn choices(
        &self,
        mut group: Div,
        choices: Vec<(String, String)>,
        chosen: &str,
        pick: fn(&mut Aloud, String),
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        for (id, title) in choices {
            group = group.child(
                p.choice(format!("aloud-pick-{id}"), title, "", id == chosen, true)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let id = id.clone();
                        app.change_aloud(cx, |prefs| pick(prefs, id));
                    })),
            );
        }
        group
    }

    fn install_section(
        &self,
        id: &str,
        install: &Value,
        [title, footer, download, cancel, remove]: [String; 5],
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let state = install["state"].as_str()?;
        let p = self.settings.prefs.appearance.palette();
        let prefs = &self.settings.prefs.read_aloud;
        let env = self
            .environments
            .iter()
            .find(|env| Some(&env.base) == prefs.environment.as_ref())?;
        let may = env.access.settings_write;
        let size = install["size"].as_f64().unwrap_or(0.);
        let busy = self.aloud.panel.installing.as_deref() == Some(id);
        let (label, detail, action) = match state {
            "verifying" => (cancel, self.local("Verifying…"), "cancel"),
            _ if busy || state == "downloading" => {
                let done = install["downloaded"].as_f64().unwrap_or(0.) / size.max(1.);
                let percent = format!("{:.0}", done * 100.);
                let detail = self.local("{percent}% downloaded");
                (cancel, detail.replace("{percent}", &percent), "cancel")
            }
            "installed" => (remove, self.local("Installed"), "remove"),
            _ => {
                let size = format!("{:.0}", size / 1024. / 1024.);
                let detail = self.local("{size} MB").replace("{size}", &size);
                (download, detail, "download")
            }
        };
        let model = id.to_owned();
        let row = p
            .row(format!("aloud-{action}-{id}"), label, &detail, None)
            .when(action == "remove", |d| d.text_color(rgb(p.danger)))
            .map(|d| {
                if may {
                    d.on_click(cx.listener(move |app, _, _, cx| {
                        app.change_install(action, model.clone(), cx);
                    }))
                } else {
                    d.opacity(0.5)
                }
            });
        Some(
            p.section(title, p.group().child(row))
                .child(p.muted(footer).px(px(7.))),
        )
    }

    pub(super) fn read_aloud_panel(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let p = self.settings.prefs.appearance.palette();
        let prefs = &self.settings.prefs.read_aloud;
        let panel = &self.aloud.panel;
        let opens = |field| panel.open == Some(field);
        let env = self
            .environments
            .iter()
            .find(|env| Some(&env.base) == prefs.environment.as_ref());
        let place = env.map_or_else(|| self.local("Unavailable environment"), name);
        let detail = match prefs.provider {
            Provider::Off | Provider::System => self.local(prefs.provider.label()),
            Provider::Local => place,
            cloud => format!("{} · {place}", cloud.label()),
        };
        let provider = (Field::Provider, "aloud-provider", "Speech provider");
        let mut group = p.group().child(self.field_row(provider, &detail, cx));
        if opens(Field::Provider) {
            group = self.speech_providers(group, cx);
        }
        let footer = self.local("Hosted providers receive response text through your selected environment, use API billing, and share keys with dictation. A local model runs on that environment. Playback stops when you leave the thread.");
        let finish = |group| {
            p.section(self.local("Read aloud"), group)
                .child(p.muted(footer).px(px(7.)))
        };
        if prefs.provider == Provider::Off {
            return vec![finish(group)];
        }
        let (model_id, model) = panel.model(prefs);
        let offers = |key: &str| {
            let catalog = panel.catalog.as_ref();
            catalog.is_some_and(|catalog| {
                catalog[key] == true && catalog["models"].as_array().is_some_and(|m| !m.is_empty())
            })
        };
        let system = prefs.provider == Provider::System;
        if !system && offers("supportsModelSelection") {
            let named = model.and_then(|model| model["name"].as_str());
            let choose = self.local("Choose a model");
            let detail = named.unwrap_or(if model_id.is_empty() {
                &choose
            } else {
                model_id
            });
            group = group.child(self.field_row((Field::Model, "aloud-model", "Model"), detail, cx));
            if opens(Field::Model) {
                let models = panel.catalog.as_ref().and_then(|c| c["models"].as_array());
                let models = models.into_iter().flatten().filter_map(|model| {
                    let id = model["id"].as_str()?;
                    let name = model["name"].as_str().unwrap_or(id);
                    Some((id.to_owned(), name.to_owned()))
                });
                let pick = |prefs: &mut Aloud, id| {
                    prefs.model = id;
                    prefs.voice.clear();
                };
                group = self.choices(group, models.collect(), model_id, pick, cx);
            }
        }
        if system || offers("supportsVoiceSelection") {
            let voices = if system {
                spoken_in(&panel.voices, self.language(), &prefs.voice)
            } else {
                let voices = model.and_then(|model| model["voices"].as_array());
                let named = |id: &str| Some(model?["voiceNames"][id].as_str()?.to_owned());
                let voices = voices.into_iter().flatten().filter_map(Value::as_str);
                voices
                    .map(|id| (id.to_owned(), named(id).unwrap_or_else(|| id.to_owned())))
                    .collect()
            };
            let default = self.local("Default");
            let named = voices.iter().find(|(id, _)| *id == prefs.voice);
            let detail = match named {
                Some((_, name)) => name,
                None if prefs.voice.is_empty() => &default,
                None => &prefs.voice,
            };
            group = group.child(self.field_row((Field::Voice, "aloud-voice", "Voice"), detail, cx));
            if opens(Field::Voice) {
                let mut all = vec![(String::new(), default)];
                all.extend(voices);
                let pick = |prefs: &mut Aloud, id| prefs.voice = id;
                group = self.choices(group, all, &prefs.voice, pick, cx);
            }
        }
        let speed = speed_label(prefs.speed, self.language());
        group = group.child(self.field_row((Field::Speed, "aloud-speed", "Speed"), &speed, cx));
        if opens(Field::Speed) {
            for speed in SPEEDS {
                let label = speed_label(speed, self.language());
                let id = format!("aloud-speed-{speed}");
                group = group.child(
                    p.choice(id, label, "", speed == prefs.speed, true)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.change_aloud(cx, |prefs| prefs.speed = speed);
                        })),
                );
            }
        }
        let switch =
            |id: &str, title: &str, on: bool, change: fn(&mut Aloud), cx: &mut Context<Self>| {
                p.row(id, self.local(title), "", None)
                    .role(gpui::Role::Switch)
                    .aria_toggled(on.into())
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .child(controls::switch_track(on, p.accent))
                    .on_click(cx.listener(move |app, _, _, cx| app.change_aloud(cx, change)))
            };
        let flip = |prefs: &mut Aloud| prefs.background = !prefs.background;
        group = group.child(switch(
            "aloud-background",
            "Background playback",
            prefs.background,
            flip,
            cx,
        ));
        let flip = |prefs: &mut Aloud| prefs.skip_code = !prefs.skip_code;
        group = group.child(switch(
            "aloud-code",
            "Skip code blocks",
            prefs.skip_code,
            flip,
            cx,
        ));
        let preview = if self.previews() {
            self.local("Stop preview")
        } else {
            self.local("Play preview")
        };
        group = group.child(
            p.row("aloud-preview", preview, "", None)
                .border_t_1()
                .border_color(rgb(p.line))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_preview(cx))),
        );
        let mut sections = vec![finish(group)];
        if let Some(model) = model.filter(|_| prefs.provider == Provider::Local) {
            let name = model["name"].as_str().unwrap_or(model_id);
            let named = |text: &str| self.local(text).replace("{name}", name);
            sections.extend(self.install_section(
                model_id,
                &model["install"],
                [
                    self.local("Local model"),
                    self.local(
                        "Runs on the selected environment, so replies are read without leaving it.",
                    ),
                    named("Download {name}"),
                    named("Cancel {name} download"),
                    named("Remove {name}"),
                ],
                cx,
            ));
        }
        if let Some(catalog) = panel.catalog.as_ref().filter(|_| !system) {
            sections.extend(self.install_section(
                WORD_TIMING,
                &catalog["wordTimingModel"],
                [
                    self.local("Word timing"),
                    self.local("Follows each spoken word exactly and starts reading right at the word you pick. Without it, the highlight is estimated. The model is for non-commercial use only."),
                    self.local("Download the word timing model"),
                    self.local("Cancel word timing download"),
                    self.local("Delete the word timing model"),
                ],
                cx,
            ));
        }
        let told = panel.catalog.as_ref().and_then(|c| c["error"].as_str());
        let error = Some(panel.error.as_str()).filter(|error| !error.is_empty());
        if let Some(error) = error.or(told).filter(|error| !error.is_empty()) {
            let error = p.muted(error.to_owned()).text_color(rgb(p.danger));
            sections.push(error.px(px(7.)));
        }
        sections
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_voices_that_can_read_the_app_are_offered() {
        let voices = [
            "Anna (de-DE)",
            "Sam (en-US)",
            "Amélie (fr-CA)",
            "Yuna (ko-KR)",
        ]
        .map(|name| (name.to_lowercase(), name.to_owned()));
        let names = |lang, chosen| -> Vec<_> {
            let kept = spoken_in(&voices, lang, chosen);
            kept.into_iter().map(|(_, name)| name).collect()
        };
        assert_eq!(names("fr", ""), ["Sam (en-US)", "Amélie (fr-CA)"]);
        assert_eq!(names("en", "yuna (ko-kr)"), ["Sam (en-US)", "Yuna (ko-KR)"]);
    }
}
