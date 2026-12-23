//! Moving the thread to a linked machine: the agent's request, the sheet and the banner.
use super::*;
use crate::net::asks::Handoff;
use crate::net::notices::Stage;
use link::{Machine, link_failure};
use sheet::Content;

const SHEET: &str = "handoff-sheet";
const CANCEL: &str = "handoff-cancel";
const ADOPT: &str = "handoff-adopt";

#[derive(Default)]
pub(super) struct Choice {
    options: Option<Vec<Target>>,
    failed: Option<String>,
    picked: Option<String>,
    access: Option<String>,
    /// The project picked on a machine, which another machine does not have.
    project: Option<(String, String)>,
    /// The machine a move was sent for.
    starting: Option<String>,
    error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Target {
    id: String,
    label: String,
    reason: Option<String>,
    choose: bool,
    projects: Option<Vec<Place>>,
}

#[derive(Clone, Debug, PartialEq)]
struct Place {
    id: String,
    title: String,
    root: String,
}

impl Target {
    fn read(value: &Value) -> Option<Self> {
        let text = |value: &Value, key: &str| value[key].as_str().map(String::from);
        Some(Self {
            id: text(value, "environmentId")?,
            label: text(value, "label")?,
            reason: text(value, "reason"),
            choose: value["projectSelectionRequired"] == true,
            projects: value["projectChoices"].as_array().map(|places| {
                places
                    .iter()
                    .filter_map(|place| {
                        Some(Place {
                            id: text(place, "id")?,
                            title: text(place, "title")?,
                            root: text(place, "workspaceRoot").unwrap_or_default(),
                        })
                    })
                    .collect()
            }),
        })
    }

    fn movable(&self) -> bool {
        self.reason.is_none() || self.choose
    }
}

/// The machine's projects: what the server offers, then what this device knows there.
fn places(offered: Option<&[Place]>, known: Vec<Place>) -> Vec<Place> {
    let mut places = offered.map(<[_]>::to_vec).unwrap_or_default();
    for place in known {
        if !places.iter().any(|offered| offered.id == place.id) {
            places.push(place);
        }
    }
    places
}

struct Plan {
    options: Vec<Target>,
    linkable: Vec<Machine>,
    picked: Option<Machine>,
    /// Set when the move links the picked machine first.
    links: bool,
    chosen: Option<Target>,
    needs_project: bool,
    places: Vec<Place>,
    place: Option<String>,
    /// The project to send, which the agent may have named.
    project: Option<String>,
}

impl App {
    fn handoff_choice(&self, item: &str) -> Option<&Choice> {
        if item == SHEET {
            return Some(&self.panels.handoff);
        }
        match &self.panels.asks.get(item)?.kind {
            asks::Kind::Handoff(choice) => Some(choice),
            _ => None,
        }
    }

    fn edit_handoff(&mut self, item: &str, cx: &mut Context<Self>, edit: impl FnOnce(&mut Choice)) {
        if item == SHEET {
            edit(&mut self.panels.handoff);
        } else if let Some(form) = self.panels.asks.get_mut(item)
            && let asks::Kind::Handoff(choice) = &mut form.kind
        {
            edit(choice);
            self.remeasure_row(item);
        }
        cx.notify();
    }

    pub(super) fn load_handoff_options(&mut self, item: &str, cx: &mut Context<Self>) {
        let Some((owner, thread)) = self.panel_target() else {
            return;
        };
        if item != SHEET {
            self.load_links(cx);
        }
        let id = item.to_owned();
        self.run(
            &format!("{item}/options"),
            (owner, Method::HandoffOptions, json!({"threadId": thread})),
            cx,
            move |app, answer, _, cx| {
                app.edit_handoff(&id, cx, |choice| match answer {
                    Ok(answer) => {
                        choice.failed = None;
                        choice.options = Some(
                            answer["options"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Target::read)
                                .collect(),
                        );
                    }
                    Err(failure) => choice.failed = failure.text().map(String::from),
                });
            },
        );
    }

    fn can_move(&self) -> bool {
        self.panel_operates() && self.features().is_some_and(|features| features.links)
    }

