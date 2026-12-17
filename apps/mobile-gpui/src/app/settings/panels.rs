use super::*;

const LANGUAGES: [(&str, &str); 12] = [
    ("", "System default"),
    ("en", "English"),
    ("es", "Español"),
    ("zh", "中文（简体）"),
    ("pt-BR", "Português (Brasil)"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("pl", "Polski"),
    ("ru", "Русский"),
    ("sv", "Svenska"),
];

impl App {
    pub(in crate::app) fn initial_project(&self) -> Option<(Owner, String)> {
        if let (Some(owner), Some(project)) = (self.filter, self.project.as_ref()) {
            let env = self.scoped().find(|env| {
                env.id == owner
                    && env.access.read
                    && env.access.operate
                    && env.projects.iter().any(|p| p.id == *project)
            })?;
            return (self
                .settings
                .prefs
                .grouping
                .members(&env.projects, project)
                .len()
                == 1)
                .then(|| (owner, project.clone()));
        }
        if !self.settings.prefs.use_last {
            return None;
        }
        let (base, id) = self.settings.prefs.last_project.as_ref()?;
        self.scoped()
            .find(|e| {
                e.base == *base
                    && e.access.read
                    && e.access.operate
                    && e.projects.iter().any(|p| p.id == *id)
            })
            .map(|e| (e.id, id.clone()))
    }
    pub(in crate::app) fn remember_project(
        &mut self,
        owner: Owner,
        project: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(e) = self.environments.iter().find(|e| e.id == owner) {
            self.settings.prefs.last_project = Some((e.base.clone(), project));
            self.save_preferences(cx);
        }
    }
    pub(in crate::app) fn local(&self, label: &str) -> String {
        let lang = self.settings.prefs.language.as_str();
        let lang = if lang.is_empty() {
            crate::phone::language()
        } else {
            lang
        };
        translation(lang, label).unwrap_or(label).to_owned()
    }
    fn pref(
        &self,
        id: &'static str,
        title: &str,
        detail: &str,
        accessory: Div,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Preferences) + 'static,
    ) -> Stateful<Div> {
        row(id, self.local(title), &self.local(detail))
            .child(accessory)
            .on_click(cx.listener(move |this, _, _, cx| {
                change(&mut this.settings.prefs);
                this.save_preferences(cx);
            }))
    }
    pub(super) fn local_panel(&self, page: Page, cx: &mut Context<Self>) -> Div {
        match page {
            Page::Account => self.account_panel(cx),
            Page::General => self.general_panel(cx),
            Page::Language => self.language_panel(cx),
            Page::Chat => self.chat_panel(cx),
            Page::Keyboard => self.keyboard_panel(cx),
            Page::Navigation => self.navigation_panel(cx),
            Page::Notifications => self.notifications_panel(cx),
            Page::Voice => self.voice_panel(cx),
            _ => unreachable!(),
        }
    }

    fn account_panel(&self, cx: &mut Context<Self>) -> Div {
        panel()
            .child(section(
                "T3 Account",
                group().child(row(
                    "account-status",
                    "T3 Connect",
                    "Account sign-in is unavailable in this build.",
                )),
            ))
            .child(
                row("account-environments", "Manage paired servers", "")
                    .child(Icon::Next.render())
                    .on_click(
                        cx.listener(|this, _, _, cx| this.settings_page(Page::Environments, cx)),
                    ),
            )
    }
    fn general_panel(&self, cx: &mut Context<Self>) -> Div {
        let prefs = &self.settings.prefs;
        let language = LANGUAGES
            .iter()
            .find(|(id, _)| *id == prefs.language)
            .map_or("System default", |(_, s)| *s);
        let mut choices = group();
        for (id, title, detail, mode) in [
            (
                "group-repository",
                "Group by repository",
                "Matching repositories appear as one project.",
                Grouping::Repository,
            ),
            (
                "group-path",
                "Group by repository path",
                "Keep monorepo paths separate.",
                Grouping::Path,
            ),
            (
                "group-separate",
                "Keep separate",
                "Show every workspace as its own project.",
                Grouping::Separate,
            ),
        ] {
            choices = choices.child(self.pref(
                id,
                title,
                detail,
                check(prefs.grouping == mode),
                cx,
                move |p| p.grouping = mode,
            ));
        }
        panel()
                .child(group()
                .child(div().flex().items_center().pl_3()
                .child(Icon::Globe.render().size(px(20.)))
                .child(row("settings-language",self.local("Language"),"").flex_1()
                .child(muted(language))
                .child(Icon::Next.render().size(px(16.))).on_click(cx.listener(|this,_,_,cx|this.settings_page(Page::Language,cx))))))
                .child(section(self.local("Project grouping"),choices))
                .child(section(self.local("Sidebar"),group()
                .child(self.pref("working","Working section","",toggle(prefs.working()),cx,
                |p|p.working=Some(!p.working())))))
                .child(muted("Group active threads in a Working section. They return to the main list when they need you."))
                .child(section(self.local("New threads"),group()
                .child(self.pref("last-project","Use last project","Start new threads in the last project you used on this device.",toggle(prefs.use_last),cx,
                |p|p.use_last= !p.use_last))))
    }
    fn language_panel(&self, cx: &mut Context<Self>) -> Div {
        let prefs = &self.settings.prefs;
        panel()
                .child(group().children(LANGUAGES.into_iter().map(|(id,title)|{
                row(format!("language-{id}"),title,"")
                .child(check(prefs.language==id)).on_click(cx.listener(move|this,_,_,cx|{
                    this.settings.prefs.language=id.into();this.save_preferences(cx);
                }))
            })))
                .child(muted("Settings use the mobile translations where available. Other text stays in English."))
    }
    fn chat_panel(&self, cx: &mut Context<Self>) -> Div {
        let prefs = &self.settings.prefs;
        panel().child(section(
            self.local("While the agent is running"),
            group()
                .child(self.pref(
                    "queue",
                    "Queue",
                    "Your message waits and runs after the current turn finishes.",
                    check(prefs.queue),
                    cx,
                    |p| p.queue = true,
                ))
                .child(self.pref(
                    "steer",
                    "Steer",
                    "Your message reaches the agent right away, changing what it is working on.",
                    check(!prefs.queue),
                    cx,
                    |p| p.queue = false,
                )),
        ))
    }
    fn keyboard_panel(&self, cx: &mut Context<Self>) -> Div {
        let prefs = &self.settings.prefs;
        panel()
            .child(section(
                self.local("Return key"),
                group()
                    .child(self.pref(
                        "return-send",
                        "Send message",
                        "Return sends the message. Shift-Return inserts a new line.",
                        check(!prefs.newline),
                        cx,
                        |p| p.newline = false,
                    ))
                    .child(self.pref(
                        "return-newline",
                        "Insert new line",
                        "Return inserts a new line. Command-Return sends the message.",
                        check(prefs.newline),
                        cx,
                        |p| p.newline = true,
                    )),
            ))
            .child(muted(
                "Applies to the composer when a hardware keyboard is connected.",
            ))
    }
    fn navigation_panel(&self, cx: &mut Context<Self>) -> Div {
        let prefs = &self.settings.prefs;
        let eye = |hidden| {
            if hidden { Icon::Hidden } else { Icon::Eye }
                .render()
                .size(px(22.))
                .into_any_element()
        };
        let status = |hidden| if hidden { "Hidden" } else { "Enabled" };
        panel()
                .child(muted("Choose which links appear in navigation. Settings always stays visible. Saved on this device."))
                .child(section("Navigation entries",group()
                .child(self.pref("toggle-projects","Projects",status(prefs.hide_projects),div()
                .child(eye(prefs.hide_projects)),cx,
                |p|p.hide_projects= !p.hide_projects))
                .child(self.pref("toggle-usage","Usage",status(prefs.hide_usage),div()
                .child(eye(prefs.hide_usage)),cx,
                |p|p.hide_usage= !p.hide_usage))))
                .child(row("reset-tabs","Reset tabs","").text_color(rgb(BLUE)).on_click(cx.listener(|this,_,_,cx|{
                        this.settings.prefs.hide_projects=false;this.settings.prefs.hide_usage=false;this.save_preferences(cx);
                    })))
                .child(muted("PRs and Issues are unavailable in this client."))
    }
    fn notifications_panel(&self, cx: &mut Context<Self>) -> Div {
        let prefs = &self.settings.prefs;
        panel()
                .child(section("Agent activity",group()
                .child(row("device-notifications","Device Notifications","")
                .child(toggle(prefs.notifications))
                    .on_click(cx.listener(|this,_,_,cx|this.toggle_notifications(cx))))
                .child(row("live-activity","Live Activity Updates","Requires Live Activities support.")
                .child(Icon::Bolt.render())
                .child(toggle(false)).opacity(0.55))))
                .child(muted("Local alerts require notification permission and a connected app. They cannot wake a suspended app."))
                .when(self.settings.denied,|d|d
                .child(muted("Allow notifications in iPhone Settings to enable alerts.")))
    }
    fn voice_panel(&self, cx: &mut Context<Self>) -> Div {
        let prefs = &self.settings.prefs;
        let mut devices = group().child(self.pref(
            "voice-local",
            "This device",
            "Audio stays on this device and is transcribed here.",
            check(prefs.transcribe_on.is_none()),
            cx,
            |p| p.transcribe_on = None,
        ));
        for env in &self.environments {
            let base = env.base.clone();
            devices = devices.child(
                row(format!("voice-{}", env.id), name(env), &base)
                    .child(check(prefs.transcribe_on.as_ref() == Some(&base)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings.prefs.transcribe_on = Some(base.clone());
                        this.save_preferences(cx);
                    })),
            );
        }
        let mut order = group();
        for (i, label) in prefs.microphones.iter().enumerate() {
            let detail = match label.as_str() {
                "Other wired" => "Headsets and USB microphones not listed here.",
                "Other Bluetooth" => "Bluetooth headsets and cars not listed here.",
                "CarPlay" => "The car’s microphone.",
                _ => "The microphone on this device.",
            };
            let mut line = row(format!("mic-{i}"), label.clone(), detail);
            for (sign, delta) in [("↑", -1), ("↓", 1)] {
                if let Some(j) = i
                    .checked_add_signed(delta)
                    .filter(|j| *j < prefs.microphones.len())
                {
                    line = line.child(
                        div()
                            .id(format!("mic-{i}-{j}"))
                            .size(px(44.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(sign)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings.prefs.microphones.swap(i, j);
                                this.save_preferences(cx);
                            })),
                    );
                }
            }
            order = order.child(line);
        }
        panel()
                .child(section(self.local("Transcribe on"),devices))
                .child(section(self.local("Preferred order"),order))
                .child(muted("Scheduled task dictation uses this iPhone and the system microphone. Server transcription and microphone selection are unavailable in this build."))
    }
}

include!(concat!(env!("OUT_DIR"), "/settings_labels.rs"));
