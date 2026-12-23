//! The sheet that moves a thread to another branch or worktree.
use super::git_overview::{footnote, list_section};
use super::thread_sheet::{Kind, Look, button, card, fit, text};
use super::*;
use crate::icons;
use crate::net::branches::{Branch, Page};
use crate::net::git_reads::Read;
use crate::net::thread_git::{Action, feature_name};
use gpui::{Div, Stateful};

#[derive(Default)]
pub(super) struct State {
    fields: Option<Fields>,
    refs: Vec<Branch>,
    next: Option<u64>,
    loaded: bool,
    loading: bool,
    /// The sheet closes once the change it asked for succeeds.
    waiting: bool,
}

struct Fields {
    name: Entity<TextInput>,
    base: Entity<TextInput>,
    worktree: Entity<TextInput>,
}

impl State {
    pub(super) fn disconnected(&mut self) {
        self.loading = false;
    }

    pub(super) fn receive(&mut self, cursor: Option<u64>, page: Option<Page>) {
        self.loading = false;
        self.loaded = true;
        let Some(page) = page else {
            return;
        };
        if cursor.is_none() {
            self.refs.clear();
        } else if cursor != self.next {
            return;
        }
        self.next = page.next_cursor;
        for branch in page.refs {
            if self.refs.iter().all(|known| known.name != branch.name) {
                self.refs.push(branch);
            }
        }
    }
}