    /// The projects on machine `id`, and the one picked there or known to be the same repository.
    fn handoff_places(
        &self,
        choice: &Choice,
        id: &str,
        offered: Option<&[Place]>,
    ) -> (Vec<Place>, Option<String>) {
        let synced: Vec<_> = self
            .environments
            .iter()
            .filter(|env| {
                env.info
                    .as_ref()
                    .is_some_and(|info| info.environment_id.as_deref() == Some(id))
            })
            .flat_map(|env| &env.projects)
            .collect();
        let own = self
            .panel_project()
            .or_else(|| self.opened()?.project.as_ref())
            .and_then(|project| Some(&project.repository.as_ref()?.key));
        let mut same = synced.iter().filter(|project| {
            own.is_some()
                && offered.is_none()
                && project
                    .repository
                    .as_ref()
                    .map(|repository| &repository.key)
                    == own
        });
        let only = match (same.next(), same.next()) {
            (Some(project), None) => Some(project.id.clone()),
            _ => None,
        };
        let known = synced
            .iter()
            .map(|project| Place {
                id: project.id.clone(),
                title: project.title.clone(),
                root: project.root.clone(),
            })
            .collect();
        let places = places(offered, known);
        let picked = choice
            .project
            .as_ref()
            .filter(|(env, project)| env == id && places.iter().any(|place| place.id == *project))
            .map(|(_, project)| project.clone());
        (places, picked.or(only))
    }

    fn handoff_plan(&self, choice: &Choice, asked: &Handoff) -> Plan {
        let options = choice.options.clone().unwrap_or_default();
        let may_link = choice.options.is_some() && self.panel_allows(|access| access.access_write);
        let linkable: Vec<_> = if may_link {
            self.machines()
                .into_iter()
                .filter(|machine| {
                    !machine.linked
                        && machine.connected
                        && !machine.urls.is_empty()
                        && !options.iter().any(|option| option.id == machine.id)
                })
                .collect()
        } else {
            vec![]
        };
        let wanted = choice.picked.as_ref().or(asked.environment.as_ref());
        let picked = linkable
            .iter()
            .find(|machine| Some(&machine.id) == wanted)
            .cloned();
        let links = picked.as_ref().is_some_and(|machine| machine.grants);
        let chosen = options
            .iter()
            .find(|option| picked.is_none() && Some(&option.id) == wanted && option.movable())
            .cloned();
        let target = if links {
            picked.as_ref().map(|machine| machine.id.clone())
        } else {
            chosen.as_ref().map(|option| option.id.clone())
        };
        let suggested = asked
            .project
            .clone()
            .filter(|_| target.is_some() && target == asked.environment);
        let needs_project =
            suggested.is_none() && (links || chosen.as_ref().is_some_and(|option| option.choose));
        let (places, place) = match &target {
            Some(id) if needs_project => self.handoff_places(
                choice,
                id,
                chosen
                    .as_ref()
                    .and_then(|option| option.projects.as_deref()),
            ),
            _ => Default::default(),
        };
        Plan {
            options,
            linkable,
            picked,
            links,
            chosen,
            needs_project,
            project: place.clone().or(suggested),
            places,
            place,
        }
    }

    fn places_section(
        &self,
        item: &str,
        machine: &str,
        places: &[Place],
        selected: Option<&String>,
        locked: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let rows = places
            .iter()
            .enumerate()
            .map(|(index, place)| {
                let picked = (machine.to_owned(), place.id.clone());
                let item = item.to_owned();
                row(
                    Row {
                        id: format!("handoff-project-{}", place.id),
                        label: place.title.clone(),
                        note: Some(place.root.clone()).filter(|root| !root.is_empty()),
                        selected: Some(&place.id) == selected,
                        disabled: locked,
                        ..Default::default()
                    },
                    index == 0,
                    p,
                )
                .when(!locked, |row| {
                    row.on_click(cx.listener(move |app, _, _, cx| {
                        let picked = picked.clone();
                        app.edit_handoff(&item, cx, |choice| choice.project = Some(picked));
                    }))
                })
            })
            .collect();
        section(self.local("Choose a project"), rows, p)
    }

