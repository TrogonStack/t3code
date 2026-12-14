//! The Voice tab (`VoiceSettingsPanel.tsx`). Device settings persist in `client-settings.json`
//! (`settings_voice::VoiceSettings`); the shared dictionary and the cleanup model are server
//! settings written through `ScopedPanel::write`.

use super::super::components::{disclosure, row, row_with_preview, row_with_status_preview};
use super::super::devices_panel::widgets::{Variant, button, icon_button};
use super::super::secret_field::sm_field;
use super::*;
use crate::connection::{Action, Call};
use crate::permissions::ScopeRequirement;
use crate::settings_voice::{self as voice, Mic, ModelSort, PendingKind, Word};
use serde_json::{Value, json};
use std::time::Duration;

const MODEL_PROGRESS_POLL: Duration = Duration::from_secs(1);
const FILESYSTEM_READ: &str = "filesystem:read";

const SUCCESS: u32 = 0x10b981;
/// `runtimeModeConfig` icons, in `RUNTIME_MODES` order.
const PERMISSION_ICONS: [Icons; 4] = [
    Icons::Lock,
    Icons::PenLine,
    Icons::ShieldCheck,
    Icons::ShieldOff,
];
const UNAVAILABLE: &str = "Chosen environment (unavailable)";

impl ScopedPanel {
    pub(super) fn voice(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.prepare_voice_fields(window, cx);
        self.ensure_voice_models(cx);
        self.sync_voice_memory_poll(cx);
        vec![
            self.voice_input(window, cx),
            self.voice_transcription(window, cx),
            self.voice_dictionary(ctx, window, cx),
            self.voice_cleanup(ctx, window, cx),
        ]
    }

    pub(super) fn menu_labels(&self, pick: Pick, cx: &App) -> Vec<String> {
        match pick {
            Pick::Shortcut => voice::SHORTCUTS
                .iter()
                .map(|(_, label, hint)| format!("{label} ({hint})"))
                .collect(),
            Pick::Destination => self
                .destinations(cx)
                .into_iter()
                .map(|(_, label)| label)
                .collect(),
            Pick::Prompt => vec!["Built-in".to_owned(), "Custom".to_owned()],
            Pick::Acceleration => self
                .acceleration_options()
                .into_iter()
                .map(|(_, label)| label)
                .collect(),
            Pick::UnloadTimeout => voice::UNLOAD_TIMEOUTS
                .iter()
                .map(|(_, label)| (*label).to_owned())
                .collect(),
            Pick::SpeechSort => voice::MODEL_SORTS
                .iter()
                .map(|(_, label)| {
                    if *label == "Most accurate" && !self.voice_languages.is_empty() {
                        format!(
                            "Most accurate in {}",
                            voice::language_label(&self.voice_languages[0])
                        )
                    } else {
                        (*label).to_owned()
                    }
                })
                .collect(),
            _ if pick.is_browser() => Self::browser_labels(pick),
            _ => pick.labels().into_iter().map(str::to_owned).collect(),
        }
    }

    pub(super) fn menu_icons(&self, pick: Pick, cx: &App) -> Vec<Option<Icons>> {
        match pick {
            Pick::Destination => self
                .destinations(cx)
                .into_iter()
                .map(|(id, label)| match id {
                    None => Some(Icons::MicOff),
                    Some(_) if label == UNAVAILABLE => None,
                    Some(_) => Some(Icons::Monitor),
                })
                .collect(),
            Pick::Permissions => PERMISSION_ICONS.iter().copied().map(Some).collect(),
            _ => Vec::new(),
        }
    }

    pub(super) fn menu_headings(&self, pick: Pick, cx: &App) -> Vec<(usize, SharedString)> {
        match pick {
            Pick::Destination if self.destinations(cx).len() > 1 => {
                vec![(1, "On an environment".into())]
            }
            Pick::Viewport => vec![(2, "Standard".into())],
            _ => Vec::new(),
        }
    }

    pub(super) fn trigger_icon(&self, pick: Pick, selected: usize) -> Option<Icons> {
        match pick {
            Pick::Destination if self.grants.destination.is_some() => Some(Icons::Monitor),
            Pick::Destination => Some(Icons::MicOff),
            Pick::Permissions => PERMISSION_ICONS.get(selected).copied(),
            _ => None,
        }
    }

