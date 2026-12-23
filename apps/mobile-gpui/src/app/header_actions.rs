//! The buttons at the end of the open thread's header, in one shared capsule.
use super::*;
use crate::icons;
use crate::net::thread_actions::Action;
use gpui::{Div, Stateful};

const SLOT: f32 = 56.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    Git,
    Devin,
    Files,
    Agents,
    Diff,
    FileMenu,
}

impl Slot {
    /// The symbol, and its place among the glass icons in `glass.m`.
    fn icon(self) -> (&'static str, i32) {
        match self {
            Self::Git => ("point.topleft.down.curvedto.point.bottomright.up", 0),
            Self::Devin => ("desktopcomputer", 1),
            Self::Files => ("folder", 2),
            Self::Agents => ("person.2", 3),
            Self::Diff => ("ellipsis", 4),
            Self::FileMenu => ("ellipsis", 4),
        }
    }
}

pub(super) struct Capsule {
    pub(super) view: Div,
    pub(super) width: f32,
}

impl App {
    fn header_slots(&self) -> Vec<Slot> {
        let known = match &self.screen {
            Screen::Thread { id, .. } => {
                self.transcript.is_some()
                    || self
                        .thread_env()
                        .is_some_and(|env| env.rows.iter().any(|row| row.id == *id))
            }
            _ => false,
        };
        if !known {
            return vec![];
        }
        let mut slots = vec![Slot::Git];
        if self.devin_folder().is_some() {
            slots.push(Slot::Devin);
        }
        if self.thread_folder().is_some() {
            slots.push(Slot::Files);
        }
        if self.has_agents() {
            slots.push(Slot::Agents);
        }
        slots
    }

    pub(super) fn thread_folder(&self) -> Option<&str> {
        self.thread_detail()?.facts.workspace()
    }

    fn devin_folder(&self) -> Option<&str> {
        let opens = self
            .thread_env()?
            .info
            .as_ref()
            .is_some_and(|info| info.opens_devin);
        let detail = self.thread_detail().filter(|_| opens)?;
        if detail.wants_worktree {
            detail.facts.worktree.as_deref()
        } else {
            detail.facts.workspace()
        }
    }

    pub(super) fn shows_git_controls(&self) -> bool {
        self.header_slots().contains(&Slot::Git)
    }

    pub(super) fn header_capsule(&self, glass: bool, cx: &Context<Self>) -> Option<Capsule> {
        self.capsule(self.header_slots(), glass, cx)
    }

    pub(super) fn capsule(
        &self,
        slots: Vec<Slot>,
        glass: bool,
        cx: &Context<Self>,
    ) -> Option<Capsule> {
        let p = self.settings.prefs.appearance.palette();
        if slots.is_empty() {
            return None;
        }
        let width = SLOT * slots.len() as f32;
        let ink = rgb(p.text);
        let view = div()
            .debug_selector(|| "thread-actions".into())
            .relative()
            .flex_none()
            .h(px(44.))
            .flex()
            .rounded_full()
            .map(|d| {
                if glass {
                    d.child(glass::Layer::Actions { light: p.light }.element())
                } else {
                    d.bg(ink.opacity(0.125))
                        .border_1()
                        .border_color(ink.opacity(0.08))
                }
            })
            .children(
                slots
                    .into_iter()
                    .map(|slot| self.header_slot(slot, glass, cx)),
            );
        Some(Capsule { view, width })
    }

    fn header_slot(&self, slot: Slot, glass: bool, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let (id, label) = match slot {
            Slot::Git => ("thread-git", self.local("Git controls")),
            Slot::Devin => (
                "thread-devin",
                self.local("Open in {editor}").replace("{editor}", "Devin"),
            ),
            Slot::Files => ("thread-files", self.local("Open files")),
            Slot::Agents => ("thread-agents", self.local("Agents")),
            Slot::Diff => ("review-menu", self.local("Select diff")),
            Slot::FileMenu => ("file-actions", self.local("File actions")),
        };
        let enabled = slot != Slot::Devin || self.operates_thread();
        let tint = if enabled { p.label() } else { p.tertiary };
        let (symbol, index) = slot.icon();
        let button = div()
            .id(id)
            .debug_selector(move || id.into())
            .role(gpui::Role::Button)
            .aria_label(label)
            .relative()
            .flex_1()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .map(|d| {
                if glass {
                    d.child(glass::Layer::ActionIcon { index, tint }.element())
                } else {
                    d.child(icons::feed(symbol, 23., tint))
                }
            });
        match slot {
            Slot::Git => self.opens_popup(button, popup::Kind::Git, false, cx),
            Slot::Diff => self.opens_popup(button, popup::Kind::Review, false, cx),
            Slot::FileMenu => self.opens_popup(button, popup::Kind::FileActions, false, cx),
            Slot::Devin if !enabled => button,
            Slot::Devin => button.on_click(cx.listener(|app, _, _, cx| {
                if let Some(cwd) = app.devin_folder().map(str::to_owned) {
                    app.ask_thread(Action::OpenEditor { cwd }, cx);
                }
            })),
            Slot::Files => button.on_click(cx.listener(|app, _, window, cx| {
                app.open_files(window, cx);
            })),
            Slot::Agents => button.on_click(cx.listener(|app, _, window, cx| {
                app.open_thread_sheet(thread_sheet::Kind::Agents, window, cx);
            })),
        }
    }
}