    pub(super) fn handoff_card(&self, item: &str, asked: &Handoff, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let Some(choice) = self.handoff_choice(item) else {
            return div();
        };
        let plan = self.handoff_plan(choice, asked);
        let can_move = self.can_move();
        let waiting = self.panel_waiting();
        let moving = self.busy(item);
        let decline_key = format!("{item}/decline");
        let declining = self.busy(&decline_key);
        let locked = moving || declining || !can_move;
        let status = if waiting {
            self.local(
                "A message is still waiting to send from this device. Send or discard it first.",
            )
        } else if choice.options.is_none() {
            choice
                .failed
                .clone()
                .unwrap_or_else(|| self.local("Asking linked machines…"))
        } else if plan.options.is_empty() && plan.linkable.is_empty() {
            self.local("This machine has no linked machines.")
        } else {
            self.local("It moves with its conversation and its code, uncommitted changes included. This copy becomes read-only.")
        };
        let card = ask_frame(p).child(
            column(3.5)
                .child(title(self.local("Move this thread to another machine?"), p))
                .child(small(status, p.muted)),
        );
        let card = match self.ask_error(item, p) {
            Some(error) => card.child(error),
            None => card.when(!can_move, |card| {
                card.child(small(
                    self.local(
                        "Only someone who can run agents on this machine can move it or decline.",
                    ),
                    p.muted,
                ))
            }),
        };
        let machines = plan
            .options
            .iter()
            .map(|option| {
                (
                    &option.id,
                    &option.label,
                    option.reason.clone(),
                    plan.chosen
                        .as_ref()
                        .is_some_and(|chosen| chosen.id == option.id),
                    locked || !option.movable(),
                )
            })
            .chain(plan.linkable.iter().map(|machine| {
                (
                    &machine.id,
                    &machine.label,
                    Some(self.local("Not linked yet")),
                    plan.picked
                        .as_ref()
                        .is_some_and(|picked| picked.id == machine.id),
                    locked,
                )
            }));
        let rows: Vec<_> = machines
            .enumerate()
            .map(|(index, (id, label, note, selected, disabled))| {
                let (item, picked) = (item.to_owned(), id.clone());
                row(
                    Row {
                        id: format!("handoff-machine-{id}"),
                        label: label.clone(),
                        note,
                        selected,
                        disabled,
                        ..Default::default()
                    },
                    index == 0,
                    p,
                )
                .when(!disabled, |row| {
                    row.on_click(cx.listener(move |app, _, _, cx| {
                        let picked = picked.clone();
                        app.edit_handoff(&item, cx, |choice| choice.picked = Some(picked));
                    }))
                })
            })
            .collect();
        let ready = !locked
            && !waiting
            && (plan.links || plan.chosen.is_some())
            && (!plan.needs_project || plan.project.is_some());
        let (start, access, decline) = (item.to_owned(), item.to_owned(), item.to_owned());
        let machine = plan
            .chosen
            .as_ref()
            .map(|option| &option.id)
            .or(plan.picked.as_ref().map(|machine| &machine.id));
        card.when(!rows.is_empty(), |card| {
            card.child(section(self.local("Machine"), rows, p))
        })
        .children(plan.picked.as_ref().map(|picked| {
            let copy = if plan.links {
                "This machine is not linked to {machine} yet. Moving the thread links them first, with a code this device creates there. Choose what agents here may do there."
            } else {
                "This device may not create a link on {machine}. Link it from Settings on a device that can."
            };
            small(self.local(copy).replace("{machine}", &picked.label), p.muted)
        }))
        .when(plan.links, |card| {
            let current = choice.access.as_deref().unwrap_or("approval-required");
            card.child(self.access_section(current, false, locked, cx, move |app, level, cx| {
                app.edit_handoff(&access, cx, |choice| choice.access = Some(level.to_owned()));
            }))
        })
        .children(machine.filter(|_| !plan.places.is_empty()).map(|machine| {
            self.places_section(item, machine, &plan.places, plan.place.as_ref(), locked, cx)
        }))
        .when(plan.needs_project && plan.places.is_empty(), |card| {
            let reason = plan.chosen.as_ref().and_then(|option| option.reason.clone());
            card.child(small(
                reason.unwrap_or_else(|| self.local("No project is available on this machine.")),
                p.muted,
            ))
        })
        .child({
            let label = self.local(if plan.links { "Link and move" } else { "Move" });
            let button = action("handoff-move".into(), label, Tone::Primary, ready, p);
            self.loading(button, moving, cx).when(ready, |button| {
                button.on_click(cx.listener(move |app, _, _, cx| app.accept_handoff(&start, cx)))
            })
        })
        .child({
            let label = self.local("Not now");
            let button = pill("handoff-decline", label, Tone::Text, !locked, p);
            self.loading(button, declining, cx).when(!locked, |button| {
                button.on_click(cx.listener(move |app, _, _, cx| app.decline_handoff(&decline, cx)))
            })
        })
    }

