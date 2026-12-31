use super::*;
use gpui::{EntityInputHandler, Pixels, Point};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use serde_json::json;

    #[gpui::test]
    fn hardware_cut_and_menu_paste_rekey_local_file_and_keep_history(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, rx) = async_channel::unbounded();
        let path = std::env::temp_dir().join(crate::compose::new_id().unwrap());
        std::fs::write(&path, b"draft").unwrap();
        let text = "📋 [note](t3-context://v1/file/item) [log](t3-context://v1/terminal/log)";
        let (view,ref mut cx)=cx.add_window_view(|window,cx|{
            window.resize(gpui::size(px(390.),px(844.)));
            let mut app=App::new(tx,window,cx);
            let mut env=Environment::new(1,"https://example.test".into());
            env.status=Status::Connected;
            env.access=Access{read:true,operate:true,epoch:3,..Default::default()};
            let mut shell=crate::shell_model::Shell::default();
            shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"Project","workspaceRoot":"/project"}],"threads":[]}}));
            env.projects=shell.projects();
            let config=json!({"environment":{"environmentId":"env","capabilities":{"fileAttachments":{"maxUploadBytes":52428800}}},"providers":[{"instanceId":"example","enabled":true,"status":"ready","models":[{"slug":"example"}]}]});
            env.info=Some(Box::new(crate::environment_settings::Info::decode(&config)));
            env.models=crate::compose::models(&config);
            app.environments.push(env);
            app.begin_thread(1,"p".into(),cx);
            app.draft.options=Some(LaunchOptions{context:vec![json!({"version":1,"kind":"terminal","contextId":"log","label":"log","text":"test output"})],..Default::default()});
            app.draft.attachments.push(std::sync::Arc::new(crate::net::uploads::Picked{reference:Some("item".into()),path,name:"note.txt".into(),mime:"text/plain".into(),size:5,is_pasted_text:false}));
            app.input.update(cx,|input,cx|input.reset(text,cx));
            app
        });
        draw(cx);
        view.update_in(cx, |app, window, cx| {
            window.focus(&app.input.read(cx).focus_handle(cx), cx)
        });
        draw(cx);
        cx.simulate_keystrokes("cmd-a cmd-x");
        draw(cx);
        view.update(cx, |app, cx| {
            assert_eq!(app.input.read(cx).text(), "");
            assert!(app.draft.attachments.is_empty());
            assert_eq!(clipboard::last_copy().unwrap().0, text);
        });
        let position = cx.debug_bounds("message-input").unwrap().center();
        cx.simulate_event(gpui::LongPressEvent {
            phase: gpui::TouchPhase::Started,
            start_position: position,
            position,
        });
        draw(cx);
        tap(cx, "draft-paste");
        view.update(cx, |app, cx| {
            let file = &app.draft.attachments[0];
            assert_ne!(file.reference.as_deref(), Some("item"));
            assert_eq!(std::fs::read(&file.path).unwrap(), b"draft");
            let inserted = app.input.read(cx).text();
            let refs = crate::composer_context::refs(&inserted);
            assert_eq!(refs.len(), 2);
            assert_eq!(Some(refs[0].id), file.reference.as_deref());
            assert_ne!(refs[1].id, "log");
        });
        view.update_in(cx, |app, window, cx| {
            window.focus(&app.input.read(cx).focus_handle(cx), cx)
        });
        draw(cx);
        cx.simulate_keystrokes("cmd-z");
        view.update(cx, |app, cx| assert_eq!(app.input.read(cx).text(), ""));
        cx.simulate_keystrokes("cmd-shift-z");
        view.update(cx, |app, _| assert_eq!(app.draft.attachments.len(), 1));
        while let Ok((_, request)) = rx.try_recv() {
            assert!(!matches!(
                request,
                Command::Send { .. } | Command::ContextFile(_)
            ));
        }
        clipboard::forget();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edit {
    Copy,
    Cut,
    Paste,
    Plain,
    SelectAll,
    Undo,
    Redo,
}

