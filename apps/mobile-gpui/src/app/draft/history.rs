use super::*;
use crate::{
    input::{BeforeEdit, SelectionSnapshot},
    net::uploads::Files,
};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) struct Frame {
    field: SelectionSnapshot,
    files: Files,
    records: Arc<Vec<serde_json::Value>>,
}

#[derive(Default)]
pub(super) struct History {
    undo: VecDeque<Frame>,
    redo: VecDeque<Frame>,
    typing: Option<(usize, Instant)>,
}

impl History {
    fn record(&mut self, frame: Frame, end: Option<usize>) {
        let now = Instant::now();
        let continuing = end.is_some()
            && self.typing.is_some_and(|(last, at)| {
                frame.field.range == (last..last)
                    && now.duration_since(at) < Duration::from_millis(750)
            });
        self.typing = end.map(|offset| (offset, now));
        self.redo.clear();
        if continuing {
            return;
        }
        self.undo.push_back(frame);
        // Bound the lifetime of discarded temporary files and large clipboard payloads.
        let mut attachments = std::collections::HashSet::new();
        let mut contexts = std::collections::HashSet::new();
        let mut bytes = 0;
        let mut count = 0;
        let keep = self
            .undo
            .iter()
            .rev()
            .take(64)
            .take_while(|frame| {
                for file in &frame.files {
                    if attachments.insert(Arc::as_ptr(file)) {
                        bytes += file.size;
                    }
                }
                if contexts.insert(Arc::as_ptr(&frame.records)) {
                    count += frame.records.len();
                }
                bytes <= 256 * 1024 * 1024 && count <= 200
            })
            .count()
            .max(1);
        self.undo.drain(..self.undo.len() - keep);
    }
}

impl App {
    fn history_frame(&self, field: SelectionSnapshot) -> Frame {
        let records = self
            .draft
            .options
            .as_ref()
            .map(|o| o.context.as_slice())
            .unwrap_or_default();
        let records = self
            .draft
            .history
            .undo
            .back()
            .filter(|f| f.records.as_slice() == records)
            .map(|f| f.records.clone())
            .unwrap_or_else(|| Arc::new(records.to_vec()));
        Frame {
            field,
            files: self.draft.attachments.clone(),
            records,
        }
    }

    pub(super) fn draft_frame(&self, cx: &Context<Self>) -> Frame {
        self.history_frame(self.input.read(cx).snapshot())
    }

    pub(super) fn record_draft_action(&mut self, frame: Frame) {
        self.draft.history.record(frame, None);
    }

    pub(in crate::app) fn record_field_change(&mut self, edit: &BeforeEdit) {
        if matches!(self.screen, Screen::New { .. } | Screen::Thread { .. }) {
            let frame = self.history_frame(edit.previous.clone());
            self.draft.history.record(frame, edit.typing_end);
        }
    }

    fn history_enabled(&self) -> bool {
        matches!(self.screen, Screen::New { .. } | Screen::Thread { .. })
            && !self.draft.picking
            && self.pending.is_none()
            && self.draft_voice.is_none()
    }

    pub(in crate::app) fn can_undo_draft(&self) -> bool {
        self.history_enabled() && !self.draft.history.undo.is_empty()
    }
    pub(in crate::app) fn can_redo_draft(&self) -> bool {
        self.history_enabled() && !self.draft.history.redo.is_empty()
    }
    pub(in crate::app) fn undo_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_undo_draft() {
            self.move_history(false, window, cx);
        }
    }
    pub(in crate::app) fn redo_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_redo_draft() {
            self.move_history(true, window, cx);
        }
    }
    fn move_history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.draft_frame(cx);
        let history = &mut self.draft.history;
        let (source, target) = if redo {
            (&mut history.redo, &mut history.undo)
        } else {
            (&mut history.undo, &mut history.redo)
        };
        let Some(frame) = source.pop_back() else {
            return;
        };
        history.typing = None;
        target.push_back(current);
        self.draft.paste_menu = false;
        self.draft.menu = None;
        if let Some(options) = &mut self.draft.options {
            options.context = Arc::unwrap_or_clone(frame.records);
        } else if !frame.records.is_empty() {
            let mut options = match (self.draft_env(), self.model.as_ref()) {
                (Some((env, p)), Some(model)) => self.options(env, &p.id, model),
                _ => LaunchOptions::default(),
            };
            options.context = Arc::unwrap_or_clone(frame.records);
            self.draft.options = Some(options);
        }
        if self.draft.attachments.len() != frame.files.len()
            || self
                .draft
                .attachments
                .iter()
                .zip(&frame.files)
                .any(|(a, b)| !Arc::ptr_eq(a, b))
        {
            self.draft.attachments = frame.files;
            self.draft.thumbnails.clear();
            self.load_thumbnails(0, cx);
            self.sync_draft_uploads();
        }
        self.input
            .update(cx, |input, cx| input.restore(frame.field, window, cx));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::EntityInputHandler;

    #[gpui::test]
    fn rich_cut_undo_redo_restores_selection_and_files_and_stays_in_draft(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, _rx) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut app = App::new(tx, window, cx);
            app.screen = Screen::New {
                owner: 1,
                project: "p".into(),
            };
            app.reset_input(cx);
            app
        });
        let text = "😀 [doc.txt](t3-context://v1/file/a) [log](t3-context://v1/terminal/b)";
        view.update_in(cx, |app, window, cx| {
            app.draft
                .attachments
                .push(Arc::new(crate::net::uploads::Picked {
                    reference: Some("a".into()),
                    name: "doc.txt".into(),
                    mime: "text/plain".into(),
                    path: Default::default(),
                    size: 10,
                    is_pasted_text: false,
                }));
            app.draft.options = Some(LaunchOptions {
                context: vec![serde_json::json!({"kind":"terminal","contextId":"b","text":"line"})],
                ..Default::default()
            });
            app.input.update(cx, |input, cx| {
                input.reset(text, cx);
                input.select_all(window, cx);
                input.replace_text_in_range(None, "", window, cx);
            });
        });
        view.update_in(cx, |app, window, cx| {
            assert!(app.draft.attachments.is_empty());
            assert!(app.can_undo_draft());
            app.undo_draft(window, cx);
            assert_eq!(app.input.read(cx).text(), text);
            assert_eq!(app.input.read(cx).selection(), 0..text.len());
            assert_eq!(app.draft.attachments.len(), 1);
            assert_eq!(
                app.draft.options.as_ref().unwrap().context[0]["text"],
                "line"
            );
        });
        view.update_in(cx, |app, window, cx| {
            app.redo_draft(window, cx);
            assert!(app.input.read(cx).text().is_empty());
            assert!(app.draft.attachments.is_empty());
        });
        view.update_in(cx, |app, window, cx| {
            app.undo_draft(window, cx);
            app.input.update(cx, |input, cx| {
                input.replace_text_in_range(None, "new", window, cx)
            });
        });
        view.update(cx, |app, cx| {
            assert!(!app.can_redo_draft());
            app.reset_input(cx);
            assert!(!app.can_undo_draft());
        });
    }
}