    fn decline_handoff(&mut self, item: &str, cx: &mut Context<Self>) {
        let Some((owner, _)) = self.panel_target() else {
            return;
        };
        self.fail_ask(item, None, cx);
        let payload = self.ask_payload(item, json!({}));
        let id = item.to_owned();
        self.run(
            &format!("{item}/decline"),
            (owner, Method::HandoffCancel, payload),
            cx,
            move |app, answer, _, cx| app.handoff_answered(&id, answer, cx),
        );
    }

    fn handoff_answered(&mut self, item: &str, answer: Answer, cx: &mut Context<Self>) {
        match answer {
            Ok(moved) => self.adopt_there(&moved),
            Err(failure) => {
                let error = failure.text().map_or_else(
                    || self.local("The thread could not be moved."),
                    String::from,
                );
                self.fail_ask(item, Some(error), cx);
            }
        }
    }

    /// The user moved the thread, so its agent keeps the access it had when this device may give it.
    fn adopt_there(&self, moved: &Value) {
        if moved["state"] != "departed" {
            return;
        }
        let there = self.environments.iter().find(|env| {
            env.info
                .as_ref()
                .and_then(|info| info.environment_id.as_deref())
                .is_some_and(|id| moved["environmentId"] == id)
        });
        if let Some(env) = there {
            self.call_on(
                env.id,
                Method::HandoffAdopt,
                json!({"threadId": moved["threadId"]}),
            );
        }
    }

    fn accept_handoff(&mut self, item: &str, cx: &mut Context<Self>) {
        let Some(crate::net::asks::Body::Handoff(asked)) =
            self.panels.asks.get(item).map(|form| form.ask.body.clone())
        else {
            return;
        };
        let Some(choice) = self.handoff_choice(item) else {
            return;
        };
        let access = choice
            .access
            .clone()
            .unwrap_or_else(|| "approval-required".into());
        let plan = self.handoff_plan(choice, &asked);
        self.fail_ask(item, None, cx);
        match plan {
            Plan {
                picked: Some(machine),
                links: true,
                project,
                ..
            } => self.link_and_move(item, machine, access, project, cx),
            Plan {
                chosen: Some(option),
                project,
                ..
            } => self.start_handoff(item, &option.id, project, cx),
            _ => {}
        }
    }

    fn start_handoff(
        &mut self,
        item: &str,
        machine: &str,
        project: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some((owner, _)) = self.panel_target() else {
            return;
        };
        let mut payload = self.ask_payload(item, json!({"environmentId": machine}));
        if let Some(project) = project {
            payload["projectId"] = json!(project);
        }
        let id = item.to_owned();
        self.run(
            item,
            (owner, Method::HandoffStart, payload),
            cx,
            move |app, answer, _, cx| app.handoff_answered(&id, answer, cx),
        );
    }

