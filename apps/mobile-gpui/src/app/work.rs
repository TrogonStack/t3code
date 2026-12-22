use super::*;
use crate::net::transcript::{Extras, Outcome};
use appearance::Tools;
use std::collections::{HashMap, HashSet};

const THINKING: &str = "zen-thinking";

fn zen(entries: &[Entry], rows: &HashMap<String, Extras>, running: bool) -> Vec<Entry> {
    let mut answers = HashSet::new();
    let mut terminal = HashMap::new();
    let mut turn = 0;
    let mut steer = false;
    let mut candidate = None;
    let mut preview = None;
    let mut active_run = None;
    for entry in entries {
        let meta = rows.get(&entry.id);
        let run = meta.and_then(|m| m.run.as_deref());
        if run.is_some() {
            active_run = run
        }
        if let Some(id) = candidate.take()
            && entry.kind == Kind::Assistant
        {
            answers.insert(id);
        }
        match entry.kind {
            Kind::User => {
                turn += 1;
                steer = meta.is_some_and(|m| m.steer);
                preview = None;
            }
            Kind::Assistant => {
                if meta.is_some_and(|m| m.final_answer) {
                    answers.insert(&entry.id);
                }
                if !meta.is_some_and(|m| m.asynchronous) {
                    terminal.insert((run, if run.is_some() { 0 } else { turn }), &entry.id);
                    if steer {
                        candidate = Some(&entry.id);
                        steer = false;
                    }
                }
                preview = Some(entry);
            }
            _ => {}
        }
    }
    for ((run, n), id) in terminal {
        if !running || run != active_run || (run.is_none() && n != turn) {
            answers.insert(id);
        }
    }
    let mut visible: Vec<_> = entries
        .iter()
        .filter(|e| match e.kind {
            Kind::User | Kind::HtmlRender(_) => true,
            Kind::Work => false,
            Kind::Assistant => answers.contains(&e.id),
        })
        .cloned()
        .collect();
    if running && preview.is_none_or(|e| !answers.contains(&e.id)) {
        let line = preview
            .and_then(|e| e.text.lines().rev().find(|s| !s.trim().is_empty()))
            .unwrap_or_default();
        visible.push(Entry {
            id: THINKING.into(),
            kind: Kind::Work,
            text: line.chars().take(160).collect::<String>().into(),
        });
    }
    visible
}

impl App {
    pub(super) fn present_entries(&mut self, mut entries: Vec<Entry>) {
        let mode = self.settings.prefs.appearance.tools;
        if mode == Tools::Zen {
            let running = self.running_turn();
            let visible = zen(&entries, &self.media.rows, running);
            self.media.zen = Some((running, entries));
            self.set_transcript(visible);
            return;
        }
        self.media.zen = None;
        entries.retain(|entry| {
            entry.kind != Kind::Work
                || mode == Tools::All
                || (mode == Tools::Failed
                    && !self
                        .media
                        .rows
                        .get(&entry.id)
                        .and_then(|m| m.work.as_ref())
                        .is_some_and(|w| w.outcome == Outcome::Success))
        });
        self.set_transcript(entries);
    }

    pub(super) fn work_row(&self, entry: &Entry, cx: &Context<Self>) -> gpui::Div {
        let p = self.settings.prefs.appearance.palette();
        let row = div()
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(rgb(p.muted));
        let Some(work) = self.media.rows.get(&entry.id).and_then(|m| m.work.as_ref()) else {
            let thinking = entry.id == THINKING;
            return row
                .min_h(px(28.))
                .flex()
                .items_center()
                .gap(px(6.))
                .when(thinking, |d| d.child(self.local("Thinking…")))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(entry.text.clone())),
                );
        };
        let status = match work.outcome {
            Outcome::Success => "Completed",
            Outcome::Failure => "Failed",
            Outcome::Running => "Running",
            Outcome::Cancelled => "Cancelled",
            Outcome::Unknown => "Tool",
        };
        let failed = work.outcome == Outcome::Failure;
        let id = entry.id.clone();
        let counts = (work.symbol == "square.and.pencil").then(|| work.summary.clone());
        row.child(
            div()
                .id("tool-detail")
                .role(gpui::Role::Button)
                .aria_label(format!(
                    "{} {} {}",
                    entry.text,
                    self.local(status),
                    work.summary
                ))
                .flex()
                .items_center()
                .min_h(px(28.))
                .gap(px(4.))
                .child(
                    div()
                        .w(px(21.))
                        .flex_none()
                        .child(crate::icons::Icon::Projects.sized_symbol(
                            work.symbol,
                            14.,
                            p.muted,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(entry.text.clone())),
                )
                .children(counts.map(|counts| div().flex_none().child(counts)))
                .when(failed, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_color(rgb(p.danger))
                            .child(self.local(status)),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .w(px(12.))
                        .flex()
                        .justify_end()
                        .child(crate::icons::Chevron::Disclosure.render(p.muted)),
                )
                .on_click(cx.listener(move |app, _, window, _| {
                    if let Some(w) = app.media.rows.get(&id).and_then(|m| m.work.as_ref()) {
                        let title = app
                            .transcript
                            .as_deref()
                            .unwrap_or_default()
                            .iter()
                            .find(|e| e.id == id)
                            .map_or("", |e| &*e.text);
                        artifact::select_text(
                            window,
                            &format!(
                                "{} · {} {}\n\n{}",
                                title,
                                app.local(status),
                                w.summary,
                                w.detail
                            ),
                        );
                    }
                })),
        )
    }
}

#[cfg(test)]
#[gpui::test]
fn tool_visibility_preserves_failures_and_confirmed_answers(cx: &mut gpui::TestAppContext) {
    use crate::net::transcript::Media;
    use serde_json::json;
    let (tx, _rx) = async_channel::unbounded();
    let (view, cx) = cx.add_window_view(|window, cx| App::new(tx, window, cx));
    view.update(cx,|app,_|{
        let mut entries=Vec::new();
        for (id,kind,status,phase) in [
            ("user",Kind::User,"completed",""),
            ("step",Kind::Assistant,"completed","commentary"),
            ("ok",Kind::Work,"completed",""),
            ("bad",Kind::Work,"failed",""),
            ("pending",Kind::Work,"running",""),
            ("confirmed",Kind::Assistant,"completed","final_answer"),
            ("last",Kind::Assistant,"completed",""),
        ]{
            let ty=match kind{Kind::Work=>"command_execution",Kind::User=>"user_message",_=>"assistant_message"};
            app.media.receive(Media::read(&json!({"kind":"event","event":{"type":"turn-item.updated","payload":{"type":ty,"id":id,"status":status,"phase":phase,"runId":"same"}}})).unwrap());
            entries.push(Entry{id:id.into(),kind,text:id.into()});
        }
        for (mode,expected) in [
            (Tools::Failed,vec!["user","step","bad","pending","confirmed","last"]),
            (Tools::Hidden,vec!["user","step","confirmed","last"]),
            (Tools::Zen,vec!["user","confirmed","last"])
        ]{
            app.settings.prefs.appearance.tools=mode;
            app.present_entries(entries.clone());
            assert_eq!(app.transcript.as_ref().unwrap().iter().map(|e|e.id.as_str()).collect::<Vec<_>>(),expected);
        }
        let live=zen(&entries,&app.media.rows,true);
        assert_eq!(live[1].id,"confirmed");
        assert_eq!(live[2].id,"zen-thinking");
    });
}
