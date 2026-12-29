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

fn comparable_root(path: &str) -> String {
    let path = path.trim();
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return path.chars().take(1).collect();
    }
    if trimmed.starts_with("\\\\") || trimmed.as_bytes().get(1) == Some(&b':') {
        trimmed.replace('/', "\\").to_lowercase()
    } else {
        trimmed.to_owned()
    }
}

impl Environment {
    pub(in crate::app) fn eligible_project(&self, id: &str) -> Option<&Project> {
        if self.status != Status::Connected || !self.access.read || !self.access.operate {
            return None;
        }
        let project = self
            .projects
            .iter()
            .find(|p| p.id == id && p.auto_selectable)?;
        let scratch = self.info.as_ref()?.scratch_workspace_root.as_deref();
        if scratch.is_some_and(|root| comparable_root(root) == comparable_root(&project.root)) {
            return None;
        }
        Some(project)
    }
}

impl App {
    fn focused_project(&self) -> Option<(&Environment, &Project)> {
        let owner = match &self.screen {
            Screen::Thread { owner, .. } | Screen::New { owner, .. } => *owner,
            _ => return None,
        };
        let env = self.scoped().find(|e| e.id == owner)?;
        let project = match &self.screen {
            Screen::Thread { id, .. } => &env.rows.iter().find(|r| r.id == *id)?.project_id,
            Screen::New { project, .. } => project,
            _ => return None,
        };
        Some((env, env.eligible_project(project)?))
    }

    pub(in crate::app) fn initial_project(&self) -> Option<(Owner, String)> {
        let prefs = &self.settings.prefs;
        if !prefs.use_last {
            return None;
        }
        if let Some((env, project)) = self.focused_project() {
            return Some((env.id, project.id.clone()));
        }
        if let (Some(owner), Some(project)) = (self.filter, self.project.as_ref()) {
            let env = self.scoped().find(|e| e.id == owner)?;
            let members = prefs.grouping.members(&env.projects, project);
            let id = if members.len() == 1 {
                project
            } else {
                // A grouped row alone doesn't identify a checkout.
                let (base, last) = prefs.last_project.as_ref()?;
                (env.base == *base && members.contains(last.as_str())).then_some(last)?
            };
            return Some((owner, env.eligible_project(id)?.id.clone()));
        }
        let (base, id) = prefs.last_project.as_ref()?;
        let env = self.scoped().find(|e| e.base == *base)?;
        Some((env.id, env.eligible_project(id)?.id.clone()))
    }

    pub(in crate::app) fn remember_focused_project(&mut self, cx: &mut Context<Self>) {
        let Some((env, project)) = self.focused_project() else {
            return;
        };
        if self
            .settings
            .prefs
            .last_project
            .as_ref()
            .is_some_and(|(base, id)| *base == env.base && *id == project.id)
        {
            return;
        }
        self.settings.prefs.last_project = Some((env.base.clone(), project.id.clone()));
        self.save_preferences(cx);
    }