    fn link_and_move(
        &mut self,
        item: &str,
        machine: Machine,
        access: String,
        project: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let id = item.to_owned();
        let request = json!({"access": access});
        self.run(
            item,
            (machine.owner, Method::PairingCode, request),
            cx,
            move |app, code, _, cx| {
                let linked = match (code, app.panel_target(), machine.urls.split_first()) {
                    (Ok(code), Some((owner, _)), Some((url, others))) => {
                        let mut payload = json!({
                            "url": url,
                            "pairingCode": code,
                            "access": access,
                            "expectedEnvironmentId": machine.id,
                            "expectedLabel": machine.label,
                        });
                        if !others.is_empty() {
                            payload["alternateUrls"] = json!(others);
                        }
                        (owner, Method::Link, payload)
                    }
                    (Err(failure), ..) => {
                        let error = link_failure(app, &failure);
                        return app.fail_ask(&id, Some(error), cx);
                    }
                    _ => return,
                };
                let item = id.clone();
                app.run(&id, linked, cx, move |app, answer, _, cx| match answer {
                    Err(failure) => {
                        let error = link_failure(app, &failure);
                        app.fail_ask(&item, Some(error), cx);
                    }
                    // A message queued while the machines linked would be stranded by the move.
                    Ok(_) if app.panel_waiting() => {}
                    Ok(_) => {
                        app.load_handoff_options(&item, cx);
                        app.start_handoff(&item, &machine.id, project, cx);
                    }
                });
            },
        );
    }

    pub(in crate::app) fn open_handoff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panels.handoff = Choice::default();
        self.load_handoff_options(SHEET, cx);
        self.open_sheet(Content::Handoff, window, cx);
    }

    fn move_from_sheet(
        &mut self,
        machine: String,
        project: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some((owner, thread)) = self.panel_target() else {
            return;
        };
        if self.busy(SHEET) || self.panel_waiting() {
            return;
        }
        crate::phone::selection_tick();
        let mut payload = json!({"threadId": thread, "environmentId": machine});
        if let Some(project) = project {
            payload["projectId"] = json!(project);
        }
        self.panels.handoff.starting = Some(machine);
        self.panels.handoff.error = None;
        self.run(
            SHEET,
            (owner, Method::HandoffStart, payload),
            cx,
            |app, answer, window, cx| {
                app.panels.handoff.starting = None;
                match answer {
                    Ok(moved) => {
                        app.adopt_there(&moved);
                        if app.shows_sheet(Content::Handoff) {
                            app.close_sheet(window, cx);
                        }
                    }
                    Err(failure) => {
                        app.panels.handoff.error =
                            Some(failure.text().map_or_else(
                                || app.local("Could not move the thread."),
                                String::from,
                            ));
                    }
                }
            },
        );
    }

