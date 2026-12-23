//! The sheet that puts lines of the terminal into the thread's draft.
use super::*;
use crate::app::thread_sheet::{self as sheet, Look, fit, text};
use crate::composer_context as context;
use gpui::AnyElement;
use std::ops::RangeInclusive;

/// The most text one terminal context carries, in UTF-16 units.
const MOST: usize = 64_000;
const MOST_DRAFT: usize = 120_000;
const KIND: &str = "terminal";

/// The rows that were on screen when the sheet opened.
pub(super) struct Output {
    terminal: String,
    label: String,
    lines: Vec<String>,
    /// The first line of a range that waits for its last one.
    anchor: Option<usize>,
    range: RangeInclusive<usize>,
}

impl Output {
    pub(super) fn new(terminal: String, label: String, text: &str) -> Self {
        let lines: Vec<_> = text
            .trim_end_matches('\n')
            .split('\n')
            .map(str::to_owned)
            .collect();
        Self {
            terminal,
            label,
            anchor: None,
            range: 0..=lines.len() - 1,
            lines,
        }
    }

    fn tap(&mut self, line: usize) {
        self.range = match self.anchor.take() {
            Some(anchor) => anchor.min(line)..=anchor.max(line),
            None => {
                self.anchor = Some(line);
                line..=line
            }
        };
    }

    fn text(&self) -> String {
        self.lines
            .get(self.range.clone())
            .unwrap_or_default()
            .join("\n")
    }

    fn record(&self, id: &str, text: &str) -> Value {
        let (first, last) = (self.range.start() + 1, self.range.end() + 1);
        json!({
            "version": 1,
            "kind": KIND,
            "contextId": id,
            "label": format!("{} · visible lines {first}–{last}", self.label),
            "terminalId": self.terminal,
            "terminalLabel": format!("{} (visible output)", self.label),
            "lineStart": first,
            "lineEnd": last,
            "text": text,
        })
    }
}

fn too_large(text: &str) -> bool {
    text.encode_utf16().count() > MOST
}

impl App {
    pub(super) fn capture_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.terminal.session else {
            return;
        };
        if let Some(field) = &session.field {
            field.focus(false);
        }
        let Some(terminal) = session.run.terminal.clone() else {
            return;
        };
        let text = session.run.buffer.visible();
        if text.trim().is_empty() {
            return self.alert(
                "No terminal output",
                "There is no visible output to attach.",
                window,
                cx,
            );
        }
        let label = self.terminal_label(&terminal);
        self.terminal.output = Some(Output::new(terminal, label, &text));
        self.open_thread_sheet(sheet::Kind::TerminalOutput, window, cx);
    }

    fn attach_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shows_thread_sheet(sheet::Kind::TerminalOutput) {
            return;
        }
        let Some(output) = &self.terminal.output else {
            return;
        };
        let text = output.text();
        if text.trim().is_empty() || too_large(&text) {
            return;
        }
        let Ok(id) = crate::compose::new_id() else {
            return;
        };
        let record = output.record(&id, &text);
        let mut link = context::link(record["label"].as_str().unwrap_or(KIND), KIND, &id);
        let (mut draft, place) = {
            let input = self.input.read(cx);
            (input.text(), input.selection())
        };
        let spaced = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace());
        if spaced(draft.get(..place.start).and_then(|t| t.chars().next_back())) {
            link.insert(0, ' ');
        }
        let after = draft.get(place.end..).and_then(|t| t.chars().next());
        if after.is_none_or(|c| !c.is_whitespace()) {
            link.push(' ');
        }
        draft.replace_range(place.clone(), &link);
        let before = self.draft_frame(cx);
        if draft.encode_utf16().count() > MOST_DRAFT || !self.attach_record(record, cx) {
            return self.alert(
                "Too many context items",
                "Remove some context from the draft and try again.",
                window,
                cx,
            );
        }
        self.replace_trigger(&place, &link, window, cx);
        self.record_draft_action(before);
        self.save_draft(cx);
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.close_thread_sheet(cx);
        self.back(window, cx);
    }

    /// The captured lines, and the button under them that adds the chosen ones to the draft.
    pub(in crate::app) fn terminal_output_body(
        &self,
        below: f32,
        scroll: &gpui::ScrollHandle,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(output) = &self.terminal.output else {
            return div().into_any_element();
        };
        let prefs = &self.settings.prefs.appearance;
        let (p, mono) = (prefs.palette(), prefs.mono());
        let name = self.local("Line {number}: {line}");
        let lines = output.lines.iter().enumerate().map(|(at, line)| {
            let on = output.range.contains(&at);
            let number = (at + 1).to_string();
            let label = name.replace("{number}", &number).replace("{line}", line);
            let shown = if line.is_empty() { " " } else { line };
            div()
                .id(("terminal-line", at))
                .debug_selector(move || format!("terminal-line-{at}"))
                .role(gpui::Role::Button)
                .aria_label(label)
                .aria_selected(on)
                .flex()
                .items_start()
                .gap(px(fit(10.5)))
                .px(px(fit(10.5)))
                .py(px(fit(7.)))
                .when(on, |d| d.bg(appearance::tint(p.accent, 0.1)))
                .child(
                    text(14., 19., p.muted)
                        .flex_none()
                        .w(px(fit(28.)))
                        .text_right()
                        .font_family(mono)
                        .child(number),
                )
                .child(
                    text(14., 19., p.text)
                        .flex_1()
                        .min_w_0()
                        .font_family(mono)
                        .child(shown.to_owned()),
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    if let Some(output) = &mut app.terminal.output {
                        output.tap(at);
                        cx.notify();
                    }
                }))
        });
        let chosen = output.text();
        let large = too_large(&chosen);
        let ready = !large && !chosen.trim().is_empty();
        let look = if ready { Look::Primary } else { Look::Off };
        let attach = sheet::button(
            "terminal-attach-lines",
            self.local("Attach selected output"),
            None,
            look,
            p,
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("terminal-lines")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(scroll)
                    .px(px(fit(20.)))
                    .pt(px(fit(12.)))
                    .pb(px(fit(20.)))
                    .child(
                        text(14., 19., p.muted)
                            .pb(px(fit(14.)))
                            .child(self.local("Tap the first and last line to select a range.")),
                    )
                    .child(
                        div()
                            .flex_none()
                            .rounded(px(fit(12.)))
                            .overflow_hidden()
                            .bg(rgb(p.card_alt))
                            .children(lines),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(fit(10.5)))
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .px(px(fit(17.5)))
                    .pt(px(fit(14.)))
                    .pb(px(below))
                    .when(large, |d| {
                        d.child(
                            text(14., 19., p.muted)
                                .child(self.local("Select fewer lines to fit the context limit.")),
                        )
                    })
                    .child(attach.when(ready, |d| {
                        d.on_click(
                            cx.listener(|app, _, window, cx| app.attach_terminal(window, cx)),
                        )
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_taps_choose_the_lines_the_record_names() {
        let mut output = Output::new("term-2".into(), "zsh".into(), "one\ntwo\n\nfour\n\n");
        assert_eq!(output.text(), "one\ntwo\n\nfour");
        output.tap(3);
        output.tap(1);
        let record = output.record("id", &output.text());
        assert_eq!(record["text"], "two\n\nfour");
        assert_eq!(record["label"], "zsh · visible lines 2–4");
        assert_eq!(
            (&record["lineStart"], &record["lineEnd"]),
            (&json!(2), &json!(4))
        );
        output.tap(0);
        assert_eq!(output.text(), "one");
    }
}
