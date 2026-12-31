//! What still runs after the agent's turn ended, and the live output of its commands.
use super::sheet::Content;
use super::*;
use crate::net::notices::{Task, TaskKind};
use gpui::ScrollHandle;

const KEPT: usize = 64 * 1024;
const FOLLOW_SLACK: f32 = 8.;

#[derive(Default)]
pub(super) struct Output {
    raw: String,
    shown: SharedString,
    truncated: bool,
    running: bool,
    known: bool,
    error: Option<String>,
    scroll: ScrollHandle,
    /// Dropping it ends the subscription.
    _watch: Option<gpui::Task<()>>,
}

impl Output {
    fn read(&mut self, frame: &Value) {
        if frame["kind"] == "replace" {
            self.raw.clear();
        }
        self.raw
            .push_str(frame["text"].as_str().unwrap_or_default());
        self.truncated = frame["truncated"] == true;
        if self.raw.len() > KEPT {
            let from = self.raw.ceil_char_boundary(self.raw.len() - KEPT);
            self.raw.drain(..from);
            self.truncated = true;
        }
        self.running = frame["running"] == true;
        self.known = true;
        let shown = plain(&self.raw);
        let below = f32::from(self.scroll.max_offset().y + self.scroll.offset().y);
        if below <= FOLLOW_SLACK {
            self.scroll.scroll_to_bottom();
        }
        self.shown = shown.into();
    }
}

/// Terminal output as text: styles dropped, and a rewritten line shown as it ended up.
fn plain(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut line = 0;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    chars.by_ref().find(|c| ('@'..='~').contains(c));
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' if chars.peek().is_some_and(|next| *next != '\n') => text.truncate(line),
            '\n' => {
                text.push(c);
                line = text.len();
            }
            '\t' => text.push(c),
            '\u{8}' if text.len() > line => {
                text.pop();
            }
            c if !c.is_control() => text.push(c),
            _ => {}
        }
    }
    text.truncate(text.trim_end().len());
    text
}

#[derive(Clone)]
enum TaskThread {
    Here(String),
    /// The machine's id and the thread's id there.
    Far(String, String),
}

impl App {
    fn task_noun(&self, kind: TaskKind) -> String {
        self.local(match kind {
            TaskKind::Subagent => "subagent",
            TaskKind::Command => "command",
            TaskKind::Monitor => "monitor",
            TaskKind::Background => "background task",
        })
    }

    fn task_label(&self, task: &Task) -> String {
        task.label
            .clone()
            .unwrap_or_else(|| self.task_noun(task.kind))
    }

    /// Whether the thread waits for the work, and the line that says so.
    pub(super) fn background_title(&self) -> Option<(bool, String)> {
        let tasks = &self.panels.notices.tasks;
        let waiting = tasks.iter().any(|task| {
            task.awaited || matches!(task.kind, TaskKind::Subagent | TaskKind::Background)
        });
        if let [task] = tasks.as_slice() {
            let title = match &task.label {
                Some(label) => self
                    .local(if waiting {
                        "Waiting · {label}"
                    } else {
                        "Running · {label}"
                    })
                    .replace("{label}", label),
                None => self.local(match (task.kind, waiting) {
                    (TaskKind::Subagent, true) => "Waiting on a subagent",
                    (TaskKind::Subagent, false) => "Running a subagent",
                    (TaskKind::Command, true) => "Waiting on a command",
                    (TaskKind::Command, false) => "Running a command",
                    (TaskKind::Monitor, true) => "Waiting on a monitor",
                    (TaskKind::Monitor, false) => "Running a monitor",
                    (TaskKind::Background, true) => "Waiting on a background task",
                    (TaskKind::Background, false) => "Running a background task",
                }),
            };
            return Some((waiting, title));
        }
        let mut groups: Vec<_> = [
            (TaskKind::Subagent, "{count} subagents"),
            (TaskKind::Command, "{count} commands"),
            (TaskKind::Monitor, "{count} monitors"),
            (TaskKind::Background, "{count} background tasks"),
        ]
        .into_iter()
        .filter_map(|(kind, label)| {
            let count = tasks.iter().filter(|task| task.kind == kind).count();
            (count > 0).then(|| self.local_count(label, count as i64))
        })
        .collect();
        let last = groups.pop()?;
        let groups = if groups.is_empty() {
            last
        } else {
            self.local("{items} and {last}")
                .replace("{items}", &groups.join(", "))
                .replace("{last}", &last)
        };
        let title = self
            .local(if waiting {
                "Waiting on {groups}"
            } else {
                "Running {groups}"
            })
            .replace("{groups}", &groups);
        Some((waiting, title))
    }