    pub(super) fn handoff_sheet(&self, cx: &Context<Self>) -> (String, Div) {
        let p = self.settings.prefs.appearance.palette();
        let choice = &self.panels.handoff;
        let waiting = self.panel_waiting();
        let locked = waiting || choice.starting.is_some();
        let options = choice.options.as_deref().unwrap_or_default();
        let chosen = options
            .iter()
            .find(|option| option.choose && Some(&option.id) == choice.picked.as_ref());
        let (places, place) = chosen.map_or_else(Default::default, |option| {
            self.handoff_places(choice, &option.id, option.projects.as_deref())
        });
        let empty = match &choice.options {
            None => Some(
                choice
                    .failed
                    .clone()
                    .unwrap_or_else(|| self.local("Asking linked machines…")),
            ),
            Some(options) if options.is_empty() => Some(self.local(
                "This machine has no linked machines. Link one in Settings on desktop or web.",
            )),
            _ => None,
        };
        let rows = options.iter().map(|option| {
            let disabled = locked || !option.movable();
            let label = if choice.starting.as_ref() == Some(&option.id) {
                self.local("Moving to {machine}…")
                    .replace("{machine}", &option.label)
            } else {
                option.label.clone()
            };
            let (id, choose) = (option.id.clone(), option.choose);
            div()
                .id(SharedString::from(format!("handoff-to-{}", option.id)))
                .debug_selector(|| format!("handoff-to-{}", option.id))
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .py(px(12.25))
                .border_b_1()
                .border_color(rgb(p.line))
                .child(title(label, p))
                .children(option.reason.clone().map(|reason| small(reason, p.muted)))
                .when(disabled, |row| row.opacity(0.5))
                .when(!disabled, |row| {
                    row.on_click(cx.listener(move |app, _, _, cx| {
                        if choose {
                            let id = id.clone();
                            app.edit_handoff(SHEET, cx, |choice| choice.picked = Some(id));
                        } else {
                            app.move_from_sheet(id.clone(), None, cx);
                        }
                    }))
                })
        });
        let sheet = column(0.)
            .px(px(17.5))
            .pt(px(14.))
            .child(
                body(
                    self.local("The thread moves with its conversation and its code, including commits you have not pushed and uncommitted changes. This copy becomes read-only."),
                    p.muted,
                )
                .pb(px(7.)),
            )
            .when(waiting, |sheet| {
                sheet.child(
                    note_text(self.local("A message is still waiting to send from this device. Send or discard it first."), p.danger)
                        .pt(px(7.)),
                )
            })
            .children(empty.map(|empty| note_text(empty, p.muted).pt(px(14.))))
            .children(rows)
            .children(chosen.filter(|_| !places.is_empty()).map(|option| {
                self.places_section(SHEET, &option.id, &places, place.as_ref(), locked, cx)
                    .pt(px(14.))
            }))
            .children(chosen.zip(place).map(|(option, project)| {
                let machine = option.id.clone();
                pill("handoff-sheet-move", self.local("Move"), Tone::Primary, !locked, p)
                    .mt(px(14.))
                    .when(!locked, |button| {
                        button.on_click(cx.listener(move |app, _, _, cx| {
                            app.move_from_sheet(machine.clone(), Some(project.clone()), cx)
                        }))
                    })
            }))
            .children(choice.error.clone().map(|error| note_text(error, p.danger).pt(px(10.5))));
        (self.local("Continue on another machine"), sheet)
    }

    /// Follows a moved thread to where it continues, so it reads as one thread.
    pub(in crate::app) fn follow_moved(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_none() && self.panel_target().is_some() {
            self.open_moved(cx);
        }
    }

    /// The environment and thread a moved thread continues as, when this device is connected there.
    fn moved_to(&self) -> Option<(Owner, String)> {
        let handoff = self.panels.notices.handoff.as_ref()?;
        let Stage::Departed { thread } = &handoff.stage else {
            return None;
        };
        let env = self.environments.iter().find(|env| {
            env.status == Status::Connected
                && env
                    .info
                    .as_ref()
                    .is_some_and(|info| info.environment_id.as_ref() == Some(&handoff.environment))
        })?;
        Some((env.id, thread.clone()))
    }

    fn open_moved(&mut self, cx: &mut Context<Self>) {
        if let Some((owner, thread)) = self.moved_to()
            && let Screen::Thread { title, .. } = &self.screen
        {
            self.open(owner, thread, title.clone(), cx);
        }
    }