    /// The muted second line of a menu item (the permissions select's `runtimeModeConfig` text).
    pub(super) fn menu_descriptions(&self, pick: Pick, cx: &App) -> Vec<Option<SharedString>> {
        match pick {
            Pick::Permissions => {
                let denials = self.permission_denials(cx);
                crate::settings_threads::RUNTIME_MODES
                    .iter()
                    .enumerate()
                    .map(|(index, mode)| {
                        Some(
                            denials[index]
                                .clone()
                                .map(SharedString::from)
                                .unwrap_or_else(|| mode.description.into()),
                        )
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn trigger_label(
        &self,
        pick: Pick,
        selected: usize,
        labels: &[String],
        unset: &'static str,
    ) -> String {
        match pick {
            Pick::Shortcut => voice::SHORTCUTS[selected.min(2)].1.to_owned(),
            Pick::Acceleration if selected == Pick::UNSET => "Selected GPU".to_owned(),
            Pick::Viewport => self.browser.settings.viewport.label(),
            _ => labels
                .get(selected)
                .cloned()
                .unwrap_or_else(|| unset.to_owned()),
        }
    }

    /// Off, then each environment; a chosen environment that is gone stays as a last item.
    fn destinations(&self, cx: &App) -> Vec<(Option<String>, String)> {
        let environments = &self.scope.read(cx).data().environments;
        let mut out = vec![(None, "Off".to_owned())];
        out.extend(
            environments
                .iter()
                .map(|e| (Some(e.id.clone()), e.label.clone())),
        );
        if let Some(chosen) = &self.grants.destination
            && !environments.iter().any(|e| &e.id == chosen)
        {
            out.push((Some(chosen.clone()), UNAVAILABLE.to_owned()));
        }
        out
    }

    pub(super) fn pick_voice(
        &mut self,
        pick: Pick,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pick {
            Pick::Shortcut => {
                let mode = voice::SHORTCUTS[index.min(2)].0.to_owned();
                self.update_voice(|v| v.shortcut = mode, cx);
            }
            Pick::Destination => {
                if let Some((destination, _)) = self.destinations(cx).get(index).cloned()
                    && self.grants.destination != destination
                {
                    self.grants.destination = destination;
                    self.grants.save();
                    self.voice_languages.clear();
                    self.voice_downloaded_only = false;
                    self.voice_languages_open = false;
                    self.voice_sort = ModelSort::Recommended;
                    self.voice_search_clear = true;
                    self.voice_link_clear = true;
                    self.reset_voice_models();
                }
            }
            Pick::Acceleration => {
                if let Some((value, _)) = self.acceleration_options().get(index).cloned() {
                    self.voice_effect(
                        PendingKind::Acceleration,
                        json!({"kind": "acceleration", "acceleration": value}),
                        cx,
                    );
                }
            }
            Pick::UnloadTimeout => {
                if let Some((value, _)) = voice::UNLOAD_TIMEOUTS.get(index) {
                    self.voice_effect(
                        PendingKind::UnloadTimeout,
                        json!({"kind": "unload-timeout", "timeout": value}),
                        cx,
                    );
                }
            }
            Pick::SpeechSort => {
                self.voice_sort = ModelSort::from_index(index);
            }
            Pick::Prompt => {
                let custom = index == 1;
                self.update_voice(
                    |v| {
                        v.custom_prompt = custom;
                        if custom && v.instructions.trim().is_empty() {
                            v.instructions = voice::DEFAULT_PROMPT.to_owned();
                        }
                    },
                    cx,
                );
            }
            _ => {}
        }
        self.close_menu(window, cx);
    }

    fn update_voice(&mut self, change: impl FnOnce(&mut VoiceSettings), cx: &mut Context<Self>) {
        change(&mut self.voice);
        self.voice.save();
        cx.notify();
    }

    /// Puts the saved text into the unfocused fields, as the web's controlled inputs show it.
    pub(super) fn sync_voice(&self, window: &mut Window, cx: &mut Context<Self>) {
        let area = &self.instructions;
        let want = self.voice.instructions.clone();
        let focused = area.read(cx).focus_handle(cx).is_focused(window);
        if !focused && area.read(cx).value().as_ref() != want.as_str() {
            area.update(cx, |state, cx| state.set_value(want, window, cx));
        }
        let want = self.voice.correction_word.clone();
        let focused = self.correction.read(cx).focus_handle(cx).is_focused(window);
        if !focused && self.correction.read(cx).value().as_ref() != want.as_str() {
            self.correction
                .update(cx, |state, cx| state.set_value(want, window, cx));
        }
    }

    pub(super) fn change_instructions(&mut self, cx: &mut Context<Self>) {
        let text: String = self
            .instructions
            .read(cx)
            .value()
            .chars()
            .take(voice::INSTRUCTIONS_MAX)
            .collect();
        if self.voice.custom_prompt && text != self.voice.instructions {
            self.update_voice(|v| v.instructions = text, cx);
        }
    }

    pub(super) fn commit_correction(&mut self, cx: &mut Context<Self>) {
        let text: String = self
            .correction
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(voice::TERM_MAX)
            .collect();
        if text != self.voice.correction_word {
            self.update_voice(|v| v.correction_word = text, cx);
        }
    }

    fn words(&self, which: Dictionary, ctx: &Ctx) -> Vec<Word> {
        match which {
            Dictionary::Mine => self.voice.words.clone(),
            Dictionary::Shared => voice::words_of(&self.value(Field::SpeechWords, ctx)),
        }
    }

    fn dictionary_disabled(&self, which: Dictionary, ctx: &Ctx, cx: &App) -> bool {
        which == Dictionary::Shared
            && (!ctx.connected
                || self.gate(Field::SpeechWords, cx).is_some()
                || (ctx.in_project && ctx.members.is_empty()))
    }

    fn set_words(&mut self, which: Dictionary, words: Vec<Word>, cx: &mut Context<Self>) {
        match which {
            Dictionary::Mine => self.update_voice(|v| v.words = words, cx),
            Dictionary::Shared => self.write(
                vec![(Field::SpeechWords, Some(voice::encode_words(&words)))],
                cx,
            ),
        }
    }

    pub(super) fn add_words(
        &mut self,
        which: Dictionary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.ctx(cx);
        let editor = &self.editors[which.index()];
        let draft = editor.draft.read(cx).value().to_string();
        let mut words = self.words(which, &ctx);
        let terms = voice::parse_terms(&draft, &words);
        if !voice::can_add(
            &terms,
            words.len(),
            self.dictionary_disabled(which, &ctx, cx),
        ) {
            return;
        }
        words.extend(terms.into_iter().map(|term| Word {
            term,
            aliases: Vec::new(),
        }));
        self.set_words(which, words, cx);
        self.editors[which.index()]
            .draft
            .update(cx, |state, cx| state.set_value("", window, cx));
    }

    pub(super) fn add_alias(
        &mut self,
        which: Dictionary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ctx = self.ctx(cx);
        let editor = &self.editors[which.index()];
        let Some(index) = editor.alias_for else {
            return;
        };
        let draft = editor.alias.read(cx).value().to_string();
        let Some(next) = voice::add_alias(&self.words(which, &ctx), index, &draft) else {
            return;
        };
        self.editors[which.index()].alias_for = None;
        self.set_words(which, next, cx);
        self.editors[which.index()]
            .alias
            .update(cx, |state, cx| state.set_value("", window, cx));
    }

    pub(super) fn cancel_alias(&mut self, which: Dictionary, cx: &mut Context<Self>) {
        if self.editors[which.index()].alias_for.take().is_some() {
            cx.notify();
        }
    }

    fn begin_alias(
        &mut self,
        which: Dictionary,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = &mut self.editors[which.index()];
        editor.alias_for = Some(index);
        let input = editor.alias.clone();
        input.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn voice_input(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let refresh = {
            let view = view.clone();
            icon_button("settings-refresh-microphones", Variant::Outline, true, cx)
                .tooltip(tooltip("Refresh microphones"))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.voice = VoiceSettings::load();
                        cx.notify();
                    })
                })
                .child(glyph(Icons::RefreshCw, 16., theme.muted_foreground))
                .into_any_element()
        };
        let order = self.voice.order();
        let count = order.len();
        let mut list = v_flex()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border.opacity(0.6));
        for (index, mic) in order.iter().enumerate() {
            let key = mic.key();
            let name = mic.name();
            let forget = (*mic != Mic::Default).then(|| {
                let (view, key) = (view.clone(), key.clone());
                icon_button(
                    ("settings-forget-microphone", index),
                    Variant::GhostMuted,
                    true,
                    cx,
                )
                .tooltip(tooltip(format!("Forget {name}")))
                .on_click(move |_, _, cx| {
                    let key = key.clone();
                    view.update(cx, |this, cx| {
                        let next = voice::forget_microphone(&this.voice.order(), &key);
                        this.update_voice(|v| v.microphones = next, cx)
                    })
                })
                .child(Icon::new(Icons::X).size(px(14.)))
            });
            let step =
                |id: &'static str, steps: isize, icon: Icons, enabled: bool, label: String| {
                    let (view, key) = (view.clone(), key.clone());
                    icon_button((id, index), Variant::GhostMuted, enabled, cx)
                        .size(px(24.))
                        .tooltip(tooltip(label))
                        .when(enabled, |button| {
                            button.on_click(move |_, _, cx| {
                                let key = key.clone();
                                view.update(cx, |this, cx| {
                                    let next =
                                        voice::move_microphone(&this.voice.order(), &key, steps);
                                    this.update_voice(|v| v.microphones = next, cx)
                                })
                            })
                        })
                        .child(Icon::new(icon).size(px(14.)))
                };
            list = list.child(
                h_flex()
                    .id(("settings-microphone", index))
                    .items_center()
                    .gap_2()
                    .py(px(6.))
                    .pl_3()
                    .pr(px(6.))
                    .when(index > 0, |item| {
                        item.border_t_1().border_color(theme.border.opacity(0.6))
                    })
                    .child(
                        div()
                            .w(px(16.))
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child((index + 1).to_string()),
                    )
                    .child(div().flex_1().min_w_0().text_sm().child(name.clone()))
                    .when(index == 0, |item| {
                        item.child(
                            div()
                                .rounded(px(4.))
                                .bg(gpui::rgb(SUCCESS).opacity(0.12))
                                .px_1()
                                .text_size(px(11.))
                                .text_color(gpui::rgb(if theme.dark { 0x34d399 } else { 0x047857 }))
                                .child("In use"),
                        )
                    })
                    .child(
                        div()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(theme.muted_foreground.opacity(0.7))
                            .child(Icon::new(Icons::GripVertical).size(px(14.))),
                    )
                    .child(
                        h_flex()
                            .gap(px(2.))
                            .child(step(
                                "settings-move-microphone-up",
                                -1,
                                Icons::ArrowUp,
                                index > 0,
                                format!("Move {name} up"),
                            ))
                            .child(step(
                                "settings-move-microphone-down",
                                1,
                                Icons::ArrowDown,
                                index + 1 < count,
                                format!("Move {name} down"),
                            ))
                            .child(match forget {
                                Some(forget) => forget.into_any_element(),
                                None => div().size(px(24.)).into_any_element(),
                            }),
                    ),
            );
        }
        let microphone = row_with_preview(
            "Microphone",
            "Voice input uses the first connected microphone in this list.",
            None,
            refresh,
            div().mt_3().pb_2().child(list).into_any_element(),
            self.wide,
            cx,
        );
        let test = row(
            "Test microphone",
            "Record ten seconds and play it back. The audio stays on this device.",
            None,
            button_disabled("settings-test-microphone", "Record", cx),
            self.wide,
            cx,
        );
        let selected = voice::shortcut_index(&self.voice.shortcut);
        let hint = voice::SHORTCUTS[selected].2;
        let shortcut = row(
            "Dictation shortcut",
            format!("{hint}."),
            None,
            self.select(Pick::Shortcut, selected, 192., None, cx),
            self.wide,
            cx,
        );
        let _ = window;
        section(
            "Input",
            group(
                vec![
                    microphone.into_any_element(),
                    test.into_any_element(),
                    shortcut.into_any_element(),
                ],
                cx,
            ),
        )
        .into_any_element()
    }

