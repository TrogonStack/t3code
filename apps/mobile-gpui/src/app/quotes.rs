use super::context_sheet::{Part, selectable};
use super::*;
use crate::icons;
use crate::quote::{self, MAX_COMMENT, MAX_TEXT, Quote};
use crate::thread::Entry;
use gpui::{AnyElement, Bounds, Div, Pixels, Stateful, canvas};
use std::{cell::Cell, rc::Rc};

pub(super) struct Quoted {
    quote: Quote,
    /// What the draft holds, when the quote is in it.
    href: Option<String>,
    editor: Option<Editor>,
}

struct Editor {
    field: Entity<TextInput>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    too_long: Cell<bool>,
    _edits: gpui::Subscription,
}

fn replaced(text: &str, href: &str, quote: &Quote) -> Option<(std::ops::Range<usize>, String)> {
    let chips = quote::chips(text);
    let range = chips.into_iter().find(|chip| chip.id == href)?.range;
    Some((range, quote.link()))
}

impl App {
    fn may_edit_draft(&self) -> bool {
        self.pending.is_none() && !self.draft.picking && self.draft_voice.is_none()
    }

    pub(super) fn may_quote(&self) -> bool {
        matches!(self.screen, Screen::Thread { .. })
            && self.may_edit_draft()
            && !self.is_subagent()
            && !self.asks_question()
            && !self.queue.pending
    }