    pub(super) fn handoff_banner(&self, cx: &Context<Self>) -> Option<Div> {
        let p = self.settings.prefs.appearance.palette();
        let frame = |heading: String, danger: bool, detail: Option<String>| {
            column(7.)
                .mx(px(10.5))
                .mb(px(7.))
                .p(px(10.5))
                .rounded(px(14.))
                .border_1()
                .border_color(tint(p.line, 0.7))
                .bg(rgb(p.bg))
                .child(
                    note_text(heading, if danger { p.danger } else { p.text })
                        .font_weight(gpui::FontWeight::BOLD),
                )
                .children(detail.map(|detail| note_text(detail, p.muted)))
        };
        let state = &self.panels.notices;
        let Some(handoff) = &state.handoff else {
            let origin = state.adopt.as_ref()?;
            let detail = self
                .local("Its agent can change only what {origin} started here and cannot use this machine's links, until you make it a normal thread.")
                .replace("{origin}", origin);
            let card = frame(
                self.local("This thread was moved here over a limited link"),
                false,
                Some(detail),
            );
            return Some(card.when(self.panel_operates(), |card| {
                let busy = self.busy(ADOPT);
                let label = self.local("Make it a normal thread");
                let button = compact("adopt-thread", label, Tone::Secondary, !busy, p);
                card.child(self.loading(button, busy, cx).when(!busy, |button| {
                    button.on_click(cx.listener(|app, _, _, cx| {
                        app.settle_handoff(
                            (ADOPT, Method::HandoffAdopt),
                            "Could not make it a normal thread",
                            cx,
                        )
                    }))
                }))
            }));
        };
        let can_move = self.can_move();
        let named = |copy: &str| self.local(copy).replace("{machine}", &handoff.label);
        Some(match &handoff.stage {
            Stage::Pending => {
                let busy = self.busy(CANCEL);
                let enabled = can_move && !busy;
                let label = self.local("Keep it here");
                let button = compact("keep-thread", label, Tone::Secondary, enabled, p);
                frame(
                    named("Moving to {machine} when this turn ends"),
                    false,
                    Some(self.local("Sending a message keeps it here instead.")),
                )
                .child(self.loading(button, busy, cx).when(enabled, |button| {
                    button.on_click(cx.listener(|app, _, _, cx| {
                        app.settle_handoff(
                            (CANCEL, Method::HandoffCancel),
                            "Could not cancel the move",
                            cx,
                        )
                    }))
                }))
            }
            Stage::Departing => frame(named("Moving to {machine}…"), false, None),
            Stage::Departed { .. } => frame(
                named("This thread continues on {machine}"),
                false,
                Some(self.local("This copy is read-only.")),
            )
            .when(self.moved_to().is_some(), |card| {
                card.child(
                    compact(
                        "open-moved",
                        named("Open on {machine}"),
                        Tone::Secondary,
                        true,
                        p,
                    )
                    .flex_row_reverse()
                    .gap(px(7.))
                    .child(crate::icons::feed("arrow.up.right", 18., p.text))
                    .on_click(cx.listener(|app, _, _, cx| app.open_moved(cx))),
                )
            }),
            Stage::Failed { error } => {
                if self.panels.dismissed.as_ref() == Some(&handoff.id) {
                    return None;
                }
                frame(
                    named("Could not move to {machine}"),
                    true,
                    Some(error.clone()).filter(|error| !error.is_empty()),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(7.))
                        .when(can_move, |buttons| {
                            buttons.child(
                                compact(
                                    "retry-handoff",
                                    self.local("Try again"),
                                    Tone::Secondary,
                                    true,
                                    p,
                                )
                                .on_click(
                                    cx.listener(|app, _, window, cx| app.open_handoff(window, cx)),
                                ),
                            )
                        })
                        .child(
                            compact(
                                "dismiss-handoff",
                                self.local("Dismiss"),
                                Tone::Text,
                                true,
                                p,
                            )
                            .on_click(cx.listener(|app, _, _, cx| app.dismiss_handoff(cx))),
                        ),
                )
            }
        })
    }

    fn settle_handoff(
        &mut self,
        (key, method): (&'static str, Method),
        failure: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some((owner, thread)) = self.panel_target() else {
            return;
        };
        self.run(
            key,
            (owner, method, json!({"threadId": thread})),
            cx,
            move |app, answer, window, cx| {
                if let Err(error) = answer {
                    app.complain(failure, &error, window, cx);
                }
            },
        );
    }

    fn dismiss_handoff(&mut self, cx: &mut Context<Self>) {
        let (Some((owner, thread)), Some(handoff)) =
            (self.panel_target(), &self.panels.notices.handoff)
        else {
            return;
        };
        let id = handoff.id.clone();
        self.call_on(
            owner,
            Method::HandoffCancel,
            json!({"threadId": thread, "handoffId": id}),
        );
        self.panels.dismissed = Some(id);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_the_server_offers_come_first_and_once() {
        let place = |id: &str, title: &str| Place {
            id: id.into(),
            title: title.into(),
            root: "/".into(),
        };
        let offered = [place("a", "Offered")];
        assert_eq!(
            places(
                Some(&offered),
                vec![place("b", "Known"), place("a", "Stale")]
            ),
            [place("a", "Offered"), place("b", "Known")]
        );
    }
}