impl App {
    pub(super) fn open_branches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.git_status().and_then(|status| status.branch.clone());
        let known = self
            .thread_detail()
            .and_then(|detail| detail.facts.branch.clone());
        let base = current.or(known).unwrap_or_else(|| "main".into());
        let mut field = |placeholder: &str, initial: &str| {
            let input = cx.new(|cx| {
                TextInput::new(placeholder, initial, cx)
                    .inline()
                    .sized(fit(16.))
            });
            cx.subscribe(&input, |_, _, _: &crate::input::Edited, cx| cx.notify())
                .detach();
            input
        };
        let fields = Fields {
            name: field("feature/mobile-polish", ""),
            base: field("main", &base),
            worktree: field("feature/mobile-thread", ""),
        };
        self.open_thread.git.branches = State {
            fields: Some(fields),
            ..Default::default()
        };
        self.load_branches(None);
        self.open_thread_sheet(Kind::GitBranches, window, cx);
    }

    fn load_branches(&mut self, cursor: Option<u64>) {
        let cwd = self.thread_folder().map(str::to_owned);
        if !self.open_thread.git.branches.loading
            && let Some(cwd) = cwd
        {
            self.open_thread.git.branches.loading = self.read_git(cwd, Read::Branches { cursor });
        }
    }

    pub(super) fn settle_branches(
        &mut self,
        key: &(Owner, String),
        ok: bool,
        cx: &mut Context<Self>,
    ) {
        let here = matches!(&self.screen, Screen::Thread { owner, id, .. }
            if *owner == key.0 && *id == key.1);
        if here
            && std::mem::take(&mut self.open_thread.git.branches.waiting)
            && ok
            && self.shows_thread_sheet(Kind::GitBranches)
        {
            self.close_thread_sheet(cx);
        }
    }

    fn move_thread(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        window.blur(cx);
        window.dismiss_virtual_keyboard();
        self.open_thread.git.branches.waiting = true;
        self.run_git(action, cx);
        self.open_thread.git.branches.waiting &= self.git_busy();
        cx.notify();
    }

    pub(super) fn branches_body(&self, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let state = &self.open_thread.git.branches;
        let changes = self.git_writes() && self.operates_thread() && !self.git_busy();
        let typed = |field: &Entity<TextInput>| field.read(cx).text().trim().to_owned();
        let body = div()
            .px(px(fit(17.5)))
            .pt(px(fit(7.)))
            .flex()
            .flex_col()
            .gap(px(fit(14.)));
        let Some(fields) = &state.fields else {
            return body;
        };
        let act = |id, label, icon, ready: bool| {
            let look = if ready { Look::Primary } else { Look::Off };
            button(id, self.local(label), Some(icon), look, p)
        };
        let (name, base, worktree) = (
            typed(&fields.name),
            typed(&fields.base),
            typed(&fields.worktree),
        );
        let can_create = changes && !name.is_empty();
        let create = act("git-create-branch", "Create & checkout", "plus", can_create).when(
            can_create,
            |button| {
                button.on_click(cx.listener(move |app, _, window, cx| {
                    app.move_thread(Action::Create(feature_name(&name)), window, cx);
                }))
            },
        );
        let can_split = changes && !base.is_empty() && !worktree.is_empty();
        let split = act(
            "git-create-worktree",
            "Create worktree",
            "square.split.2x1",
            can_split,
        )
        .when(can_split, |button| {
            button.on_click(cx.listener(move |app, _, window, cx| {
                let action = Action::Worktree {
                    base: base.clone(),
                    name: feature_name(&worktree),
                };
                app.move_thread(action, window, cx);
            }))
        });
        let footer = if !state.loaded {
            Some("Loading branches...")
        } else {
            state.refs.is_empty().then_some("No local branches found.")
        };
        let rows = state
            .refs
            .iter()
            .enumerate()
            .map(|(index, branch)| self.branch_row(index, branch, changes, cx));
        body.child(
            form(self.local("New branch"), p)
                .child(field("git-branch-name", &fields.name, p))
                .child(create),
        )
        .child(
            form(self.local("New worktree"), p)
                .child(field("git-worktree-base", &fields.base, p))
                .child(field("git-worktree-name", &fields.worktree, p))
                .child(split),
        )
        .child(
            list_section(Some(self.local("Existing branches")), p)
                .child(card(p).children(rows))
                .children(footer.map(|words| footnote(self.local(words), p).py_0())),
        )
        .children(state.next.map(|cursor| {
            let look = if state.loading {
                Look::Off
            } else {
                Look::Secondary
            };
            let icon = Some("arrow.down.circle");
            let button = button("git-branches-more", self.local("Load more"), icon, look, p);
            if state.loading {
                return button;
            }
            button.on_click(cx.listener(move |app, _, _, cx| {
                app.load_branches(Some(cursor));
                cx.notify();
            }))
        }))
    }

    fn branch_row(
        &self,
        index: usize,
        branch: &Branch,
        changes: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let own = branch.current
            || (branch.worktree.is_some() && branch.worktree.as_deref() == self.thread_folder());
        let taken = branch.worktree.is_some() && !own;
        let words = self.local(match (&branch.worktree, own, branch.is_default) {
            (Some(_), true, _) => "Checked out in this thread",
            (Some(_), false, _) => "Checked out in another worktree",
            (None, _, true) => "Default branch",
            (None, _, false) => "Local branch",
        });
        let ready = changes && !taken;
        let name = branch.name.clone();
        div()
            .id(("git-branch", index))
            .debug_selector(move || format!("git-branch-{index}"))
            .role(gpui::Role::Button)
            .aria_label(format!("{name}, {words}"))
            .aria_selected(branch.current)
            .min_h(px(fit(63.)))
            .px(px(fit(14.)))
            .py(px(fit(10.5)))
            .flex()
            .items_center()
            .gap(px(fit(10.5)))
            .when(index > 0, |d| {
                d.border_t_1().border_color(appearance::tint(p.line, 0.7))
            })
            .when(!ready, |d| d.opacity(0.45))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(fit(3.5)))
                    .child(text(16., 23., p.text).child(name.clone()))
                    .child(text(14., 19., p.muted).child(words)),
            )
            .children(branch.current.then(|| {
                div()
                    .flex_none()
                    .size(px(fit(21.)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::feed("checkmark", fit(18.), p.link))
            }))
            .when(ready, |d| {
                d.active(move |d| d.bg(rgb(p.subtle))).on_click(cx.listener(
                    move |app, _, window, cx| {
                        app.move_thread(Action::Switch(name.clone()), window, cx);
                    },
                ))
            })
    }
}

fn form(title: String, p: appearance::Palette) -> Div {
    div()
        .p(px(fit(14.)))
        .flex()
        .flex_col()
        .gap(px(fit(7.)))
        .rounded(px(fit(18.)))
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.card))
        .child(
            text(12., 16., p.muted)
                .font_weight(gpui::FontWeight::BOLD)
                .flex()
                .gap(px(0.35))
                .children(
                    title
                        .to_uppercase()
                        .chars()
                        .map(|letter| letter.to_string()),
                ),
        )
}

fn field(id: &'static str, input: &Entity<TextInput>, p: appearance::Palette) -> Div {
    text(16., 23., p.text)
        .debug_selector(move || id.into())
        .h(px(fit(47.25)))
        .px(px(fit(12.25)))
        .pt(px(4.))
        .flex()
        .items_center()
        .rounded(px(fit(18.)))
        .border_1()
        .border_color(rgb(p.input_border))
        .bg(rgb(p.card))
        .child(div().flex_1().min_w_0().child(input.clone()))
}