impl Edit {
    pub(super) fn shortcut(key: &gpui::Keystroke) -> Option<Self> {
        if !key.modifiers.platform || key.modifiers.control || key.modifiers.alt {
            return None;
        }
        match (key.key.to_ascii_lowercase().as_str(), key.modifiers.shift) {
            ("c", false) => Some(Self::Copy),
            ("x", false) => Some(Self::Cut),
            ("a", false) => Some(Self::SelectAll),
            ("v", false) => Some(Self::Paste),
            ("v", true) => Some(Self::Plain),
            ("z", false) => Some(Self::Undo),
            ("z", true) => Some(Self::Redo),
            _ => None,
        }
    }
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Copy => ("draft-copy", "Copy"),
            Self::Cut => ("draft-cut", "Cut"),
            Self::Paste => ("draft-paste", "Paste"),
            Self::Plain => ("draft-plain", "Paste as plain text"),
            Self::SelectAll => ("draft-select-all", "Select all"),
            Self::Undo => ("draft-undo", "Undo"),
            Self::Redo => ("draft-redo", "Redo"),
        }
    }
}

impl App {
    fn available_edits(&self, cx: &Context<Self>) -> Vec<Edit> {
        let input = self.input.read(cx);
        let selection = input.selection();
        let mut edits = vec![];
        if !selection.is_empty() {
            edits.extend([Edit::Cut, Edit::Copy]);
        }
        edits.push(Edit::Paste);
        if selection.len() < input.text().len() {
            edits.push(Edit::SelectAll);
        }
        if self.can_undo_draft() {
            edits.push(Edit::Undo);
        }
        if self.can_redo_draft() {
            edits.push(Edit::Redo);
        }
        edits.push(Edit::Plain);
        edits
    }

