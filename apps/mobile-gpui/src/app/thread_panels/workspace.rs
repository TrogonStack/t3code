//! What a thread offers once its workspace folder is gone: another folder, none, or a second look.
use super::sheet::Content;
use super::*;
use crate::{host_paths, input::Submit};

const CHECK: &str = "check-folder";
const MOVE: &str = "move-workspace";

#[derive(Default)]
pub(super) struct State {
    /// The run that failed over its folder, and whether that folder is back.
    check: Option<(String, bool)>,
    pub(super) folder: Option<Folder>,
    pub(super) error: Option<String>,
}

pub(super) struct Folder {
    input: Entity<TextInput>,
    typed: String,
    project: bool,
    directory: String,
    /// The folders in `directory`, or why they cannot be listed.
    listing: Option<Result<Vec<String>, String>>,
    /// The folder a tap leads to, entered once its own folders are known.
    heading: Option<String>,
}

impl App {
    /// A folder can come back on its own, so the card stands down once the machine finds it.
    pub(super) fn check_folder(&mut self, again: bool, cx: &mut Context<Self>) {
        let Some(missing) = self.panels.notices.missing.clone() else {
            self.panels.workspace.check = None;
            return;
        };
        let checked = self.panels.workspace.check.as_ref();
        if checked.is_some_and(|(key, _)| !again && *key == missing.key)
            || !self.panel_allows(|access| access.files_read)
        {
            return;
        }
        let Some((owner, _)) = self.panel_target() else {
            return;
        };
        if !again {
            self.panels.workspace.check = Some((missing.key.clone(), false));
        }
        let call = json!({ "paths": [missing.path] });
        self.run(
            CHECK,
            (owner, Method::PathMetadata, call),
            cx,
            move |app, answer, _, cx| {
                let back = match answer {
                    Ok(answer) => answer["entries"][0]["kind"] == "directory",
                    Err(_) => true,
                };
                app.panels.workspace.check = Some((missing.key, back));
                app.remeasure_tail();
                app.check_folder(false, cx);
            },
        );
    }

    pub(in crate::app) fn workspace_missing(&self) -> Option<&notices::Missing> {
        let missing = self.panels.notices.missing.as_ref()?;
        let (key, back) = self.panels.workspace.check.as_ref()?;
        (*key == missing.key && !back && self.panel_allows(|access| access.files_read))
            .then_some(missing)
    }