    pub(super) fn background_label(&self, title: &str) -> String {
        let tasks = &self.panels.notices.tasks;
        let labels: Vec<_> = tasks.iter().map(|task| self.task_label(task)).collect();
        format!("{title}: {}", labels.join(", "))
    }

    /// Where a row's subagent can be opened from here.
    fn task_thread(&self, task: &Task) -> Option<TaskThread> {
        let child = task.child.as_ref()?;
        match &child.environment {
            None => Some(TaskThread::Here(child.thread.clone())),
            Some(machine) => self
                .far_thread(machine)
                .map(|_| TaskThread::Far(machine.clone(), child.thread.clone())),
        }
    }

    fn toggle_output(&mut self, id: &str, target: (String, String), cx: &mut Context<Self>) {
        if self.panels.outputs.remove(id).is_some() {
            return cx.notify();
        }
        let Some((owner, _)) = self.panel_target() else {
            return;
        };
        let (thread, item) = target;
        let call = json!({ "threadId": thread, "itemId": item });
        let rx = self.call_on(owner, Method::CommandOutput, call);
        let task = id.to_owned();
        let watch = cx.spawn(async move |this, cx| {
            loop {
                let answer = match &rx {
                    Some(rx) => rx.recv().await.ok(),
                    None => None,
                };
                let more = this.update(cx, |app, cx| {
                    let Some(output) = app.panels.outputs.get_mut(&task) else {
                        return false;
                    };
                    match &answer {
                        Some(Ok(frame)) => output.read(frame),
                        Some(Err(failure)) => {
                            output.error = Some(failure.message.clone());
                            output.running = false;
                        }
                        None => {
                            if !output.known && output.error.is_none() {
                                output.error = Some(String::new());
                            }
                            output.running = false;
                        }
                    }
                    cx.notify();
                    matches!(answer, Some(Ok(_)))
                });
                if !matches!(more, Ok(true)) {
                    return;
                }
            }
        });
        self.panels.outputs.insert(
            id.to_owned(),
            Output {
                _watch: Some(watch),
                ..Default::default()
            },
        );
        cx.notify();
    }

    fn output_view(&self, id: &str, output: &Output) -> Option<Div> {
        let p = self.settings.prefs.appearance.palette();
        let text = |text: SharedString| {
            div()
                .font_family(self.settings.prefs.appearance.mono())
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(rgb(p.muted))
                .child(text)
        };
        if output.shown.is_empty() {
            let message = match &output.error {
                Some(error) => self
                    .local("Couldn't load output: {error}")
                    .replace("{error}", error)
                    .trim_end_matches([' ', ':'])
                    .to_owned(),
                None if !output.known => self.local("Loading output…"),
                None if output.running => return None,
                None => self.local("No output."),
            };
            return Some(text(message.into()).pt(px(5.25)));
        }
        Some(
            div().pt(px(5.25)).child(
                div()
                    .id(format!("output-{id}"))
                    .max_h(px(210.))
                    .overflow_y_scroll()
                    .track_scroll(&output.scroll)
                    .pr(px(8.))
                    .when(output.truncated, |view| {
                        view.child(
                            div()
                                .pb(px(1.75))
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .text_color(rgb(p.muted))
                                .child(self.local("Earlier output not shown")),
                        )
                    })
                    .child(text(output.shown.clone())),
            ),
        )
    }

