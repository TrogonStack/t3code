//! The sheet that moves a thread to another project, or on without one.
use super::sheet::Content;
use super::workspace::MOVE;
use super::*;

#[derive(Default)]
pub(super) struct Choice {
    scratch: bool,
    picked: Option<Destination>,
}

#[derive(Clone, Debug, PartialEq)]
enum Destination {
    Scratch,
    Project(String),
}

impl App {
    pub(super) fn open_place(
        &mut self,
        scratch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panels.workspace.error = None;
        self.panels.place = Choice {
            scratch,
            picked: scratch.then_some(Destination::Scratch),
        };
        self.open_sheet(Content::Place, window, cx);
    }

    fn place_card(
        &self,
        id: String,
        destination: Destination,
        icon: Div,
        label: String,
        path: Option<String>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let selected = self.panels.place.picked.as_ref() == Some(&destination);
        div()
            .id(id.clone())
            .debug_selector(|| id)
            .role(gpui::Role::RadioButton)
            .aria_label(label.clone())
            .aria_selected(selected)
            .flex()
            .flex_col()
            .gap(px(3.5))
            .p(px(10.5))
            .rounded(px(10.5))
            .border_1()
            .border_color(rgb(if selected { p.accent } else { p.subtle_strong }))
            .when(selected, |card| card.bg(rgb(p.subtle)))
            .child(
                div().flex().items_center().gap(px(7.)).child(icon).child(
                    body(label, p.text)
                        .flex_1()
                        .min_w_0()
                        .font_weight(crate::MEDIUM),
                ),
            )
            .children(path.map(|path| {
                small(path, p.secondary_label()).font_family(self.settings.prefs.appearance.mono())
            }))
            .on_click(cx.listener(move |app, _, _, cx| {
                if !app.busy(MOVE) {
                    app.panels.place.picked = Some(destination.clone());
                    cx.notify();
                }
            }))
    }

    fn place_cards(&self, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        let p = self.settings.prefs.appearance.palette();
        let (Some(env), Some(row)) = (self.panel_env(), self.panel_row()) else {
            return vec![];
        };
        let scratch = self.panel_project().is_some_and(|project| project.scratch);
        env.projects
            .iter()
            .filter(|project| {
                !project.scratch && (project.id != row.project_id || row.worktree.is_some())
            })
            .map(|project| {
                self.place_card(
                    format!("place-{}", project.id),
                    Destination::Project(project.id.clone()),
                    self.project_tile(env, project, 18.),
                    project.title.clone(),
                    Some(project.root.clone()),
                    cx,
                )
            })
            .chain((!scratch).then(|| {
                self.place_card(
                    "place-none".into(),
                    Destination::Scratch,
                    crate::icons::feed("text.bubble", 18., p.muted),
                    self.local("No project"),
                    None,
                    cx,
                )
            }))
            .collect()
    }

    pub(super) fn place_sheet(&self, cx: &Context<Self>) -> (String, Div) {
        let p = self.settings.prefs.appearance.palette();
        let choice = &self.panels.place;
        let busy = self.busy(MOVE);
        let enabled = !busy && self.panel_operates() && choice.picked.is_some();
        let (title, about, label) = if choice.scratch {
            (
                self.local("Continue without project"),
                self.local(
                    "This thread will continue in an empty folder. Its conversation stays here.",
                ),
                self.local("Continue"),
            )
        } else {
            (
                self.local("Move thread to project"),
                self.local(
                    "The conversation stays with the thread. Files stay in their current folder.",
                ),
                self.local("Move thread"),
            )
        };
        let current = self
            .panel_project()
            .zip(self.panel_row())
            .filter(|_| !choice.scratch)
            .map(|(project, row)| row.worktree.clone().unwrap_or_else(|| project.root.clone()));
        let button = action("move-place".into(), label, Tone::Primary, enabled, p);
        let sheet = column(14.)
            .px(px(17.5))
            .pt(px(14.))
            .child(note_text(about, p.secondary_label()))
            .children(current.map(|path| {
                column(3.5)
                    .child(body(self.local("Current folder"), p.text).font_weight(crate::MEDIUM))
                    .child(
                        small(path, p.secondary_label())
                            .font_family(self.settings.prefs.appearance.mono()),
                    )
            }))
            .when(!choice.scratch, |sheet| {
                sheet.child(column(7.).children(self.place_cards(cx)))
            })
            .children(
                self.panels
                    .workspace
                    .error
                    .clone()
                    .map(|error| refused(error, p)),
            )
            .child(self.loading(button, busy, cx).when(enabled, |button| {
                button.on_click(cx.listener(|app, _, _, cx| {
                    let target = match &app.panels.place.picked {
                        Some(Destination::Scratch) => json!({"type": "scratch"}),
                        Some(Destination::Project(id)) => {
                            json!({"type": "project", "projectId": id})
                        }
                        None => return,
                    };
                    app.move_workspace(
                        target,
                        Content::Place,
                        "Could not change the workspace.",
                        cx,
                    );
                }))
            }));
        (title, sheet)
    }

    /// Opens one of the thread's sheets over the list.
    pub(in crate::app) fn open_row_sheet(
        &mut self,
        (owner, thread): (Owner, String),
        content: RowSheet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.screen, Screen::Thread { .. }) {
            self.panels.reopened();
            self.panels.about = Some((owner, thread));
        }
        match content {
            RowSheet::Project => self.open_place(false, window, cx),
            RowSheet::Handoff => self.open_handoff(window, cx),
            RowSheet::Guest => self.open_guest_share(window, cx),
        }
    }

    pub(in crate::app) fn turn_into_project(
        &mut self,
        owner: Owner,
        thread: String,
        cx: &mut Context<Self>,
    ) {
        crate::phone::selection_tick();
        self.run(
            &format!("project-from/{owner}/{thread}"),
            (
                owner,
                Method::ProjectFromThread,
                json!({ "threadId": thread }),
            ),
            cx,
            |app, answer, window, cx| {
                if let Err(error) = answer {
                    app.complain("Could not turn thread into a project", &error, window, cx);
                }
            },
        );
    }
}