    pub(super) fn missing_workspace(&self, cx: &Context<Self>) -> Option<Div> {
        let missing = self.workspace_missing()?;
        let p = self.settings.prefs.appearance.palette();
        let moves = missing.movable
            && self.panel_operates()
            && self
                .features()
                .is_some_and(|features| features.moves_workspace);
        let checking = self.busy(CHECK);
        let project = missing.project;
        let button = |id: &str, label: &str, tone, enabled| {
            action(id.to_owned(), self.local(label), tone, enabled, p)
        };
        Some(
            column(7.)
                .debug_selector(|| "missing-workspace".into())
                .mb(px(7.))
                .rounded(px(14.))
                .border_1()
                .border_color(rgb(p.warning_border))
                .bg(rgb(p.warning_bg))
                .p(px(10.5))
                .child(
                    div()
                        .id("workspace-missing")
                        .role(gpui::Role::Alert)
                        .text_size(px(16.))
                        .line_height(px(23.))
                        .font_weight(crate::MEDIUM)
                        .text_color(rgb(p.warning))
                        .child(self.local("Workspace folder missing")),
                )
                .child(
                    small(missing.path.clone(), p.warning)
                        .font_family(self.settings.prefs.appearance.mono()),
                )
                .when(moves, |card| {
                    let label = if project {
                        "Change project folder"
                    } else {
                        "Choose folder"
                    };
                    card.child(
                        button("choose-folder", label, Tone::Secondary, true).on_click(
                            cx.listener(move |app, _, window, cx| {
                                app.open_folders(project, window, cx);
                            }),
                        ),
                    )
                    .child(
                        button(
                            "continue-without-project",
                            "Continue without project",
                            Tone::Secondary,
                            true,
                        )
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.panels.workspace.error = None;
                            app.open_sheet(Content::Scratch, window, cx);
                        })),
                    )
                })
                .child(
                    button(
                        "check-folder",
                        if checking {
                            "Checking…"
                        } else {
                            "Check again"
                        },
                        Tone::Text,
                        !checking,
                    )
                    .when(!checking, |button| {
                        button.on_click(cx.listener(|app, _, _, cx| app.check_folder(true, cx)))
                    }),
                ),
        )
    }

    fn move_workspace(
        &mut self,
        target: Value,
        from: Content,
        failure: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some((owner, thread)) = self.panel_target().filter(|_| self.panel_operates()) else {
            return;
        };
        self.panels.workspace.error = None;
        let call = json!({ "threadId": thread, "target": target });
        self.run(
            MOVE,
            (owner, Method::MoveWorkspace, call),
            cx,
            move |app, answer, window, cx| match answer {
                Ok(_) if app.shows_sheet(from) => app.close_sheet(window, cx),
                Ok(_) => {}
                Err(error) => {
                    app.panels.workspace.error = Some(
                        error
                            .text()
                            .map_or_else(|| app.local(failure), String::from),
                    );
                }
            },
        );
    }

    pub(super) fn scratch_sheet(&self, cx: &Context<Self>) -> (String, Div) {
        let p = self.settings.prefs.appearance.palette();
        let busy = self.busy(MOVE);
        let enabled = !busy && self.panel_operates();
        let button = action(
            "continue-scratch".into(),
            self.local("Continue"),
            Tone::Primary,
            enabled,
            p,
        );
        let sheet = column(14.)
            .px(px(17.5))
            .pt(px(14.))
            .child(note_text(
                self.local(
                    "This thread will continue in an empty folder. Its conversation stays here.",
                ),
                p.secondary_label(),
            ))
            .children(
                self.panels
                    .workspace
                    .error
                    .clone()
                    .map(|error| refused(error, p)),
            )
            .child(self.loading(button, busy, cx).when(enabled, |button| {
                button.on_click(cx.listener(|app, _, _, cx| {
                    app.move_workspace(
                        json!({"type": "scratch"}),
                        Content::Scratch,
                        "Could not change the workspace.",
                        cx,
                    );
                }))
            }));
        (self.local("Continue without project"), sheet)
    }

    fn open_folders(&mut self, project: bool, window: &mut Window, cx: &mut Context<Self>) {
        let start = host_paths::start(
            self.features()
                .map_or("", |features| &features.base_directory),
        );
        let input = cx.new(|cx| TextInput::new("~/projects/my-app", &start, cx).inline());
        cx.subscribe(&input, |app, _, _: &Edited, cx| app.folder_typed(cx))
            .detach();
        cx.subscribe(&input, |app, _, _: &Submit, cx| app.use_folder(cx))
            .detach();
        self.panels.workspace.error = None;
        self.panels.workspace.folder = Some(Folder {
            input,
            typed: start,
            project,
            directory: String::new(),
            listing: None,
            heading: None,
        });
        self.open_sheet(Content::Folder, window, cx);
        self.folder_typed(cx);
    }

    fn on_windows(&self) -> bool {
        self.features().is_some_and(|features| features.windows)
    }

    fn folder_typed(&mut self, cx: &mut Context<Self>) {
        let on_windows = self.on_windows();
        let Some(folder) = &mut self.panels.workspace.folder else {
            return;
        };
        folder.heading = None;
        let text = folder.input.read(cx).text();
        let typed = host_paths::pasted(&folder.typed, &text);
        if typed != text {
            folder.input.update(cx, |input, cx| input.reset(&typed, cx));
        }
        let directory = host_paths::query(&typed, on_windows).directory;
        folder.typed = typed;
        if directory != folder.directory {
            folder.directory = directory.clone();
            folder.listing = None;
            self.browse(directory, cx);
        }
        cx.notify();
    }

    fn browse(&mut self, directory: String, cx: &mut Context<Self>) {
        let Some((owner, _)) = self.panel_target() else {
            return;
        };
        if directory.is_empty() || !self.panel_allows(|access| access.files_read) {
            return;
        }
        let call = (owner, Method::Browse, json!({ "partialPath": directory }));
        self.run(
            &format!("browse/{directory}"),
            call,
            cx,
            move |app, answer, window, cx| {
                let listing = match answer {
                    Ok(answer) => Ok(answer["entries"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|entry| entry["name"].as_str().map(String::from))
                        .collect()),
                    Err(error) => Err(error
                        .text()
                        .map_or_else(|| app.local("An error occurred."), String::from)),
                };
                let Some(folder) = &mut app.panels.workspace.folder else {
                    return;
                };
                if folder.heading.as_ref() == Some(&directory) {
                    folder.heading = None;
                    folder.directory = directory.clone();
                    folder.typed = directory.clone();
                    folder.listing = Some(listing);
                    folder
                        .input
                        .clone()
                        .update(cx, |input, cx| input.set_text(&directory, window, cx));
                } else if folder.directory == directory {
                    folder.listing = Some(listing);
                }
            },
        );
    }

    fn enter_folder(&mut self, directory: String, cx: &mut Context<Self>) {
        if let Some(folder) = &mut self.panels.workspace.folder {
            folder.heading = Some(directory.clone());
            self.browse(directory, cx);
        }
    }

    fn use_folder(&mut self, cx: &mut Context<Self>) {
        let on_windows = self.on_windows();
        let Some(folder) = &self.panels.workspace.folder else {
            return;
        };
        if folder.heading.is_some() || self.busy(MOVE) || !self.panel_operates() {
            return;
        }
        let kind = if folder.project {
            "project-directory"
        } else {
            "directory"
        };
        match host_paths::resolve(&folder.input.read(cx).text(), on_windows) {
            Ok(path) => self.move_workspace(
                json!({"type": kind, "path": path}),
                Content::Folder,
                "An error occurred.",
                cx,
            ),
            Err(message) => {
                self.panels.workspace.error = Some(self.local(message));
                cx.notify();
            }
        }
    }

    pub(super) fn folder_sheet(&self, cx: &Context<Self>) -> (String, Div) {
        let p = self.settings.prefs.appearance.palette();
        let Some(folder) = &self.panels.workspace.folder else {
            return (String::new(), div());
        };
        let title = self.local(if folder.project {
            "Change project folder"
        } else {
            "Choose a workspace folder"
        });
        let query = host_paths::query(&folder.input.read(cx).text(), self.on_windows());
        let operates = self.panel_operates();
        let reads = self.panel_allows(|access| access.files_read);
        let busy = self.busy(MOVE);
        let enabled = operates && !busy && folder.heading.is_none();
        let button = action(
            "use-folder".into(),
            self.local("Use folder"),
            Tone::Primary,
            enabled,
            p,
        );
        let up = query
            .parent
            .clone()
            .map(|parent| ("arrow.turn.left.up", "..".to_owned(), parent));
        let names = match &folder.listing {
            Some(Ok(names)) => host_paths::rank(names, &query.filter),
            _ => Vec::new(),
        };
        let rows: Vec<_> = up
            .into_iter()
            .chain(names.into_iter().map(|name| {
                (
                    "folder",
                    name.to_owned(),
                    host_paths::inside(&query.directory, name),
                )
            }))
            .enumerate()
            .map(|(index, (icon, name, leads))| self.folder_row(icon, name, leads, index == 0, cx))
            .collect();
        let pending = reads && folder.listing.is_none() && !query.directory.is_empty();
        let refusal = match &folder.listing {
            Some(Err(error)) => Some(error.clone()),
            _ if !reads => Some(self.local("This connection cannot browse host folders.")),
            _ => None,
        };
        let sheet = column(10.5)
            .px(px(17.5))
            .pt(px(14.))
            .children(
                self.panels
                    .workspace
                    .error
                    .clone()
                    .map(|error| banner(error, p)),
            )
            .when(!operates, |sheet| {
                sheet.child(banner(
                    self.local("This connection cannot change threads."),
                    p,
                ))
            })
            .children(
                self.panel_env()
                    .map(|env| note_text(draft::machine_name(env), p.secondary_label())),
            )
            .child(
                entry(
                    "folder-path",
                    self.local("Folder path"),
                    &folder.input,
                    None,
                    false,
                    p,
                )
                .rounded(px(24.))
                .px(px(14.)),
            )
            .child(self.loading(button, busy, cx).when(enabled, |button| {
                button.on_click(cx.listener(|app, _, _, cx| app.use_folder(cx)))
            }))
            .child(self.eyebrow(self.local("Browse folders"), cx).px(px(3.5)))
            .children(refusal.map(|message| banner(message, p)))
            .child(group(rows, p).when(pending, |list| {
                list.child(
                    div()
                        .py(px(17.5))
                        .flex()
                        .justify_center()
                        .child(self.spinner(20., p.muted, cx)),
                )
            }));
        (title, sheet)
    }

    fn folder_row(
        &self,
        icon: &'static str,
        name: String,
        leads: String,
        first: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let id = format!("folder-{name}");
        div()
            .id(id.clone())
            .debug_selector(|| id)
            .role(gpui::Role::Button)
            .aria_label(name.clone())
            .px(px(12.25))
            .py(px(8.75))
            .flex()
            .items_center()
            .gap(px(10.5))
            .when(!first, |row| row.border_t_1().border_color(rgb(p.line)))
            .active(|row| row.opacity(0.7))
            .child(
                div()
                    .size(px(24.5))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::icons::feed(icon, 17., p.muted)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(16.))
                    .line_height(px(22.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(p.text))
                    .child(name),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                app.enter_folder(leads.clone(), cx);
                cx.notify();
            }))
    }
}

fn banner(message: String, p: Palette) -> Div {
    refused(message, p)
        .rounded(px(14.))
        .border_1()
        .border_color(rgb(p.danger_border))
        .bg(rgb(p.danger_bg))
        .px(px(12.25))
        .py(px(10.5))
}