    pub(in crate::app) fn language(&self) -> &str {
        match self.settings.prefs.language.as_str() {
            "" => crate::phone::language(),
            lang => lang,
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
    /// `label` is the plural English text, with `{count}` where the number goes.
    pub(in crate::app) fn local_count(&self, label: &str, count: i64) -> String {
        let lang = self.settings.prefs.language.as_str();
        let lang = if lang.is_empty() {
            crate::phone::language()
        } else {
            lang
        };
        plural(lang, plural_category(lang, count), label)
            .or_else(|| plural(lang, "other", label))
            .or_else(|| plural("en", plural_category("en", count), label))
            .unwrap_or(label)
            .replace("{count}", &count.to_string())
    }
    /// Like `local_count`, for an amount that may have a fraction.
    pub(in crate::app) fn local_amount(&self, label: &str, count: f64) -> String {
        if count.fract() == 0. {
            return self.local_count(label, count as i64);
        }
        let lang = self.settings.prefs.language.as_str();
        let lang = if lang.is_empty() {
            crate::phone::language()
        } else {
            lang
        };
        let category = match lang {
            "fr" | "pt-BR" => plural_category(lang, count as i64),
            _ => "other",
        };
        plural(lang, category, label)
            .or_else(|| plural("en", "other", label))
            .unwrap_or(label)
            .replace("{count}", &count.to_string())
    }
    pub(in crate::app) fn local_number(&self, number: u64) -> String {
        let lang = self.settings.prefs.language.as_str();
        let lang = if lang.is_empty() {
            crate::phone::language()
        } else {
            lang
        };
        grouped(number, lang)
    }
    fn pref(
        &self,
        row: Stateful<Div>,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Preferences) + 'static,
    ) -> Stateful<Div> {
        row.on_click(cx.listener(move |this, _, _, cx| {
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
        let p = self.settings.prefs.appearance.palette();
        panel()
            .child(p.section(
                "T3 Account",
                p.group().child(p.row(
                    "account-status",
                    "T3 Connect",
                    "Account sign-in is unavailable in this build.",
                    None,
                )),
            ))
            .child(
                disclosure_row(
                    "account-environments",
                    "Manage paired servers",
                    None,
                    None,
                    p.muted,
                )
                .on_click(cx.listener(|this, _, _, cx| this.settings_page(Page::Environments, cx))),
            )
    }
    fn general_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let prefs = &self.settings.prefs;
        let language = LANGUAGES
            .iter()
            .find(|(id, _)| *id == prefs.language)
            .map_or("System default", |(_, s)| *s);
        let mut choices = p.group();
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
                p.choice(
                    id,
                    self.local(title),
                    &self.local(detail),
                    prefs.grouping == mode,
                    mode != Grouping::Repository,
                ),
                cx,
                move |p| p.grouping = mode,
            ));
        }
        let working = p.switch_row(
            "working",
            self.local("Working section"),
            "",
            (Icon::Bolt, "bolt.circle"),
            prefs.working(),
        );
        let last = p.switch_row(
            "last-project",
            self.local("Use last project"),
            &self.local("Start new threads in the last project you used on this device."),
            (Icon::Compose, "square.and.pencil"),
            prefs.use_last,
        );
        let value = if prefs.language.is_empty() {
            self.local(language)
        } else {
            language.to_owned()
        };
        let language = disclosure_row(
            "settings-language",
            self.local("Language"),
            Some(Icon::Globe.settings("globe", p.text)),
            Some(p.muted(value)),
            p.muted,
        )
        .on_click(cx.listener(|this, _, _, cx| this.settings_page(Page::Language, cx)));
        let explanation=self.local("Fold working and monitoring threads into a Working section. They return to the top of the list when they need you. While this is on, active threads are ordered by time and cannot be moved.");
        let working = self.pref(working, cx, |p| p.working = Some(!p.working()));
        let last = self.pref(last, cx, |p| p.use_last = !p.use_last);
        panel()
            .child(p.group().child(language))
            .child(p.section(self.local("Project grouping"), choices))
            .child(p.section(self.local("Sidebar"), p.group().child(working)))
            .child(p.muted(explanation).px(px(7.)))
            .child(p.section(self.local("New threads"), p.group().child(last)))
    }
    fn language_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        p.group()
            .children(LANGUAGES.into_iter().enumerate().map(|(i, (id, title))| {
                let title = if id.is_empty() {
                    self.local(title)
                } else {
                    title.to_owned()
                };
                self.pref(
                    p.choice(
                        format!("language-{id}"),
                        title,
                        "",
                        self.settings.prefs.language == id,
                        i > 0,
                    ),
                    cx,
                    move |p| p.language = id.into(),
                )
            }))
    }
    fn chat_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let prefs = &self.settings.prefs;
        let queue = p.choice(
            "queue",
            self.local("Queue"),
            &self.local("Your message waits and runs after the current turn finishes."),
            prefs.queue,
            false,
        );
        let steer = p.choice(
            "steer",
            self.local("Steer"),
            &self.local(
                "Your message reaches the agent right away, changing what it is working on.",
            ),
            !prefs.queue,
            true,
        );
        let choices = p
            .group()
            .child(self.pref(queue, cx, |p| p.queue = true))
            .child(self.pref(steer, cx, |p| p.queue = false));
        let explanation = self.local("Long-press the send button to use the other option for a single message. With a hardware keyboard, hold Command while sending.");
        let haptics = p
            .row(
                "streaming-haptics",
                self.local("Streaming haptics"),
                &self.local("Vibrate while replies stream in."),
                None,
            )
            .role(gpui::Role::Switch)
            .aria_toggled(prefs.streaming_haptics.into())
            .child(controls::switch_track(prefs.streaming_haptics, p.accent));
        let feedback = p
            .group()
            .child(self.pref(haptics, cx, |p| p.streaming_haptics = !p.streaming_haptics));
        column()
            .gap(px(21.))
            .child(
                panel()
                    .child(p.section(self.local("While the agent is running"), choices))
                    .child(p.muted(explanation).px(px(7.))),
            )
            .child(p.section(self.local("Feedback"), feedback))
    }
    fn keyboard_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let prefs = &self.settings.prefs;
        panel()
            .child(
                p.section(
                    self.local("Return key"),
                    p.group()
                        .child(self.pref(
                            p.choice(
                                "return-send",
                                self.local("Send message"),
                                &self.local(
                                    "Return sends the message. Shift-Return inserts a new line.",
                                ),
                                !prefs.newline,
                                false,
                            ),
                            cx,
                            |p| p.newline = false,
                        ))
                        .child(self.pref(
                            p.choice(
                                "return-newline",
                                self.local("Insert new line"),
                                &self.local(
                                    "Return inserts a new line. Command-Return sends the message.",
                                ),
                                prefs.newline,
                                true,
                            ),
                            cx,
                            |p| p.newline = true,
                        )),
                ),
            )
            .child(p.muted("Applies to the composer when a hardware keyboard is connected."))
    }
    fn navigation_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let prefs = &self.settings.prefs;
        let eye = |hidden| {
            if hidden { Icon::Hidden } else { Icon::Eye }
                .render()
                .text_color(rgb(p.text))
                .size(px(22.))
                .into_any_element()
        };
        let status = |hidden| if hidden { "Hidden" } else { "Enabled" };
        panel()
                .child(p.muted("Choose which links appear in navigation. Settings always stays visible. Saved on this device."))
                .child(p.section("Navigation entries",p.group()
                .child(self.pref(p.row("toggle-projects",self.local("Projects"),status(prefs.hide_projects),None).child(eye(prefs.hide_projects)),cx,
                |p|p.hide_projects= !p.hide_projects))
                .child(self.pref(p.row("toggle-usage",self.local("Usage"),status(prefs.hide_usage),None).child(eye(prefs.hide_usage)),cx,
                |p|p.hide_usage= !p.hide_usage))))
                .child(p.row("reset-tabs",self.local("Reset tabs"),"",None).text_color(rgb(p.accent)).on_click(cx.listener(|this,_,_,cx|{
                        this.settings.prefs.hide_projects=false;this.settings.prefs.hide_usage=false;this.save_preferences(cx);
                    })))
                .child(p.muted("PRs and Issues are unavailable in this client."))
    }
    fn notifications_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let prefs = &self.settings.prefs;
        let alerts = p
            .switch_row(
                "device-notifications",
                self.local("Device Notifications"),
                "",
                (Icon::Bell, "bell.badge"),
                prefs.notifications,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_notifications(cx)));
        let live = p
            .switch_row(
                "live-activity",
                self.local("Live Activity Updates"),
                "Requires Live Activities support.",
                (Icon::Bolt, "bolt.circle"),
                false,
            )
            .opacity(0.55);
        let explanation=p.muted("Local alerts require notification permission and a connected app. They cannot wake a suspended app.");
        panel()
            .child(p.section(
                self.local("Agent activity"),
                p.group().child(alerts).child(live),
            ))
            .child(explanation)
            .when(self.settings.denied, |d| {
                d.child(p.muted("Allow notifications in iPhone Settings to enable alerts."))
            })
    }
    fn voice_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let prefs = &self.settings.prefs;
        let mut devices = p.group().child(self.pref(
            p.choice(
                "voice-local",
                self.local("This device"),
                &self.local("Audio stays on this device and is transcribed here."),
                prefs.transcribe_on.is_none(),
                false,
            ),
            cx,
            |p| p.transcribe_on = None,
        ));
        for env in &self.environments {
            let base = env.base.clone();
            devices = devices.child(
                p.choice(
                    format!("voice-{}", env.id),
                    name(env),
                    &base,
                    prefs.transcribe_on.as_ref() == Some(&base),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.prefs.transcribe_on = Some(base.clone());
                    this.save_preferences(cx);
                })),
            );
        }
        let mut order = p.group();
        for (i, label) in prefs.microphones.iter().enumerate() {
            let detail = match label.as_str() {
                "Other wired" => "Headsets and USB microphones not listed here.",
                "Other Bluetooth" => "Bluetooth headsets and cars not listed here.",
                "CarPlay" => "The car’s microphone.",
                _ => "The microphone on this device.",
            };
            let mut line = p.row(format!("mic-{i}"), label.clone(), detail, None);
            for (direction, delta) in [("Move up", -1), ("Move down", 1)] {
                if let Some(j) = i
                    .checked_add_signed(delta)
                    .filter(|j| *j < prefs.microphones.len())
                {
                    line = line.child(
                        div()
                            .id(format!("mic-{i}-{j}"))
                            .role(gpui::Role::Button)
                            .aria_label(format!("{} · {label}", self.local(direction)))
                            .size(px(44.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(crate::icons::reorder(j < i, p.text))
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
                .child(p.section(self.local("Transcribe on"),devices))
                .child(p.section(self.local("Preferred order"),order))
                .children(self.read_aloud_panel(cx))
                .child(p.muted("Scheduled task dictation uses this iPhone and the system microphone. Server transcription and microphone selection are unavailable in this build."))
    }
}

/// The CLDR plural category of a whole number.
fn plural_category(lang: &str, n: i64) -> &'static str {
    let few = matches!(n % 10, 2..=4) && !matches!(n % 100, 12..=14);
    match lang {
        "zh" | "ja" | "ko" => "other",
        "fr" | "pt-BR" if n == 0 || n == 1 => "one",
        "pl" if n == 1 => "one",
        "ru" if n % 10 == 1 && n % 100 != 11 => "one",
        "pl" | "ru" if few => "few",
        "pl" | "ru" => "many",
        _ if n == 1 => "one",
        _ => "other",
    }
}

include!(concat!(env!("OUT_DIR"), "/settings_labels.rs"));

/// Writes a whole number with the thousands apart, as `Intl.NumberFormat` does.
fn grouped(number: u64, lang: &str) -> String {
    let digits = number.to_string();
    let mark = match lang {
        "es" | "de" | "pt-BR" => ".",
        "fr" => "\u{202f}",
        "ru" | "pl" | "sv" => "\u{a0}",
        _ => ",",
    };
    if digits.len() == 4 && matches!(lang, "es" | "pl") {
        return digits;
    }
    let (first, rest) = digits.split_at((digits.len() - 1) % 3 + 1);
    let mut out = first.to_owned();
    for group in rest.as_bytes().chunks(3) {
        out.push_str(mark);
        out.extend(group.iter().map(|digit| char::from(*digit)));
    }
    out
}

#[cfg(test)]
mod project_tests {
    use super::*;

    #[test]
    fn draft_translation_preserves_reordered_slots_and_native_messages() {
        assert!(
            translation("ja", "What should we build in {project}?")
                .unwrap()
                .starts_with("{project}")
        );
        assert_eq!(translation("ja", "on {label}"), Some("{label} 上"));
        for lang in [
            "es", "zh", "pt-BR", "fr", "de", "ja", "ko", "pl", "ru", "sv",
        ] {
            for label in [
                "What should we build in {project}?",
                "From {branchName} (remote)",
                "Recording {time}",
                "Mention project file",
                "File exceeds the upload limit.",
            ] {
                assert!(translation(lang, label).is_some(), "{lang} {label}");
            }
        }
    }

    #[test]
    fn counted_labels_follow_each_language() {
        for (lang, count, expected) in [
            ("en", 1, "In {count} hour"),
            ("en", 3, "In {count} hours"),
            ("ja", 1, "{count} 時間後"),
        ] {
            let text = plural(lang, plural_category(lang, count), "In {count} hours");
            assert_eq!(text, Some(expected), "{lang} {count}");
        }
        for (count, category) in [
            (1, "one"),
            (3, "few"),
            (13, "many"),
            (21, "one"),
            (22, "few"),
        ] {
            assert_eq!(plural_category("ru", count), category);
            assert!(plural("ru", category, "In {count} minutes").is_some());
        }
        assert_eq!(plural_category("pl", 21), "many");
    }

    #[gpui::test]
    fn project_focus_tracks_eligible_checkouts_across_config_and_scope_changes(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, _rx) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| App::new(tx, window, cx));
        view.update(cx, |app, cx| {
            let mut shell = crate::shell_model::Shell::default();
            shell.apply(&json!({"kind":"snapshot","snapshot":{
                "projects":[
                    {"id":"a","title":"A","repositoryIdentity":{"canonicalKey":"shared"}},
                    {"id":"b","title":"B","repositoryIdentity":{"canonicalKey":"shared"}},
                    {"id":"s","title":"Scratch","workspaceRoot":"C:\\Temp\\scratch\\"},
                    {"id":"flag","title":"Scratch","isScratch":true},
                    {"id":"old","title":"Old","archivedAt":"2026-01-01"}
                ],
                "threads":[{"id":"t","title":"Thread","projectId":"b"}]
            }}));
            let config = || {
                Some(Box::new(crate::environment_settings::Info::decode(
                    &json!({"scratchWorkspaceRoot":"c:/temp/Scratch"}),
                )))
            };
            for id in [1, 2] {
                let mut env = Environment::new(id, format!("https://{id}.test"));
                env.status = Status::Connected;
                env.access.read = true;
                env.access.operate = true;
                env.projects = shell.projects();
                env.rows = shell.rows();
                env.info = (id == 2).then(config).flatten();
                app.environments.push(env);
            }
            app.settings.prefs.use_last = false;
            app.settings.prefs.grouping = Grouping::Separate;
            app.filter = Some(1);
            app.project = Some("a".into());
            app.open(1, "t".into(), "Thread".into(), cx);
            assert!(app.settings.prefs.last_project.is_none());
            app.apply(1, Update::Models(vec![], config()), cx);
            assert_eq!(app.initial_project(), None);
            app.settings.prefs.use_last = true;
            assert_eq!(app.initial_project(), Some((1, "b".into())));
            app.screen = Screen::List;
            assert_eq!(app.initial_project(), Some((1, "a".into())));
            app.settings.prefs.grouping = Grouping::Repository;
            assert_eq!(app.initial_project(), Some((1, "b".into())));
            app.project = None;
            app.filter = Some(2);
            assert_eq!(app.initial_project(), None);
            app.begin_thread(2, "a".into(), cx);
            for id in ["s", "flag", "old"] {
                app.begin_thread(2, id.into(), cx);
                assert_eq!(app.initial_project(), Some((2, "a".into())));
            }
            app.screen = Screen::List;
            app.environments[1].access.operate = false;
            assert_eq!(app.initial_project(), None);
            app.environments[1].access.operate = true;
            app.environments[1].status = Status::Connecting;
            assert_eq!(app.initial_project(), None);
        });
    }
}