    fn task_row(&self, task: &Task, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let label = self.task_label(task);
        let target = self.task_thread(task);
        let output = task
            .output
            .clone()
            .filter(|_| target.is_none() && self.features().is_some_and(|f| f.streams_output));
        let open = self.panels.outputs.get(&task.id);
        let icon = match task.kind {
            TaskKind::Subagent => "person.2",
            TaskKind::Monitor => "clock",
            TaskKind::Command | TaskKind::Background => "terminal",
        };
        let kind = match task.kind {
            TaskKind::Subagent => "Subagent",
            TaskKind::Command => "Command",
            TaskKind::Monitor => "Monitor",
            TaskKind::Background => "Background task",
        };
        let command = task
            .command
            .clone()
            .filter(|command| command.trim() != label);
        let evidence = task.evidence.as_ref().map(|evidence| {
            let ago = feed::duration((now_ms() - evidence.at_ms).max(1_000));
            let recency = self
                .local(if evidence.quiet {
                    "No activity for {ago}"
                } else {
                    "Last activity {ago} ago"
                })
                .replace("{ago}", &ago);
            let detail = evidence
                .label
                .as_ref()
                .map(|label| format!(": {label}"))
                .unwrap_or_default();
            small(
                format!("{}{detail} · {recency}", self.local(evidence.state)),
                if evidence.quiet { p.warning } else { p.muted },
            )
        });
        let row = div()
            .id(format!("task-{}", task.id))
            .flex()
            .items_center()
            .gap(px(10.5))
            .border_b_1()
            .border_color(rgb(p.line))
            .py(px(12.25))
            .child(crate::icons::feed(icon, 15., p.muted))
            .child(
                column(0.)
                    .flex_1()
                    .child(note_text(label.clone(), p.text).font_weight(crate::MEDIUM))
                    .children(command.map(|command| {
                        div()
                            .mt(px(3.5))
                            .font_family(self.settings.prefs.appearance.mono())
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .child(command)
                    }))
                    .child(small(self.local(kind), p.muted))
                    .children(evidence),
            );
        let expanded = open.is_some();
        let row = if let Some(thread) = target {
            row.role(gpui::Role::Link)
                .aria_label(
                    self.local("Open subagent {label}")
                        .replace("{label}", &label),
                )
                .child(crate::icons::Chevron::Section { expanded: false }.render(p.tertiary))
                .active(|row| row.opacity(0.7))
                .on_click(cx.listener(move |app, _, window, cx| {
                    crate::phone::selection_tick();
                    match thread.clone() {
                        TaskThread::Here(thread) => app.open_beside(thread, label.clone(), cx),
                        TaskThread::Far(machine, thread) => {
                            app.open_far((machine, thread), label.clone(), window, cx);
                        }
                    }
                }))
        } else if let Some(output) = output {
            let id = task.id.clone();
            let wording = if expanded {
                "Hide output of {label}"
            } else {
                "Show output of {label}"
            };
            row.role(gpui::Role::Button)
                .aria_expanded(expanded)
                .aria_label(self.local(wording).replace("{label}", &label))
                .child(crate::icons::Chevron::Section { expanded }.render(p.tertiary))
                .active(|row| row.opacity(0.7))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.toggle_output(&id, output.clone(), cx);
                }))
        } else {
            row
        };
        div()
            .child(row)
            .children(open.and_then(|output| self.output_view(&task.id, output)))
    }

    pub(super) fn work_sheet(&self, cx: &Context<Self>) -> (String, Div) {
        let p = self.settings.prefs.appearance.palette();
        let tasks = &self.panels.notices.tasks;
        let sheet = column(0.)
            .relative()
            .px(px(17.5))
            .when(tasks.iter().any(|task| task.evidence.is_some()), |sheet| {
                sheet.child(self.ticking(cx))
            })
            .when(tasks.is_empty(), |sheet| {
                sheet.child(
                    note_text(self.local("Nothing running in the background."), p.muted)
                        .pt(px(21.))
                        .text_center(),
                )
            })
            .children(tasks.iter().map(|task| self.task_row(task, cx)));
        (self.local("Background work"), sheet)
    }

    pub(super) fn open_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_sheet(Content::Work, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_keeps_the_last_state_of_a_rewritten_line() {
        let mut output = Output::default();
        for (kind, text) in [
            ("replace", "\u{1b}[32mok\u{1b}[0m\r\n10%"),
            ("append", "\r55%\u{1b}]0;title\u{7}"),
            ("append", "\r100%\n"),
        ] {
            output.read(&json!({"kind": kind, "text": text, "truncated": false, "running": true}));
        }
        assert_eq!(output.shown.as_ref(), "ok\n100%");
        output.read(
            &json!({"kind": "replace", "text": "again", "truncated": true, "running": false}),
        );
        assert_eq!(output.shown.as_ref(), "again");
        assert!(output.truncated && !output.running);
    }
}