    pub(super) fn perform_edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some()
            || self.draft.picking
            || self.draft_voice.is_some()
            || !self
                .composer_env()
                .is_some_and(|(env, _)| env.access.read && env.access.operate)
        {
            return;
        }
        self.draft.paste_menu = false;
        match edit {
            Edit::Copy | Edit::Cut => {
                let field = self.input.read(cx);
                let range = field.selection();
                let text = field.text();
                if let Some(selected) = text.get(range).filter(|s| !s.is_empty()) {
                    match self.copy_draft_text(selected) {
                        Ok(()) if edit == Edit::Cut => self.input.update(cx, |field, cx| {
                            field.replace_text_in_range(None, "", window, cx)
                        }),
                        Ok(()) => self.send_error = None,
                        Err(e) => self.send_error = Some(e.into()),
                    }
                }
            }
            Edit::Paste => self.pick_attachment(attachments::Source::Paste, window, cx),
            Edit::Plain => self.pick_attachment(attachments::Source::PlainText, window, cx),
            Edit::SelectAll => self
                .input
                .update(cx, |field, cx| field.select_all(window, cx)),
            Edit::Undo => self.undo_draft(window, cx),
            Edit::Redo => self.redo_draft(window, cx),
        }
        cx.notify();
    }

    pub(super) fn show_edit_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input
            .update(cx, |field, cx| field.select_word_at(position, window, cx));
        self.present_edits(position, window, cx);
    }

    fn present_edits(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(all(target_os = "ios", not(test)))]
        {
            let edits = self.available_edits(cx);
            let labels = edits
                .iter()
                .map(|e| self.local(e.label().1))
                .collect::<Vec<_>>();
            if let Some(rx) = native_menu(window, position, &labels) {
                let generation = self.draft.generation;
                let input = self.input.clone();
                let selection = input.read(cx).selection();
                let text = input.read(cx).text();
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(index) = rx.recv().await else {
                        return;
                    };
                    let Some(&edit) = edits.get(index) else {
                        return;
                    };
                    let _ = this.update_in(cx, |app, window, cx| {
                        if generation != app.draft.generation
                            || app.input != input
                            || app.draft.has_menu()
                            || input.read(cx).selection() != selection
                            || input.read(cx).text() != text
                        {
                            return;
                        }
                        app.perform_edit(edit, window, cx);
                        if edit == Edit::SelectAll {
                            app.present_edits(position, window, cx);
                        }
                    });
                })
                .detach();
                return;
            }
        }
        let _ = (position, window);
        self.draft.paste_menu = true;
        cx.notify();
    }

    /// The system's edit menu for the comment sheet's field.
    pub(in crate::app) fn show_comment_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(comment) = &self.review.comment else {
            return;
        };
        let field = comment.field.clone();
        field.update(cx, |field, cx| field.select_word_at(position, window, cx));
        #[cfg(all(target_os = "ios", not(test)))]
        self.present_comment_edits(field, position, window, cx);
    }

    #[cfg(all(target_os = "ios", not(test)))]
    fn present_comment_edits(
        &mut self,
        field: Entity<TextInput>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (text, selection) = (field.read(cx).text(), field.read(cx).selection());
        let mut edits = vec![];
        if !selection.is_empty() {
            edits.extend([Edit::Cut, Edit::Copy]);
        }
        edits.push(Edit::Paste);
        if selection.len() < text.len() {
            edits.push(Edit::SelectAll);
        }
        let labels: Vec<_> = edits.iter().map(|e| self.local(e.label().1)).collect();
        let Some(rx) = native_menu(window, position, &labels) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let Ok(index) = rx.recv().await else {
                return;
            };
            let Some(&edit) = edits.get(index) else {
                return;
            };
            let _ = this.update_in(cx, |app, window, cx| {
                let open = app.review.comment.as_ref();
                if open.is_none_or(|open| open.field != field)
                    || field.read(cx).selection() != selection
                    || field.read(cx).text() != text
                {
                    return;
                }
                match edit {
                    Edit::Copy | Edit::Cut => {
                        let copied = text.get(selection).map(|text| app.copy_draft_text(text));
                        if copied.is_some_and(|copied| copied.is_ok()) && edit == Edit::Cut {
                            field.update(cx, |field, cx| {
                                field.replace_text_in_range(None, "", window, cx)
                            });
                        }
                    }
                    Edit::SelectAll => {
                        field.update(cx, |field, cx| field.select_all(window, cx));
                        app.present_comment_edits(field, position, window, cx);
                    }
                    _ => app.pick_comment_files(attachments::Source::Paste, window, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn edit_menu(&self, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let mut actions = row().id("edit-actions").min_w_0().overflow_x_scroll();
        for edit in self.available_edits(cx) {
            let (id, label) = edit.label();
            let label = self.local(label);
            actions = actions.child(
                button(id, label.clone())
                    .flex_none()
                    .px_3()
                    .child(label)
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.perform_edit(edit, window, cx);
                        app.draft.paste_menu = edit == Edit::SelectAll;
                    })),
            );
        }
        row().rounded_full().bg(rgb(p.panel)).child(actions).child(
            button("dismiss-paste", self.local("Cancel"))
                .flex_none()
                .w(px(44.))
                .child(Icon::Close.sized_symbol("xmark", 15., p.muted))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.draft.paste_menu = false;
                    cx.notify();
                })),
        )
    }
}

#[cfg(all(target_os = "ios", not(test)))]
fn native_menu(
    window: &Window,
    point: Point<Pixels>,
    titles: &[String],
) -> Option<async_channel::Receiver<usize>> {
    use std::ffi::{CString, c_char, c_void};
    unsafe extern "C" {
        fn t3_edit_menu(
            host: *mut c_void,
            x: f32,
            y: f32,
            titles: *const *const c_char,
            count: usize,
            context: *mut c_void,
            finish: extern "C" fn(*mut c_void, usize),
        ) -> bool;
    }
    extern "C" fn finish(ctx: *mut c_void, index: usize) {
        let tx = unsafe { Box::from_raw(ctx.cast::<async_channel::Sender<usize>>()) };
        let _ = tx.try_send(index);
    }
    let host = glass::native::host(window)?;
    let labels = titles
        .iter()
        .map(|s| CString::new(s.as_bytes()))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let pointers = labels.iter().map(|s| s.as_ptr()).collect::<Vec<_>>();
    let (tx, rx) = async_channel::bounded::<usize>(1);
    let context = Box::into_raw(Box::new(tx)).cast();
    if unsafe {
        t3_edit_menu(
            host,
            point.x.into(),
            point.y.into(),
            pointers.as_ptr(),
            pointers.len(),
            context,
            finish,
        )
    } {
        Some(rx)
    } else {
        finish(context, usize::MAX);
        None
    }
}