    fn voice_transcription(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let destinations = self.destinations(cx);
        let selected = destinations
            .iter()
            .position(|(id, _)| *id == self.grants.destination)
            .unwrap_or(0);
        let destination = row(
            "Transcribe with",
            "Where your speech is turned into text.",
            None,
            self.select(Pick::Destination, selected, 224., None, cx),
            self.wide,
            cx,
        );
        let silence = self.voice.silence_filtering;
        let silence_view = view.clone();
        let silence_row = row(
            "Silence filtering",
            "Skip silence and background noise before transcribing.",
            None,
            switch(
                "settings-speech-silence-filtering",
                silence,
                Rc::new(move |_, cx| {
                    silence_view.update(cx, |this, cx| {
                        this.update_voice(|v| v.silence_filtering = !silence, cx)
                    })
                }),
                window,
                cx,
            ),
            self.wide,
            cx,
        );
        let fillers = self.voice.remove_fillers;
        let filler_row = row(
            "Remove filler words",
            "Drop \u{201c}um\u{201d} and \u{201c}uh\u{201d} from transcripts.",
            None,
            switch(
                "settings-remove-filler-words",
                fillers,
                Rc::new(move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.update_voice(|v| v.remove_fillers = !fillers, cx)
                    })
                }),
                window,
                cx,
            ),
            self.wide,
            cx,
        );
        let mut rows = vec![
            destination.into_any_element(),
            silence_row.into_any_element(),
            filler_row.into_any_element(),
        ];
        if let Some(models) = self.voice_models_row(window, cx) {
            rows.push(models);
        }
        if let Some(advanced) = self.voice_advanced(window, cx) {
            rows.push(advanced);
        }
        section("Transcription", group(rows, cx)).into_any_element()
    }

    fn voice_dictionary(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mine = row_with_preview(
            "Your dictionary",
            "Names and terms to spell your way, saved on this device.",
            None,
            div().into_any_element(),
            self.dictionary(Dictionary::Mine, ctx, window, cx),
            self.wide,
            cx,
        );
        let (title, description) = if ctx.in_project {
            (
                "Project dictionary",
                format!("Used by everyone who dictates in {}.", ctx.label),
            )
        } else {
            (
                "Shared dictionary",
                "Used by everyone who dictates on this environment.".to_owned(),
            )
        };
        let shared_editor = self.dictionary(Dictionary::Shared, ctx, window, cx);
        let shared = self.setting(
            ids!("speech-project-dictionary"),
            title,
            description,
            Field::SpeechWords,
            None,
            div().into_any_element(),
            Some(shared_editor),
            ctx,
            window,
            cx,
        );
        section(
            "Dictionary",
            group(vec![mine.into_any_element(), shared], cx),
        )
        .into_any_element()
    }

    /// `DictionaryEditor`: an add field, then each word as a chip with its aliases.
    fn dictionary(
        &mut self,
        which: Dictionary,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let disabled = self.dictionary_disabled(which, ctx, cx);
        let words = self.words(which, ctx);
        let editor = &self.editors[which.index()];
        let draft = editor.draft.read(cx).value().to_string();
        let can_add = voice::can_add(&voice::parse_terms(&draft, &words), words.len(), disabled);
        let (add_id, alias_id, remove_id, open_id) = match which {
            Dictionary::Mine => (
                "settings-dictionary-add",
                "settings-dictionary-alias",
                "settings-dictionary-remove",
                "settings-dictionary-alias-open",
            ),
            Dictionary::Shared => (
                "settings-shared-dictionary-add",
                "settings-shared-dictionary-alias",
                "settings-shared-dictionary-remove",
                "settings-shared-dictionary-alias-open",
            ),
        };
        let input = sm_field(&editor.draft, false, false, disabled, window, cx);
        let add_view = view.clone();
        let add = button(add_id, Variant::Outline, can_add, cx)
            .h(px(32.))
            .px(px(11.))
            .gap_2()
            .when(can_add, |button| {
                button.on_click(move |_, window, cx| {
                    add_view.update(cx, |this, cx| this.add_words(which, window, cx))
                })
            })
            .child(glyph(Icons::Plus, 16., theme.muted_foreground).mx(px(-2.)))
            .child("Add");
        let alias_for = editor.alias_for;
        let mut chips = h_flex().flex_wrap().gap_1p5();
        for (index, word) in words.iter().enumerate() {
            let full = word.aliases.len() >= voice::ALIASES_MAX;
            let remove_view = view.clone();
            let open_view = view.clone();
            let mut chip = h_flex()
                .items_center()
                .gap_1()
                .py(px(2.))
                .pl_2()
                .pr(px(2.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme.border.opacity(0.6))
                .bg(theme.muted.opacity(0.3))
                .text_xs()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(word.term.clone()),
                );
            if !word.aliases.is_empty() {
                chip = chip.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("\u{2190} {}", word.aliases.join(", "))),
                );
            }
            chip = if alias_for == Some(index) {
                chip.child(div().w(px(128.)).child(sm_field(
                    &self.editors[which.index()].alias,
                    false,
                    false,
                    false,
                    window,
                    cx,
                )))
            } else {
                chip.child(
                    button(
                        (open_id, index),
                        Variant::GhostMuted,
                        !full && !disabled,
                        cx,
                    )
                    .h(px(24.))
                    .px(px(7.))
                    .gap_1()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .ml_auto()
                    .when(!full && !disabled, |button| {
                        button.on_click(move |_, window, cx| {
                            open_view
                                .update(cx, |this, cx| this.begin_alias(which, index, window, cx))
                        })
                    })
                    .child("Alias"),
                )
            };
            let _ = alias_id;
            chips = chips.child(
                chip.child(
                    icon_button((remove_id, index), Variant::GhostMuted, !disabled, cx)
                        .size(px(24.))
                        .tooltip(tooltip(format!("Remove {}", word.term)))
                        .when(!disabled, |button| {
                            button.on_click(move |_, _, cx| {
                                remove_view.update(cx, |this, cx| {
                                    let ctx = this.ctx(cx);
                                    let mut words = this.words(which, &ctx);
                                    if index < words.len() {
                                        words.remove(index);
                                        this.set_words(which, words, cx);
                                    }
                                })
                            })
                        })
                        .child(Icon::new(Icons::X).size(px(14.))),
                ),
            );
        }
        v_flex()
            .mt_3()
            .pb_2()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(input))
                    .child(add),
            )
            .when(!words.is_empty(), |editor| editor.child(chips))
            .into_any_element()
    }

    fn voice_cleanup(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let enabled = self.grants.cleanup;
        let mut rows = vec![
            row(
                "Clean up transcripts",
                "Off by default. Sends the transcript and nearby draft text, never audio, to the cleanup model.",
                None,
                switch(
                    "settings-clean-up-transcripts",
                    enabled,
                    Rc::new(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.grants.cleanup = !enabled;
                            this.grants.save();
                            cx.notify();
                        })
                    }),
                    window,
                    cx,
                ),
                self.wide,
                cx,
            )
            .into_any_element(),
        ];
        if enabled {
            let custom = self.voice.custom_prompt;
            let description = if custom {
                "Your own instructions for cleanup."
            } else {
                "Fix punctuation, numbers, lists, and spoken corrections."
            };
            let select = self.select(Pick::Prompt, usize::from(custom), 128., None, cx);
            rows.push(if custom {
                row_with_preview(
                    "Instructions",
                    description,
                    None,
                    select,
                    self.instructions_area(window, cx),
                    self.wide,
                    cx,
                )
                .into_any_element()
            } else {
                row("Instructions", description, None, select, self.wide, cx).into_any_element()
            });
            rows.push(self.cleanup_model(ctx, window, cx));
            rows.push(
                row(
                    "Correction cue",
                    "The phrase you say to fix a mistake, like \u{201c}scratch that\u{201d}.",
                    None,
                    div()
                        .w(px(160.))
                        .child(sm_field(&self.correction, false, false, false, window, cx))
                        .into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );
        }
        section("Cleanup", group(rows, cx)).into_any_element()
    }

    fn instructions_area(&self, window: &Window, cx: &App) -> AnyElement {
        let theme = Tokens::of(cx);
        let focused = self
            .instructions
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx);
        let background = if theme.dark {
            theme.input.opacity(0.32)
        } else {
            theme.background
        };
        div()
            .mt_3()
            .pb_2()
            .child(
                div()
                    .w_full()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if focused { theme.ring } else { theme.input })
                    .bg(background)
                    .text_size(px(14.))
                    .child(
                        Textarea::new(&self.instructions)
                            .appearance(false)
                            .bordered(false)
                            .aria_label("Custom cleanup instructions"),
                    ),
            )
            .into_any_element()
    }

    /// `CleanupModelRow`: the web's picker is not ported, so the switch and the model's name.
    fn cleanup_model(
        &mut self,
        ctx: &Ctx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let field = Field::SpeechCleanupModel;
        const DESCRIPTION: &str = "Model for transcript cleanup, such as a cheaper or faster one. When disabled, use the text generation model configured for this environment.";
        let control = if !ctx.connected {
            Self::label_control("Connect an environment first.", cx)
        } else {
            let selection = self.value(field, ctx);
            let dedicated = !selection.is_null();
            let on = self
                .config
                .text_generation(&ctx.members, ctx.in_project)
                .unwrap_or(Value::Null);
            let switch = self.toggle(
                "settings-use-a-separate-cleanup-model",
                field,
                dedicated,
                on.clone(),
                Value::Null,
                window,
                cx,
            );
            let name = if dedicated {
                sc::model_label(&selection)
            } else if on.is_null() {
                Some("No text generation providers available.".to_owned())
            } else {
                None
            };
            h_flex()
                .gap_3()
                .items_center()
                .children(name.map(|name| Self::label_control(name, cx)))
                .child(switch)
                .into_any_element()
        };
        self.setting(
            ids!("speech-post-processing-model"),
            "Cleanup model",
            DESCRIPTION,
            field,
            None,
            control,
            None,
            ctx,
            window,
            cx,
        )
    }

    fn voice_sender(&self, environment: &str) -> Option<crate::connection::ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn voice_connected(&self, environment: &str, cx: &App) -> bool {
        self.voice_sender(environment).is_some()
            && self
                .scope
                .read(cx)
                .data()
                .environments
                .iter()
                .any(|entry| entry.id == environment && entry.connected)
    }

    fn voice_grants(&self, environment: &str, requirement: ScopeRequirement, cx: &App) -> bool {
        self.scope
            .read(cx)
            .data()
            .environments
            .iter()
            .any(|env| env.id == environment && env.connected && env.permission.grants(requirement))
    }

    fn voice_can_manage(&self, cx: &App) -> bool {
        self.grants
            .destination
            .as_deref()
            .is_some_and(|environment| {
                self.voice_grants(environment, ScopeRequirement::OrchestrationOperate, cx)
                    && self.voice_grants(environment, ScopeRequirement::SettingsWrite, cx)
            })
    }

    fn voice_can_read_files(&self, cx: &App) -> bool {
        self.grants
            .destination
            .as_deref()
            .is_some_and(|environment| {
                self.scope.read(cx).data().environments.iter().any(|env| {
                    env.id == environment
                        && env.connected
                        && env.permission.grants_named(FILESYSTEM_READ)
                })
            })
    }

    fn voice_linking_supported(&self) -> bool {
        self.voice_catalog
            .status
            .as_ref()
            .is_some_and(|status| status.supports_model_linking)
    }

    fn voice_can_link(&self, cx: &App) -> bool {
        voice::can_link_existing_model(
            self.voice_can_manage(cx),
            self.voice_can_read_files(cx),
            self.voice_linking_supported(),
        )
    }

    fn voice_controls_locked(&self) -> bool {
        self.voice_busy
            || self.voice_download.is_some()
            || self
                .voice_catalog
                .models
                .iter()
                .any(|model| model.state == "downloading" || model.state == "verifying")
    }

    fn ensure_voice_models(&mut self, cx: &App) {
        let Some(environment) = self.grants.destination.clone() else {
            return;
        };
        if !self.voice_connected(&environment, cx)
            || !self.voice_grants(&environment, ScopeRequirement::OrchestrationOperate, cx)
        {
            self.reset_voice_models();
            return;
        }
        if self.voice_catalog.environment.as_deref() == Some(environment.as_str())
            || self.voice_loading.as_deref() == Some(environment.as_str())
        {
            return;
        }
        self.reset_voice_models();
        self.voice_loading = Some(environment.clone());
        let status = self.send_voice(&environment, PendingKind::Status, json!({"kind": "status"}));
        let models = self.send_voice(&environment, PendingKind::Models, json!({"kind": "models"}));
        if !status || !models {
            self.voice_loading = None;
            self.voice_catalog.environment = Some(environment);
            self.voice_catalog.error =
                Some("The environment's connection is unavailable.".to_owned());
        }
    }

    pub(super) fn reset_voice_models(&mut self) {
        self.voice_catalog = voice::Catalog::default();
        self.voice_pending.clear();
        self.voice_loading = None;
        self.voice_notice = None;
        self.voice_busy = false;
        self.voice_download = None;
        self.voice_memory_poll = None;
        self.voice_memory_unavailable = false;
        self.stop_model_progress();
    }

    pub(in crate::ui::settings) fn set_voice_active(&mut self, active: bool) {
        self.voice_active = active;
        if !active {
            self.stop_voice_memory_poll();
            self.stop_model_progress();
        }
    }

    fn stop_voice_memory_poll(&mut self) {
        self.voice_memory_poll = None;
        self.voice_pending
            .retain(|_, pending| pending.kind != PendingKind::MemoryStatus);
    }

    fn sync_voice_memory_poll(&mut self, cx: &mut Context<Self>) {
        let has_memory_status = self
            .voice_catalog
            .status
            .as_ref()
            .is_some_and(|status| status.supported && status.load_state.is_some());
        if !self.voice_active || !self.advanced_open || !has_memory_status {
            self.stop_voice_memory_poll();
        } else if self.voice_memory_poll.is_none() {
            self.voice_memory_poll = Some(cx.spawn(async move |panel, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if panel
                        .update(cx, |this, cx| this.poll_voice_memory(cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
    }

    fn poll_voice_memory(&mut self, cx: &mut Context<Self>) {
        let Some(environment) = self.grants.destination.clone() else {
            return;
        };
        if !self.voice_active
            || !self.advanced_open
            || !self.voice_connected(&environment, cx)
            || !self.voice_grants(&environment, ScopeRequirement::OrchestrationOperate, cx)
            || self.voice_controls_locked()
            || self.voice_pending.values().any(|pending| {
                matches!(
                    pending.kind,
                    PendingKind::Status | PendingKind::MemoryStatus
                )
            })
        {
            return;
        }
        if !self.send_voice(
            &environment,
            PendingKind::MemoryStatus,
            json!({"kind": "status"}),
        ) {
            self.voice_memory_unavailable = true;
            cx.notify();
        }
    }

    fn prepare_voice_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.voice_search_clear {
            self.voice_search_clear = false;
            self.voice_search
                .update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        if self.voice_link_clear {
            self.voice_link_clear = false;
            self.voice_link_path
                .update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
    }

    pub(super) fn submit_voice_link(&mut self, cx: &mut Context<Self>) {
        if !self.voice_can_link(cx) || self.voice_controls_locked() {
            return;
        }
        let raw = self.voice_link_path.read(cx).value().to_string();
        let Ok(path) = voice::environment_link_path(&raw) else {
            return;
        };
        self.voice_effect(PendingKind::Link, json!({"kind": "link", "path": path}), cx);
    }

    fn send_voice(&mut self, environment: &str, kind: PendingKind, payload: Value) -> bool {
        let Some(sender) = self.voice_sender(environment) else {
            return false;
        };
        let token = self.next_token;
        self.next_token += 1;
        if sender
            .try_send(Action::Call {
                token,
                call: Call::VoiceEffect,
                payload,
            })
            .is_err()
        {
            return false;
        }
        self.voice_pending.insert(
            token,
            voice::Pending {
                environment: environment.to_owned(),
                kind,
            },
        );
        true
    }

    fn voice_effect(&mut self, kind: PendingKind, payload: Value, cx: &mut Context<Self>) {
        if kind == PendingKind::Link {
            if !self.voice_can_link(cx) {
                return;
            }
        } else if !self.voice_can_manage(cx) {
            return;
        }
        // Cancel stays available while a download is reported; every other effect waits.
        if kind == PendingKind::Cancel {
            if self.voice_busy {
                return;
            }
        } else if self.voice_controls_locked() {
            return;
        }
        let Some(environment) = self.grants.destination.clone() else {
            return;
        };
        self.voice_pending
            .retain(|_, pending| pending.kind != PendingKind::MemoryStatus);
        if kind == PendingKind::Download {
            self.voice_download = payload
                .get("modelId")
                .and_then(Value::as_str)
                .map(str::to_owned);
        } else if !matches!(kind, PendingKind::Cancel) {
            self.voice_busy = true;
        }
        if !self.send_voice(&environment, kind, payload) {
            self.voice_busy = false;
            self.voice_download = None;
            self.voice_notice = Some("The environment's connection is unavailable.".to_owned());
        } else if kind == PendingKind::Download {
            self.kick_model_progress(cx);
        }
        cx.notify();
    }

    fn voice_download_active(&self) -> bool {
        self.voice_download.is_some()
            || self
                .voice_catalog
                .models
                .iter()
                .any(|model| model.state == "downloading" || model.state == "verifying")
    }

    fn stop_model_progress(&mut self) {
        self.voice_progress_generation = self.voice_progress_generation.wrapping_add(1);
        self.voice_progress_wait = false;
        self.voice_pending
            .retain(|_, pending| pending.kind != PendingKind::ModelsProgress);
    }

    fn request_model_progress(&mut self, cx: &App) -> bool {
        if !self.voice_active
            || self
                .voice_pending
                .values()
                .any(|pending| pending.kind == PendingKind::ModelsProgress)
        {
            return false;
        }
        let Some(environment) = self.grants.destination.clone() else {
            return false;
        };
        if !self.voice_connected(&environment, cx)
            || !self.voice_grants(&environment, ScopeRequirement::OrchestrationOperate, cx)
        {
            return false;
        }
        self.send_voice(
            &environment,
            PendingKind::ModelsProgress,
            json!({"kind": "models-progress"}),
        )
    }

    /// Asks for byte counts immediately. Later refreshes wait, so an open download does not spin.
    fn kick_model_progress(&mut self, cx: &mut Context<Self>) {
        if self.voice_download_active() {
            let _ = self.request_model_progress(cx);
        }
    }

    fn schedule_model_progress(&mut self, cx: &mut Context<Self>) {
        if !self.voice_active || !self.voice_download_active() || self.voice_progress_wait {
            return;
        }
        if self
            .voice_pending
            .values()
            .any(|pending| pending.kind == PendingKind::ModelsProgress)
        {
            return;
        }
        self.voice_progress_wait = true;
        self.voice_progress_generation = self.voice_progress_generation.wrapping_add(1);
        let generation = self.voice_progress_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MODEL_PROGRESS_POLL).await;
            let _ = this.update(cx, |this, cx| {
                if this.voice_progress_generation != generation {
                    return;
                }
                this.voice_progress_wait = false;
                if !this.voice_download_active() {
                    return;
                }
                let _ = this.request_model_progress(cx);
            });
        })
        .detach();
    }

    pub(super) fn settle_voice(
        &mut self,
        token: u64,
        event: &crate::status::CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pending) = self.voice_pending.remove(&token) else {
            return false;
        };
        if self.grants.destination.as_deref() != Some(pending.environment.as_str()) {
            cx.notify();
            return true;
        }
        if !self.voice_grants(
            &pending.environment,
            ScopeRequirement::OrchestrationOperate,
            cx,
        ) {
            self.reset_voice_models();
            cx.notify();
            return true;
        }
        match event {
            crate::status::CallEvent::Failed(message) => self.voice_failed(&pending, message, cx),
            crate::status::CallEvent::Done(value) => self.voice_done(&pending, value, cx),
            crate::status::CallEvent::Progress(_) => {}
        }
        cx.notify();
        true
    }

    fn voice_failed(&mut self, pending: &voice::Pending, message: &str, cx: &mut Context<Self>) {
        match pending.kind {
            PendingKind::MemoryStatus => {
                self.voice_memory_unavailable = true;
            }
            PendingKind::Status | PendingKind::Models
                if self.voice_catalog.environment.is_none() =>
            {
                self.voice_catalog.error = Some(message.to_owned());
                self.voice_catalog.models.clear();
                self.voice_catalog.status = None;
                self.finish_voice_load(&pending.environment);
            }
            PendingKind::Status | PendingKind::Models => {
                self.voice_notice = Some(message.to_owned());
            }
            PendingKind::ModelsProgress => self.schedule_model_progress(cx),
            _ => {
                self.voice_busy = false;
                self.voice_download = None;
                self.voice_notice = Some(message.to_owned());
            }
        }
    }

    fn voice_done(&mut self, pending: &voice::Pending, value: &Value, cx: &mut Context<Self>) {
        let environment = pending.environment.as_str();
        match pending.kind {
            PendingKind::Status => match voice::decode_status(value) {
                Some(status) => {
                    self.voice_catalog.status = Some(status);
                    self.voice_memory_unavailable = false;
                    self.finish_voice_load(environment);
                }
                None => {
                    self.voice_failed(pending, "The environment's answer could not be read.", cx)
                }
            },
            PendingKind::MemoryStatus => {
                let memory = voice::decode_status(value)
                    .filter(|status| status.supported)
                    .and_then(|status| status.load_state);
                self.voice_memory_unavailable = memory.is_none();
                if let Some(load_state) = memory
                    && let Some(status) = self.voice_catalog.status.as_mut()
                {
                    status.load_state = Some(load_state);
                }
            }
            PendingKind::Models => match voice::decode_models(value) {
                Some(models) => {
                    self.voice_catalog.models = models;
                    self.finish_voice_load(environment);
                    self.kick_model_progress(cx);
                }
                None => {
                    self.voice_failed(pending, "The environment's answer could not be read.", cx)
                }
            },
            PendingKind::ModelsProgress => match voice::decode_models(value) {
                Some(models) => {
                    self.voice_catalog.models =
                        voice::merge_catalog_benchmarks(&self.voice_catalog.models, models);
                    self.schedule_model_progress(cx);
                }
                None => self.schedule_model_progress(cx),
            },
            PendingKind::Download
            | PendingKind::Remove
            | PendingKind::Select
            | PendingKind::Cancel
            | PendingKind::Link => {
                self.stop_model_progress();
                if pending.kind == PendingKind::Cancel {
                    self.voice_pending
                        .retain(|_, pending| pending.kind != PendingKind::Download);
                }
                self.voice_busy = false;
                self.voice_download = None;
                if pending.kind == PendingKind::Link {
                    self.voice_link_clear = true;
                }
                match voice::decode_models(value) {
                    Some(models) => {
                        self.voice_catalog.models =
                            voice::merge_catalog_benchmarks(&self.voice_catalog.models, models);
                        self.voice_notice = None;
                        let _ = self.send_voice(
                            environment,
                            PendingKind::Status,
                            json!({"kind": "status"}),
                        );
                        self.kick_model_progress(cx);
                    }
                    None => {
                        self.voice_notice =
                            Some("The environment's answer could not be read.".to_owned());
                    }
                }
            }
            PendingKind::Acceleration | PendingKind::UnloadTimeout => {
                self.voice_busy = false;
                match voice::decode_status(value) {
                    Some(status) => {
                        self.voice_catalog.status = Some(status);
                        self.voice_memory_unavailable = false;
                        self.voice_notice = None;
                    }
                    None => {
                        self.voice_notice =
                            Some("The environment's answer could not be read.".to_owned());
                    }
                }
            }
            PendingKind::Unload => {
                self.voice_busy = false;
                self.voice_notice = None;
                let _ =
                    self.send_voice(environment, PendingKind::Status, json!({"kind": "status"}));
            }
        }
    }

    fn finish_voice_load(&mut self, environment: &str) {
        let waiting = self.voice_pending.values().any(|pending| {
            pending.environment == environment
                && matches!(pending.kind, PendingKind::Status | PendingKind::Models)
        });
        if waiting {
            return;
        }
        self.voice_catalog.environment = Some(environment.to_owned());
        if self.voice_loading.as_deref() == Some(environment) {
            self.voice_loading = None;
        }
    }

    fn acceleration_options(&self) -> Vec<(String, String)> {
        self.voice_catalog
            .status
            .as_ref()
            .filter(|status| status.supported)
            .map(voice::acceleration_options)
            .unwrap_or_default()
    }

    fn acceleration_index(&self) -> usize {
        let Some(status) = self.voice_catalog.status.as_ref() else {
            return 0;
        };
        self.acceleration_options()
            .iter()
            .position(|(value, _)| value == &status.acceleration)
            .unwrap_or(Pick::UNSET)
    }

    fn unload_index(&self) -> usize {
        let current = self
            .voice_catalog
            .status
            .as_ref()
            .map(|status| status.unload_timeout.as_str())
            .unwrap_or("min_5");
        voice::UNLOAD_TIMEOUTS
            .iter()
            .position(|(wire, _)| *wire == current)
            .unwrap_or(0)
    }

    fn voice_models_row(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.grants.destination.is_none() {
            return None;
        }
        let environment = self.grants.destination.clone().unwrap_or_default();
        let row = if !self.voice_connected(&environment, cx) {
            row(
                "Models",
                "Connect an environment first.",
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
        } else if !self.voice_grants(&environment, ScopeRequirement::OrchestrationOperate, cx) {
            row(
                "Models",
                "This connection cannot read transcription models.",
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
        } else if let Some(error) = self.voice_catalog.error.clone() {
            row(
                "Models",
                error,
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
        } else if self.voice_catalog.environment.is_none() {
            row(
                "Models",
                "Loading transcription models.",
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
        } else if let Some(status) = self.voice_catalog.status.clone() {
            if !status.supported {
                row(
                    "Models",
                    format!(
                        "This environment can't transcribe audio: {}.",
                        status.reason
                    ),
                    None,
                    div().into_any_element(),
                    self.wide,
                    cx,
                )
            } else {
                return Some(self.voice_model_browser(window, cx));
            }
        } else {
            row(
                "Models",
                "Loading transcription models.",
                None,
                div().into_any_element(),
                self.wide,
                cx,
            )
        };
        Some(row.into_any_element())
    }

    fn visible_voice_models(&self, cx: &App) -> Vec<voice::Model> {
        let search = self.voice_search.read(cx).value().to_string();
        let tier = self
            .voice_catalog
            .status
            .as_ref()
            .map(|status| status.benchmark_tier.as_str())
            .filter(|tier| !tier.is_empty());
        let accuracy = self
            .voice_languages
            .first()
            .map(String::as_str)
            .unwrap_or("en");
        voice::filter_models(
            &self.voice_catalog.models,
            &voice::ModelFilter {
                search: &search,
                languages: &self.voice_languages,
                downloaded_only: self.voice_downloaded_only,
                sort: self.voice_sort,
                accuracy_language: accuracy,
                benchmark_tier: tier,
            },
        )
    }

    fn voice_language_codes(&self) -> Vec<String> {
        let mut languages = Vec::new();
        for model in &self.voice_catalog.models {
            for language in &model.languages {
                if !languages.contains(language) {
                    languages.push(language.clone());
                }
            }
        }
        voice::order_languages(&languages, &[])
    }

    fn voice_model_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let manage = self.voice_can_manage(cx);
        let locked = self.voice_controls_locked();
        let models = self.visible_voice_models(cx);
        let catalog_empty = self.voice_catalog.models.is_empty();
        let mut list = v_flex()
            .id("speech-models")
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border.opacity(0.6));
        if models.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_3()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(if catalog_empty {
                        "No transcription models."
                    } else {
                        "No models match."
                    }),
            );
        }
        for (index, model) in models.iter().enumerate() {
            let mut shown = model.clone();
            if self.voice_download.as_deref() == Some(shown.id.as_str())
                && shown.state == "downloadable"
            {
                shown.state = "downloading".to_owned();
            }
            let progress = voice::progress_label(&shown.state, shown.downloaded, shown.size);
            let detail = match &progress {
                Some(progress) => format!("{progress} · {}", voice::format_size(shown.size)),
                None => voice::format_size(shown.size),
            };
            let actions = self.voice_model_actions(index, &shown, manage, locked, &view, cx);
            let mut detail_row = div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(detail);
            if progress.is_some() {
                detail_row = detail_row
                    .debug_selector(move || format!("settings-speech-model-progress-{index}"));
            }
            let mut body = div().flex_1().min_w_0().child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(shown.name.clone()),
            );
            if !shown.description.is_empty() {
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(shown.description.clone()),
                );
            }
            if let Some(path) = shown.linked_from.clone() {
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("Using your file at {path}")),
                );
            }
            body = body.child(detail_row);
            list = list.child(
                h_flex()
                    .id(("settings-speech-model", index))
                    .items_center()
                    .gap_2()
                    .py(px(8.))
                    .px_3()
                    .when(index > 0, |item| {
                        item.border_t_1().border_color(theme.border.opacity(0.6))
                    })
                    .child(body)
                    .child(actions),
            );
        }
        let notice = self.voice_notice.clone().map(SharedString::from);
        let toolbar = self.voice_model_toolbar(window, cx);
        let link = self.voice_link_form(manage, locked, window, cx);
        row_with_status_preview(
            "Models",
            "Download a model onto the environment, or use a model file already on that machine. Transcription uses the selected model.",
            notice,
            div().into_any_element(),
            div()
                .mt_3()
                .pb_2()
                .child(toolbar)
                .child(list)
                .child(link)
                .into_any_element(),
            self.wide,
            cx,
        )
        .into_any_element()
    }

    fn voice_model_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let languages_open = self.voice_languages_open;
        let selected = self.voice_languages.clone();
        let label = if selected.is_empty() {
            "All languages".to_owned()
        } else {
            selected
                .iter()
                .map(|code| voice::language_label(code))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let languages = button(
            "settings-speech-model-languages",
            Variant::Outline,
            true,
            cx,
        )
        .debug_selector(|| "settings-speech-model-languages".to_owned())
        .on_click({
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.voice_languages_open = !this.voice_languages_open;
                    cx.notify();
                })
            }
        })
        .child(label);
        let downloaded = self.voice_downloaded_only;
        let downloaded_only = button(
            "settings-speech-model-downloaded",
            if downloaded {
                Variant::Primary
            } else {
                Variant::Outline
            },
            true,
            cx,
        )
        .debug_selector(|| "settings-speech-model-downloaded".to_owned())
        .on_click({
            let view = view.clone();
            move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.voice_downloaded_only = !this.voice_downloaded_only;
                    cx.notify();
                })
            }
        })
        .child("Downloaded only");
        let mut bar = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .debug_selector(|| "settings-speech-model-search".to_owned())
                    .child(sm_field(
                        &self.voice_search,
                        false,
                        false,
                        false,
                        window,
                        cx,
                    )),
            )
            .child(languages)
            .child(self.select(Pick::SpeechSort, self.voice_sort.index(), 168., None, cx))
            .child(downloaded_only);
        if languages_open {
            let codes = self.voice_language_codes();
            let mut menu = v_flex()
                .id("settings-speech-model-language-list")
                .mt_2()
                .max_h(px(220.))
                .overflow_y_scroll()
                .gap(px(4.));
            let all_view = view.clone();
            menu = menu.child(
                button(
                    "settings-speech-model-language-all",
                    if selected.is_empty() {
                        Variant::Primary
                    } else {
                        Variant::Outline
                    },
                    true,
                    cx,
                )
                .debug_selector(|| "settings-speech-model-language-all".to_owned())
                .on_click(move |_, _, cx| {
                    all_view.update(cx, |this, cx| {
                        this.voice_languages.clear();
                        cx.notify();
                    })
                })
                .child("All languages"),
            );
            for code in codes {
                let on = selected.iter().any(|language| language == &code);
                let picked = code.clone();
                let view = view.clone();
                menu = menu.child(
                    button(
                        SharedString::from(format!("settings-speech-model-language-{code}")),
                        if on {
                            Variant::Primary
                        } else {
                            Variant::Outline
                        },
                        true,
                        cx,
                    )
                    .debug_selector({
                        let code = code.clone();
                        move || format!("settings-speech-model-language-{code}")
                    })
                    .on_click(move |_, _, cx| {
                        let picked = picked.clone();
                        view.update(cx, |this, cx| {
                            if let Some(index) = this
                                .voice_languages
                                .iter()
                                .position(|language| language == &picked)
                            {
                                this.voice_languages.remove(index);
                            } else {
                                this.voice_languages.push(picked);
                            }
                            cx.notify();
                        })
                    })
                    .child(voice::language_label(&code)),
                );
            }
            bar = v_flex().gap_2().child(bar).child(menu);
        }
        bar.into_any_element()
    }

    fn voice_link_form(
        &mut self,
        manage: bool,
        locked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !voice::show_link_field(
            self.voice_can_read_files(cx),
            self.voice_linking_supported(),
        ) {
            return div().into_any_element();
        }
        let raw = self.voice_link_path.read(cx).value().to_string();
        let enabled = manage
            && !locked
            && self.voice_can_link(cx)
            && voice::environment_link_path(&raw).is_ok();
        let view = cx.entity();
        let mut submit = button("settings-speech-model-link", Variant::Outline, enabled, cx)
            .debug_selector(|| "settings-speech-model-link".to_owned());
        if enabled {
            submit = submit
                .on_click(move |_, _, cx| view.update(cx, |this, cx| this.submit_voice_link(cx)));
        }
        h_flex()
            .mt_2()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .debug_selector(|| "settings-speech-model-link-path".to_owned())
                    .child(sm_field(
                        &self.voice_link_path,
                        true,
                        false,
                        false,
                        window,
                        cx,
                    )),
            )
            .child(submit.child("Use existing"))
            .into_any_element()
    }

    fn voice_model_actions(
        &self,
        index: usize,
        model: &voice::Model,
        manage: bool,
        locked: bool,
        view: &Entity<Self>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let downloading = model.state == "downloading" || model.state == "verifying";
        let mut actions = h_flex().gap(px(6.)).items_center();
        if downloading {
            let enabled = manage && !self.voice_busy;
            let id = model.id.clone();
            let view = view.clone();
            let mut cancel = button(
                ("settings-speech-model-cancel", index),
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(move || format!("settings-speech-model-cancel-{index}"));
            if enabled {
                cancel = cancel.on_click(move |_, _, cx| {
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        this.voice_effect(
                            PendingKind::Cancel,
                            json!({"kind": "cancel", "modelId": id}),
                            cx,
                        )
                    })
                });
            }
            actions = actions.child(cancel.child("Cancel"));
        } else if model.state == "downloadable" {
            let enabled = manage && !locked;
            let id = model.id.clone();
            let view = view.clone();
            let mut download = button(
                ("settings-speech-model-download", index),
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(move || format!("settings-speech-model-download-{index}"));
            if enabled {
                download = download.on_click(move |_, _, cx| {
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        this.voice_effect(
                            PendingKind::Download,
                            json!({"kind": "download", "modelId": id}),
                            cx,
                        )
                    })
                });
            }
            actions = actions.child(download.child("Download"));
        } else if model.active {
            actions = actions.child(
                button(
                    ("settings-speech-model-selected", index),
                    Variant::Outline,
                    false,
                    cx,
                )
                .debug_selector(move || format!("settings-speech-model-selected-{index}"))
                .child("Selected"),
            );
        } else if model.state == "installed" {
            let enabled = manage && !locked;
            let id = model.id.clone();
            let view = view.clone();
            let mut use_model = button(
                ("settings-speech-model-use", index),
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(move || format!("settings-speech-model-use-{index}"));
            if enabled {
                use_model = use_model.on_click(move |_, _, cx| {
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        this.voice_effect(
                            PendingKind::Select,
                            json!({"kind": "select", "modelId": id}),
                            cx,
                        )
                    })
                });
            }
            actions = actions.child(use_model.child("Use model"));
        }
        if model.state == "installed" {
            let enabled = manage && !locked;
            let id = model.id.clone();
            let view = view.clone();
            let mut remove = button(
                ("settings-speech-model-remove", index),
                Variant::Outline,
                enabled,
                cx,
            )
            .debug_selector(move || format!("settings-speech-model-remove-{index}"));
            if enabled {
                remove = remove.on_click(move |_, _, cx| {
                    let id = id.clone();
                    view.update(cx, |this, cx| {
                        this.voice_effect(
                            PendingKind::Remove,
                            json!({"kind": "remove", "modelId": id}),
                            cx,
                        )
                    })
                });
            }
            actions = actions.child(remove.child("Remove"));
        }
        actions.into_any_element()
    }

    fn voice_advanced(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let status = self.voice_catalog.status.clone()?;
        if !status.supported || self.voice_catalog.environment.is_none() {
            return None;
        }
        let view = cx.entity();
        let streaming = self.voice.speech_streaming;
        let allowed = status.supports_streaming;
        let toggle: Toggle = Rc::new(move |_, cx| {
            if !allowed {
                return;
            }
            view.update(cx, |this, cx| {
                this.update_voice(|settings| settings.speech_streaming = !streaming, cx)
            })
        });
        let control = switch("settings-speech-streaming", streaming, toggle, window, cx);
        #[cfg(test)]
        let control = div()
            .w(px(30.))
            .h(px(18.))
            .debug_selector(|| "settings-speech-streaming".to_owned())
            .child(control)
            .into_any_element();
        let description = if allowed {
            "Transcribe while recording. Turn off to transcribe after stopping, which may help when live transcription falls behind."
        } else {
            "This model doesn't support native streaming."
        };
        let streaming_row = row(
            "Streaming transcription",
            description,
            None,
            control,
            self.wide,
            cx,
        );
        let why = self.voice_mutation_reason(cx);
        let hardware = row(
            "Hardware",
            "Auto uses the environment's GPU when it has one.",
            None,
            self.select(
                Pick::Acceleration,
                self.acceleration_index(),
                288.,
                why.clone(),
                cx,
            ),
            self.wide,
            cx,
        );
        let unload = row(
            "Unload model",
            "Release the model's memory on the environment after it sits idle.",
            None,
            self.select(Pick::UnloadTimeout, self.unload_index(), 288., why, cx),
            self.wide,
            cx,
        );
        let mut rows = vec![
            streaming_row.into_any_element(),
            hardware.into_any_element(),
            unload.into_any_element(),
        ];
        if let Some(load_state) = status.load_state.as_deref() {
            rows.push(self.voice_memory_row(load_state, window, cx));
        }
        let open = self.advanced_open;
        let view = cx.entity();
        Some(disclosure(
            "settings-voice-advanced",
            open,
            Rc::new(move |_, cx| {
                view.update(cx, |this, cx| {
                    this.advanced_open = !this.advanced_open;
                    this.sync_voice_memory_poll(cx);
                    cx.notify();
                })
            }),
            rows,
            window,
            cx,
        ))
    }

    fn voice_mutation_reason(&self, cx: &App) -> Option<String> {
        if !self.voice_can_manage(cx) {
            Some("You need permission to change settings on this environment.".to_owned())
        } else if self.voice_controls_locked() {
            Some("A transcription model change is still running.".to_owned())
        } else {
            None
        }
    }

    fn voice_memory_row(
        &mut self,
        load_state: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let enabled = self.voice_can_manage(cx)
            && !self.voice_controls_locked()
            && !self.voice_memory_unavailable
            && load_state == "loaded";
        let view = cx.entity();
        let mut unload = button(
            "settings-speech-model-unload",
            Variant::Outline,
            enabled,
            cx,
        )
        .debug_selector(|| "settings-speech-model-unload".to_owned());
        if enabled {
            unload = unload.on_click(move |_, _, cx| {
                view.update(cx, |this, cx| {
                    this.voice_effect(PendingKind::Unload, json!({"kind": "unload"}), cx)
                })
            });
        }
        let _ = window;
        row(
            "Model memory",
            if self.voice_memory_unavailable {
                "Model memory status is unavailable."
            } else {
                voice::memory_description(load_state)
            },
            None,
            unload.child("Unload now").into_any_element(),
            self.wide,
            cx,
        )
        .into_any_element()
    }
}