    /// Shows a reply to select a part of it from, which the draft can quote.
    pub(super) fn select_from_reply(
        &self,
        entry: &Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = quote::readable(&entry.text);
        let environment = self.open_environment();
        let (Screen::Thread { id, .. }, Some(environment), true) =
            (&self.screen, environment, self.may_quote())
        else {
            artifact::select_text(window, &text);
            return;
        };
        let extras = self.media.rows.get(&entry.id);
        let message = extras.and_then(|extras| extras.message.clone());
        let message = message.unwrap_or_else(|| entry.id.clone());
        let thread = id.clone();
        let selected = artifact::select_quote(window, &text, &self.local("Cite"));
        let lifetime = Rc::downgrade(&self.media.lifetime);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(range) = selected.recv().await else {
                return;
            };
            let _ = this.update_in(cx, |app, window, cx| {
                if lifetime.upgrade().is_some() {
                    let source = (&*environment, &*thread, &*message);
                    app.cite(source, &text, range, window, cx);
                }
            });
        })
        .detach();
    }

    fn open_environment(&self) -> Option<String> {
        let Screen::Thread { owner, .. } = &self.screen else {
            return None;
        };
        let env = self.environments.iter().find(|env| env.id == *owner)?;
        let info = env.info.as_ref();
        info.and_then(|info| info.environment_id.clone())
            .or_else(|| self.opened()?.environment.clone())
    }

    fn cite(
        &mut self,
        source: (&str, &str, &str),
        text: &str,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let long = range.len() > MAX_TEXT;
        let Some(quote) = Quote::select(source, text, range) else {
            return;
        };
        if long {
            let title = self.local("Quote is too long");
            let limit = self.local("Select up to {max} characters to cite.");
            self.alert_text(&title, &limit.replace("{max}", "8,000"), window, cx);
            return;
        }
        if !self.may_quote() {
            return;
        }
        let (mut draft, place) = {
            let input = self.input.read(cx);
            (input.text(), input.selection())
        };
        let before = draft.get(..place.start).unwrap_or_default();
        let gap = if before
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace())
        {
            " "
        } else {
            ""
        };
        let value = format!("{gap}{} ", quote.link());
        draft.replace_range(place.clone(), &value);
        if !quote::fits(&draft) {
            self.alert(
                "Could not add quote",
                "This quote would make the message too long to send. Shorten the draft or select less text.",
                window,
                cx,
            );
            return;
        }
        self.change_draft(&place, &value, window, cx);
        window.focus(&self.input.read(cx).focus_handle(cx), cx);
    }

    /// `drafted` is the quote as the draft holds it, which can be changed there.
    pub(super) fn open_quote(
        &mut self,
        quote: Quote,
        drafted: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = (drafted.is_some() && self.may_edit_draft()).then(|| {
            let hint = self.local("Add an optional comment…");
            let comment = quote.comment.clone().unwrap_or_default();
            let field = cx.new(|cx| {
                TextInput::new(&hint, &comment, cx)
                    .prose()
                    .multiline(px(63.), px(230.))
                    .inline()
            });
            let edits = cx.subscribe_in(&field, window, Self::comment_edited);
            Editor {
                field,
                bounds: Default::default(),
                too_long: Cell::new(false),
                _edits: edits,
            }
        });
        let title = self.local("Quote");
        let quoted = Quoted {
            quote,
            href: drafted,
            editor,
        };
        self.present_context(title.into(), vec![Part::Quote(quoted)], window, cx);
    }

    fn comment_edited(
        &mut self,
        field: &Entity<TextInput>,
        _: &Edited,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = field.read(cx).text();
        let kept = quote::first(&text, MAX_COMMENT);
        if kept.len() < text.len() {
            field.update(cx, |field, cx| field.set_text(kept, window, cx));
            return;
        }
        let draft = self.input.read(cx).text();
        let Some(quoted) = self.shown_quote() else {
            return;
        };
        let (Some(editor), Some(href)) = (&quoted.editor, &quoted.href) else {
            return;
        };
        let changed = quoted.quote.with_comment(&text);
        let too_long = changed != quoted.quote
            && replaced(&draft, href, &changed).is_some_and(|(range, link)| {
                let mut draft = draft;
                draft.replace_range(range, &link);
                !quote::fits(&draft)
            });
        editor.too_long.set(too_long);
        let edge = window.viewport_size().height - motion::bottom_inset(window, cx);
        self.reveal_in_context(editor.bounds.get().bottom() - edge);
        cx.notify();
    }

    fn shown_quote(&self) -> Option<&Quoted> {
        let parts = self.media.context.as_ref()?.parts();
        parts.iter().find_map(|part| match part {
            Part::Quote(quoted) => Some(quoted),
            _ => None,
        })
    }

    /// Keeps the comment of the quote on screen. A comment that is too long keeps its sheet open.
    pub(super) fn finish_quote(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(quoted) = self.shown_quote() else {
            return true;
        };
        let (Some(editor), Some(href)) = (&quoted.editor, quoted.href.clone()) else {
            return true;
        };
        if editor.too_long.get() {
            return false;
        }
        let changed = quoted.quote.with_comment(&editor.field.read(cx).text());
        let same = changed == quoted.quote;
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        if same || !self.may_edit_draft() {
            return true;
        }
        let draft = self.input.read(cx).text();
        match replaced(&draft, &href, &changed) {
            Some((range, link)) => self.change_draft(&range, &link, window, cx),
            None => self.alert("Could not update quote", "Try again.", window, cx),
        }
        true
    }

    fn follow_quote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(quote) = self.shown_quote().map(|quoted| quoted.quote.clone()) else {
            return;
        };
        if !self.close_context(window, cx) {
            return;
        }
        let here = matches!(&self.screen, Screen::Thread { id, .. } if *id == quote.thread)
            && self.open_environment().as_deref() == Some(&*quote.environment);
        if here {
            self.show_message(&quote.message);
            cx.notify();
            return;
        }
        let named = |env: &&Environment| {
            let info = env.info.as_ref();
            info.and_then(|info| info.environment_id.as_deref()) == Some(&*quote.environment)
        };
        let Some(env) = self.environments.iter().find(named) else {
            return;
        };
        let row = env.rows.iter().find(|row| row.id == quote.thread);
        let title = row.map(|row| row.title.clone()).unwrap_or_default();
        self.open(env.id, quote.thread, title, cx);
        self.media.jump = Some(quote.message);
    }

    pub(super) fn quote_part(&self, quoted: &Quoted, s: f32, cx: &Context<Self>) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let quote = &quoted.quote;
        let body = || {
            div()
                .min_w_0()
                .text_size(px(16. * s))
                .line_height(px(23. * s))
        };
        let (lead, trail) = (quote::lead(&quote.prefix), quote::trail(&quote.suffix));
        let place = lead.len()..lead.len() + quote.text.len();
        let words = format!("{lead}{}{trail}", quote.text);
        let medium = gpui::HighlightStyle {
            color: Some(rgb(p.text).into()),
            font_weight: Some(crate::MEDIUM),
            ..Default::default()
        };
        let words = gpui::StyledText::new(words).with_highlights([(place, medium)]);
        let card = div()
            .flex()
            .gap(px(10.5 * s))
            .rounded(px(14. * s))
            .bg(rgb(p.panel))
            .p(px(14. * s))
            .child(
                div()
                    .w(px(3.5 * s))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(p.accent)),
            )
            .child(body().flex_1().text_color(rgb(p.muted)).child(words));
        let group = || {
            div()
                .flex()
                .flex_col()
                .rounded(px(24. * s))
                .overflow_hidden()
                .bg(rgb(p.panel))
        };
        let padded = || body().px(px(14. * s)).py(px(10.5 * s));
        let comment = match (&quoted.editor, &quote.comment) {
            (Some(editor), _) => {
                let bounds = editor.bounds.clone();
                let field = padded()
                    .id("quote-comment")
                    .debug_selector(|| "quote-comment".into())
                    .relative()
                    .min_h(px(84. * s))
                    .text_color(rgb(p.text))
                    .aria_label(self.local("Comment on quote"))
                    .child(editor.field.clone())
                    .child(
                        canvas(move |place, _, _| bounds.set(place), |_, _, _, _| {})
                            .absolute()
                            .inset_0(),
                    )
                    .on_click(cx.listener(|app, _, window, cx| app.raise_context(window, cx)));
                let note = "This comment makes the message too long to send. Shorten it to save and close.";
                let note = editor.too_long.get().then(|| {
                    body()
                        .px(px(14. * s))
                        .pb(px(10.5 * s))
                        .text_color(rgb(p.muted))
                        .child(self.local(note))
                });
                Some(group().child(field).children(note))
            }
            (None, Some(comment)) => {
                Some(group().child(selectable(padded().child(comment.clone()), comment)))
            }
            (None, None) => None,
        };
        let comment = comment.map(|group| {
            div()
                .flex()
                .flex_col()
                .gap(px(7. * s))
                .child(
                    div()
                        .px(px(7. * s))
                        .text_size(px(14. * s))
                        .line_height(px(19. * s))
                        .font_weight(crate::MEDIUM)
                        .text_color(rgb(p.muted))
                        .child(self.local("Comment")),
                )
                .child(group)
        });
        let row = |id: &'static str, label: &str, color: u32, icon: Div| -> Stateful<Div> {
            let label = self.local(label);
            div()
                .id(id)
                .debug_selector(move || id.into())
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .min_h(px(49. * s))
                .px(px(14. * s))
                .py(px(10.5 * s))
                .flex()
                .items_center()
                .gap(px(10.5 * s))
                .active(|d| d.bg(rgb(p.subtle_strong)))
                .child(
                    div()
                        .size(px(21. * s))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon),
                )
                .child(body().flex_1().text_color(rgb(color)).child(label))
        };
        let size = 22. * s;
        let copied = quote.text.clone();
        let mut actions = group()
            .child(
                row(
                    "quote-source",
                    "Go to message",
                    p.text,
                    icons::feed("arrow.up.right", size, p.text),
                )
                .on_click(cx.listener(|app, _, window, cx| app.follow_quote(window, cx))),
            )
            .child(
                row(
                    "quote-copy",
                    "Copy quote",
                    p.text,
                    icons::copy(size, p.text),
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    crate::phone::selection_tick();
                    cx.write_clipboard(
                        gpui::ClipboardKind::Standard,
                        gpui::ClipboardItem::new_string(copied.clone()),
                    );
                })),
            );
        if let (Some(_), Some(href)) = (&quoted.editor, quoted.href.clone()) {
            let icon = icons::feed("trash", size, p.danger);
            let remove = cx.listener(move |app, _, window, cx| {
                app.drop_context(window, cx);
                app.input
                    .update(cx, |field, cx| field.remove_reference(&href, window, cx));
            });
            let row = row("quote-remove", "Remove from draft", p.danger, icon);
            actions = actions.child(row.on_click(remove));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(24. * s))
            .child(card)
            .children(comment)
            .child(actions)
            .into_any_element()
    }
}