/// `Button size="sm" variant="outline"` with a 16px `MicIcon` at `-mx-0.5`, with no action to run.
fn button_disabled(id: &'static str, label: &'static str, cx: &App) -> AnyElement {
    let muted = Tokens::of(cx).muted_foreground;
    button(id, Variant::Outline, false, cx)
        .child(glyph(Icons::Mic, 16., muted).mx(px(-2.)))
        .child(label)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::super::{Action, Call, Page, ScopeBar, ScopedPanel};
    use super::voice;
    use crate::permissions::{PermissionState, SessionGrants};
    use crate::projects::MachineKind;
    use crate::settings_labs::{Environment, ScopeData};
    use crate::status::CallEvent;
    use async_channel::Receiver;
    use gpui::EntityInputHandler;
    use gpui::{AppContext, Entity};
    use serde_json::{Value, json};
    use std::time::Duration;

    const ENV_ID: &str = "voice-model-env";
    const LINK_ENV: &str = "voice-link-env";

    struct LinkedSender(&'static str);

    impl Drop for LinkedSender {
        fn drop(&mut self) {
            crate::environments::set_sender_for_test(self.0, None);
        }
    }

    fn environment_with(id: &str, permissions: &[&str]) -> Environment {
        Environment {
            id: id.to_owned(),
            label: "Voice".to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: true,
            permission: PermissionState::Known(SessionGrants::from_permissions(
                permissions
                    .iter()
                    .map(|scope| (*scope).to_owned())
                    .collect(),
            )),
        }
    }

    fn model(id: &str, state: &str, active: bool) -> Value {
        json!({
            "id": id,
            "name": id,
            "description": "Synthetic model",
            "size": 80_000_000,
            "languages": ["en"],
            "accuracy": 1,
            "speed": 1,
            "recommended": false,
            "supportsStreaming": true,
            "supportsLanguageDetection": true,
            "supportsTranslation": false,
            "active": active,
            "state": state
        })
    }

    fn with_downloaded(id: &str, state: &str, active: bool, downloaded: f64) -> Value {
        let mut value = model(id, state, active);
        value["downloaded"] = json!(downloaded);
        value
    }

    fn status(streaming: bool, acceleration: &str, timeout: &str, load: &str) -> Value {
        json!({
            "supported": true,
            "state": "ready",
            "modelId": "tiny",
            "model": "tiny",
            "size": 80_000_000,
            "supportsStreaming": streaming,
            "supportsTranslation": false,
            "acceleration": acceleration,
            "benchmarkTier": "accelerated",
            "modelUnloadTimeout": timeout,
            "modelLoadState": load,
            "gpuDevices": [{"id": "0", "name": "Test GPU"}]
        })
    }

    fn effects(calls: &Receiver<Action>) -> Vec<(u64, Value)> {
        let mut out = Vec::new();
        while let Ok(action) = calls.try_recv() {
            if let Action::Call {
                token,
                call: Call::VoiceEffect,
                payload,
            } = action
            {
                out.push((token, payload));
            }
        }
        out
    }

    fn kind<'a>(effects: &'a [(u64, Value)], name: &str) -> &'a (u64, Value) {
        effects
            .iter()
            .find(|(_, payload)| payload["kind"] == name)
            .unwrap_or_else(|| panic!("missing {name}"))
    }

    fn reply(
        panel: &Entity<ScopedPanel>,
        cx: &mut gpui::VisualTestContext,
        token: u64,
        value: Value,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(value), cx)
            })
        });
    }

    fn answer_status(
        panel: &Entity<ScopedPanel>,
        cx: &mut gpui::VisualTestContext,
        calls: &Receiver<Action>,
        value: Value,
    ) {
        let pending = effects(calls);
        let (token, payload) = kind(&pending, "status");
        assert_eq!(payload["kind"], "status");
        reply(panel, cx, *token, value);
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }

    fn painted(cx: &mut gpui::VisualTestContext, selector: &'static str) -> bool {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.debug_bounds(selector).is_some()
    }

    fn open_voice<'a>(
        cx: &'a mut gpui::TestAppContext,
        environment_id: &str,
        actions: crate::connection::ActionSender,
    ) -> (Entity<ScopedPanel>, &'a mut gpui::VisualTestContext) {
        open_voice_with(
            cx,
            environment_id,
            actions,
            &["orchestration:operate", "settings:write"],
        )
    }

    fn open_voice_with<'a>(
        cx: &'a mut gpui::TestAppContext,
        environment_id: &str,
        actions: crate::connection::ActionSender,
        permissions: &[&str],
    ) -> (Entity<ScopedPanel>, &'a mut gpui::VisualTestContext) {
        let granted = environment_with(environment_id, permissions);
        cx.update(gpui_component::init);
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![granted.clone()],
                        projects: Vec::new(),
                    },
                    cx,
                );
                bar
            });
            ScopedPanel::new(
                Page::Voice,
                voice::TOKEN_BASE,
                actions.clone(),
                scope,
                window,
                cx,
            )
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.grants.destination = Some(environment_id.to_owned());
                panel.set_voice_active(true);
                cx.notify();
            });
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        (panel, cx)
    }

    #[gpui::test]
    fn voice_model_rows_send_effects_and_streaming_persists(cx: &mut gpui::TestAppContext) {
        let _linked = LinkedSender(ENV_ID);
        let (actions, calls) = async_channel::unbounded();
        let (primary, primary_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(ENV_ID, Some(actions));
        let (panel, cx) = open_voice(cx, ENV_ID, primary);
        let loaded = effects(&calls);
        assert_eq!(
            loaded.len(),
            2,
            "opening Voice requests status and the catalog"
        );
        reply(
            &panel,
            cx,
            kind(&loaded, "status").0,
            status(true, "auto", "min_5", "loaded"),
        );
        reply(
            &panel,
            cx,
            kind(&loaded, "models").0,
            json!({"models": [model("tiny", "downloadable", false), model("small", "downloading", false)]}),
        );
        let progress = effects(&calls);
        assert_eq!(progress.len(), 1);
        assert_eq!(progress[0].1["kind"], "models-progress");
        reply(
            &panel,
            cx,
            progress[0].0,
            json!({"models": [
                model("tiny", "downloadable", false),
                with_downloaded("small", "downloading", false, 40_000_000.0)
            ]}),
        );

        assert!(painted(cx, "settings-speech-model-download-1"));
        assert!(painted(cx, "settings-speech-model-cancel-0"));
        assert!(painted(cx, "settings-speech-model-progress-0"));
        click(cx, "settings-speech-model-cancel-0");
        let cancel = effects(&calls);
        assert_eq!(cancel.len(), 1);
        assert_eq!(cancel[0].1["kind"], "cancel");
        assert_eq!(cancel[0].1["modelId"], "small");
        reply(
            &panel,
            cx,
            cancel[0].0,
            json!({"models": [model("tiny", "downloadable", false), model("small", "downloadable", false)]}),
        );
        answer_status(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));

        click(cx, "settings-speech-model-download-0");
        let download = effects(&calls);
        let started = kind(&download, "download");
        assert_eq!(started.1["modelId"], "tiny");
        let _ = kind(&download, "models-progress");
        reply(
            &panel,
            cx,
            started.0,
            json!({"models": [model("tiny", "installed", false), model("small", "downloadable", false)]}),
        );
        answer_status(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        assert!(painted(cx, "settings-speech-model-use-0"));
        assert!(!painted(cx, "settings-speech-model-download-0"));

        click(cx, "settings-speech-model-use-0");
        let select = effects(&calls);
        assert_eq!(select[0].1["kind"], "select");
        assert_eq!(select[0].1["modelId"], "tiny");
        reply(
            &panel,
            cx,
            select[0].0,
            json!({"models": [model("tiny", "installed", true), model("small", "downloadable", false)]}),
        );
        answer_status(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));
        assert!(painted(cx, "settings-speech-model-selected-0"));

        click(cx, "settings-speech-model-remove-0");
        let remove = effects(&calls);
        assert_eq!(remove[0].1["kind"], "remove");
        assert_eq!(remove[0].1["modelId"], "tiny");
        reply(
            &panel,
            cx,
            remove[0].0,
            json!({"models": [model("tiny", "downloadable", false)]}),
        );
        answer_status(&panel, cx, &calls, status(true, "auto", "min_5", "loaded"));

        click(cx, "settings-voice-advanced");
        click(cx, "settings-speech-streaming");
        assert!(!cx.read(|cx| panel.read(cx).voice.speech_streaming));
        let text = cx.read(|cx| panel.read(cx).voice.to_json(None));
        let document: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(document["speechStreaming"], false);

        click(cx, "settings-speech-hardware");
        click(cx, "settings-speech-hardware-1");
        let hardware = effects(&calls);
        assert_eq!(hardware[0].1["kind"], "acceleration");
        assert_eq!(hardware[0].1["acceleration"], "cpu");
        reply(
            &panel,
            cx,
            hardware[0].0,
            status(false, "cpu", "min_5", "loaded"),
        );
        click(cx, "settings-speech-streaming");
        assert!(
            !cx.read(|cx| panel.read(cx).voice.speech_streaming),
            "a model without native streaming does not change the saved switch"
        );

        click(cx, "settings-speech-unload-timeout");
        click(cx, "settings-speech-unload-timeout-1");
        let timeout = effects(&calls);
        assert_eq!(timeout[0].1["kind"], "unload-timeout");
        assert_eq!(timeout[0].1["timeout"], "immediately");
        reply(
            &panel,
            cx,
            timeout[0].0,
            status(false, "cpu", "immediately", "loaded"),
        );

        click(cx, "settings-speech-model-unload");
        let unload = effects(&calls);
        assert_eq!(unload.len(), 1);
        assert_eq!(unload[0].1["kind"], "unload");
        reply(&panel, cx, unload[0].0, Value::Null);
        answer_status(
            &panel,
            cx,
            &calls,
            status(false, "cpu", "immediately", "unloaded"),
        );
        click(cx, "settings-speech-model-unload");
        assert!(
            effects(&calls).is_empty(),
            "Unload now waits until a model is loaded"
        );
        assert!(effects(&primary_calls).is_empty());
    }

    #[gpui::test]
    fn voice_model_settings_use_the_attached_sender(cx: &mut gpui::TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = open_voice(cx, "primary", actions);
        let loaded = effects(&calls);
        assert_eq!(loaded.len(), 2);
        reply(
            &panel,
            cx,
            kind(&loaded, "status").0,
            status(true, "auto", "min_5", "loaded"),
        );
        reply(&panel, cx, kind(&loaded, "models").0, json!({"models": []}));
        click(cx, "settings-voice-advanced");
        click(cx, "settings-speech-hardware");
        click(cx, "settings-speech-hardware-1");
        let sent = effects(&calls);
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].1,
            json!({"kind": "acceleration", "acceleration": "cpu"})
        );
    }

    #[gpui::test]
    fn voice_memory_refresh_runs_only_while_advanced_is_open(cx: &mut gpui::TestAppContext) {
        fn advance_poll_clock(cx: &gpui::VisualTestContext) {
            cx.run_until_parked();
            cx.read(|app| app.background_executor().clone())
                .advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        }

        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = open_voice(cx, "primary", actions);
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.set_voice_active(true)));
        let initial = effects(&calls);
        reply(
            &panel,
            cx,
            kind(&initial, "status").0,
            status(true, "auto", "min_5", "loaded"),
        );
        reply(
            &panel,
            cx,
            kind(&initial, "models").0,
            json!({"models": []}),
        );
        advance_poll_clock(cx);
        assert!(effects(&calls).is_empty());

        click(cx, "settings-voice-advanced");
        advance_poll_clock(cx);
        let first = effects(&calls);
        let token = kind(&first, "status").0;
        advance_poll_clock(cx);
        assert!(effects(&calls).is_empty());
        reply(&panel, cx, token, status(true, "auto", "min_5", "unloaded"));
        assert_eq!(
            cx.read(|cx| panel
                .read(cx)
                .voice_catalog
                .status
                .as_ref()
                .unwrap()
                .load_state
                .clone()),
            Some("unloaded".to_owned())
        );

        click(cx, "settings-voice-advanced");
        advance_poll_clock(cx);
        assert!(effects(&calls).is_empty());
        click(cx, "settings-voice-advanced");
        advance_poll_clock(cx);
        let next = effects(&calls);
        let token = kind(&next, "status").0;
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.set_voice_active(false)));
        reply(&panel, cx, token, status(true, "auto", "min_5", "loaded"));
        advance_poll_clock(cx);
        assert!(effects(&calls).is_empty());
        assert_eq!(
            cx.read(|cx| panel
                .read(cx)
                .voice_catalog
                .status
                .as_ref()
                .unwrap()
                .load_state
                .clone()),
            Some("unloaded".to_owned())
        );
    }

    fn set_text(
        cx: &mut gpui::VisualTestContext,
        input: &Entity<gpui_component::input::InputState>,
        text: &str,
    ) {
        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.select_all(window, cx);
                state.replace_text_in_range(None, text, window, cx);
            });
        });
        cx.run_until_parked();
    }

    fn replace_permissions(
        panel: &Entity<ScopedPanel>,
        cx: &mut gpui::VisualTestContext,
        id: &str,
        permissions: &[&str],
    ) {
        let granted = environment_with(id, permissions);
        cx.update(|_, cx| {
            let scope = panel.read(cx).scope.clone();
            scope.update(cx, |bar, cx| {
                bar.set_data(
                    ScopeData {
                        ready: true,
                        environments: vec![granted],
                        projects: Vec::new(),
                    },
                    cx,
                );
            });
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn voice_model_browser_filters_progress_and_links_only_the_selected_environment(
        cx: &mut gpui::TestAppContext,
    ) {
        let _linked = LinkedSender(LINK_ENV);
        let (actions, calls) = async_channel::unbounded();
        let (primary, primary_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(LINK_ENV, Some(actions));
        let (panel, cx) = open_voice_with(
            cx,
            LINK_ENV,
            primary,
            &["orchestration:operate", "settings:write", "filesystem:read"],
        );
        let loaded = effects(&calls);
        let mut listed = status(true, "auto", "min_5", "unloaded");
        listed["supportsModelLinking"] = json!(true);
        reply(&panel, cx, kind(&loaded, "status").0, listed);
        reply(
            &panel,
            cx,
            kind(&loaded, "models").0,
            json!({"models": [
                model("alpha", "installed", false),
                {
                    "id": "beta",
                    "name": "beta",
                    "description": "French notes",
                    "size": 80_000_000,
                    "languages": ["fr"],
                    "accuracy": 1,
                    "speed": 1,
                    "recommended": false,
                    "supportsStreaming": true,
                    "supportsLanguageDetection": true,
                    "supportsTranslation": false,
                    "active": false,
                    "state": "downloadable"
                }
            ]}),
        );
        let search = cx.read(|cx| panel.read(cx).voice_search.clone());
        set_text(cx, &search, "beta");
        assert!(painted(cx, "settings-speech-model-download-0"));
        assert!(!painted(cx, "settings-speech-model-use-0"));
        set_text(cx, &search, "");
        click(cx, "settings-speech-model-languages");
        click(cx, "settings-speech-model-language-en");
        assert!(painted(cx, "settings-speech-model-use-0"));
        assert!(!painted(cx, "settings-speech-model-download-0"));
        click(cx, "settings-speech-model-language-all");
        click(cx, "settings-speech-model-downloaded");
        assert!(painted(cx, "settings-speech-model-use-0"));
        assert!(!painted(cx, "settings-speech-model-download-0"));
        click(cx, "settings-speech-model-downloaded");
        click(cx, "settings-speech-model-sort");
        click(cx, "settings-speech-model-sort-1");
        assert_eq!(
            cx.read(|cx| panel.read(cx).voice_sort),
            voice::ModelSort::Size
        );
        set_text(cx, &search, "beta");

        click(cx, "settings-speech-model-download-0");
        let started = effects(&calls);
        let download = kind(&started, "download");
        let progress = kind(&started, "models-progress");
        reply(
            &panel,
            cx,
            progress.0,
            json!({"models": [
                model("alpha", "installed", false),
                with_downloaded("beta", "downloading", false, 40_000_000.0)
            ]}),
        );
        let settled = cx.read(|cx| {
            panel
                .read(cx)
                .voice_catalog
                .models
                .iter()
                .find(|model| model.id == "beta")
                .map(|model| (model.downloaded, model.state.clone()))
                .unwrap()
        });
        assert_eq!(settled.0, Some(40_000_000.0));
        assert_eq!(settled.1, "downloading");
        assert_eq!(
            voice::download_percent(settled.0.unwrap(), 80_000_000.0),
            50
        );
        assert!(painted(cx, "settings-speech-model-progress-0"));
        cx.run_until_parked();
        cx.read(|app| app.background_executor().clone())
            .advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let late_progress = kind(&effects(&calls), "models-progress").0;
        reply(
            &panel,
            cx,
            download.0,
            json!({"models": [
                model("alpha", "installed", false),
                model("beta", "installed", false)
            ]}),
        );
        reply(
            &panel,
            cx,
            late_progress,
            json!({"models": [with_downloaded("beta", "downloading", false, 50_000_000.0)]}),
        );
        assert!(!painted(cx, "settings-speech-model-progress-0"));
        let mut linked_status = status(true, "auto", "min_5", "unloaded");
        linked_status["supportsModelLinking"] = json!(true);
        answer_status(&panel, cx, &calls, linked_status);

        let path = "~/models/whisper.bin";
        let link_input = cx.read(|cx| panel.read(cx).voice_link_path.clone());
        set_text(cx, &link_input, path);
        click(cx, "settings-speech-model-link");
        let linked = effects(&calls);
        assert_eq!(linked.len(), 1);
        assert_eq!(linked[0].1["kind"], "link");
        assert_eq!(linked[0].1["path"], path);
        assert!(linked[0].1.get("localPath").is_none());
        assert!(effects(&primary_calls).is_empty());

        replace_permissions(
            &panel,
            cx,
            LINK_ENV,
            &["orchestration:operate", "filesystem:read"],
        );
        set_text(cx, &link_input, path);
        assert!(painted(cx, "settings-speech-model-link"));
        click(cx, "settings-speech-model-link");
        assert!(
            effects(&calls).is_empty(),
            "linking also needs permission to change speech models"
        );

        replace_permissions(
            &panel,
            cx,
            LINK_ENV,
            &["orchestration:operate", "settings:write"],
        );
        assert!(
            !painted(cx, "settings-speech-model-link"),
            "a linked path is hidden without filesystem:read"
        );
        assert!(effects(&calls).is_empty());
        assert!(effects(&primary_calls).is_empty());
    }
}

/// An icon in the colour a button gives it (`--control-icon-color`): muted for outline and ghost.
fn glyph(icon: Icons, size: f32, color: Hsla) -> gpui::Div {
    div()
        .flex_shrink_0()
        .text_color(color)
        .child(Icon::new(icon).size(px(size)))
}
