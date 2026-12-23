//! An agent's request to link another machine, and the sheet that answers it.
use super::*;
use crate::net::asks::{Body, Link};
use crate::thread_features::reachable;
use sheet::Content;

const BUSY: &str = "link-machine";
const PLACEHOLDER: &str = "https://machine.tailnet.ts.net";
const NO_MATCH: u8 = 4;

/// A machine this device knows that the open thread's environment could link to.
#[derive(Clone)]
pub(super) struct Machine {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) owner: Owner,
    pub(super) connected: bool,
    pub(super) linked: bool,
    /// This device may create a pairing code there.
    pub(super) grants: bool,
    pub(super) urls: Vec<String>,
}

pub(super) struct Form {
    item: String,
    choice: Option<Choice>,
    address: Entity<TextInput>,
    code: Entity<TextInput>,
    access: String,
    /// Machines that refused to create a code, so the user pastes one instead.
    refused: HashSet<String>,
    error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Choice {
    Machine(String),
    Address,
}

enum Target {
    None,
    Address,
    Machine {
        id: String,
        /// Nothing when this device does not know the machine the agent named.
        known: Option<Machine>,
    },
}

fn origin(address: &str) -> Option<String> {
    let url = url::Url::parse(address.trim()).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

/// Where a link to `address` sends its pairing code, which a username or path in it can hide.
fn destination(address: &str) -> String {
    origin(address).unwrap_or_else(|| address.trim().to_owned())
}

fn words(text: &str) -> String {
    let words = text.to_lowercase();
    let words: Vec<_> = words
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    format!(" {} ", words.join(" "))
}

/// How well a machine's name matches the agent's hint, which is often the user's own words.
fn rank(hint: &str, label: &str) -> u8 {
    let name = label.trim().to_lowercase();
    let wanted = hint.trim().to_lowercase();
    let wanted = ["my", "our", "the"]
        .iter()
        .find_map(|word| {
            wanted
                .strip_prefix(word)
                .filter(|rest| rest.starts_with(char::is_whitespace))
        })
        .map_or(wanted.as_str(), str::trim_start);
    if name == wanted {
        0
    } else if name.starts_with(wanted) {
        1
    } else if name.contains(wanted) {
        2
    } else if words(wanted).contains(&words(&name)) {
        3
    } else {
        NO_MATCH
    }
}

fn hint(link: &Link) -> Option<&str> {
    link.hint.as_deref().filter(|hint| !hint.trim().is_empty())
}

fn initial(link: &Link, ranked: &[Machine]) -> Option<Choice> {
    if let Some(id) = &link.environment {
        return Some(Choice::Machine(id.clone()));
    }
    let hint = hint(link)?;
    let best = ranked.first()?;
    (rank(hint, &best.label) < NO_MATCH).then(|| Choice::Machine(best.id.clone()))
}

/// Anything can answer at an address as any machine, so an address the agent gave is a machine
/// only where this device already reaches exactly one there.
fn target(link: &Link, choice: Option<Choice>, machines: &[Machine]) -> Target {
    let chosen = match &link.url {
        Some(url) => {
            let asked = origin(url);
            let mut reached = machines.iter().filter(|machine| {
                asked.is_some() && machine.urls.iter().any(|url| origin(url) == asked)
            });
            match (reached.next(), reached.next()) {
                (Some(machine), None) => Some(Choice::Machine(machine.id.clone())),
                _ => Some(Choice::Address),
            }
        }
        None => link.environment.clone().map(Choice::Machine).or(choice),
    };
    match chosen {
        None => Target::None,
        Some(Choice::Address) => Target::Address,
        Some(Choice::Machine(id)) => Target::Machine {
            known: machines.iter().find(|machine| machine.id == id).cloned(),
            id,
        },
    }
}

struct Plan {
    target: Target,
    name: Option<String>,
    needs_address: bool,
    mints: bool,
    existing: bool,
    ready: bool,
}

pub(super) fn link_failure(app: &App, failure: &Failure) -> String {
    let known = [
        "PeerLinkRequestError",
        "EnvironmentAuthorizationError",
        "PeerPairingCodeError",
    ];
    app.local(
        failure
            .known(&known)
            .unwrap_or("Could not answer the request. Try again."),
    )
}

impl App {
    /// Every other machine this device has, in its own order. Machines only T3 Connect knows are
    /// not here: this app does not look them up.
    pub(super) fn machines(&self) -> Vec<Machine> {
        let own = self
            .panel_env()
            .and_then(|env| env.info.as_ref()?.environment_id.clone());
        self.environments
            .iter()
            .filter_map(|env| {
                let info = env.info.as_ref()?;
                let id = info
                    .environment_id
                    .clone()
                    .filter(|id| Some(id) != own.as_ref())?;
                let connected = env.status == Status::Connected;
                let mut urls: Vec<String> = Vec::new();
                let saved = reachable(&env.base).map(|_| env.base.clone());
                for url in info.features.addresses.iter().cloned().chain(saved) {
                    if !urls.contains(&url) {
                        urls.push(url);
                    }
                }
                Some(Machine {
                    label: draft::machine_name(env),
                    owner: env.id,
                    connected,
                    linked: self.panels.linked.contains(&id),
                    grants: connected && env.access.access_write && info.features.pairing_codes,
                    urls,
                    id,
                })
            })
            .collect()
    }

    pub(super) fn load_links(&mut self, cx: &mut Context<Self>) {
        let Some((owner, _)) = self.panel_target() else {
            return;
        };
        self.run(
            "peer-links",
            (owner, Method::PeerLinks, json!({})),
            cx,
            |app, answer, _, _| {
                if let Ok(answer) = answer {
                    app.panels.linked = answer["links"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|link| link["status"] != "expired")
                        .filter_map(|link| link["environmentId"].as_str().map(String::from))
                        .collect();
                }
            },
        );
    }

    pub(super) fn linked_label(&self, link: &Link) -> String {
        let target = link
            .linked
            .clone()
            .or_else(|| link.url.as_deref().map(destination));
        let access = link.granted.as_ref().map(|granted| {
            ACCESS
                .iter()
                .find(|(access, ..)| access == granted)
                .map_or_else(|| granted.clone(), |(_, label, _)| self.local(label))
        });
        let label = match (&target, &access) {
            (None, None) => self.local("Linked a machine"),
            (Some(_), None) => self.local("Linked {target}"),
            (None, Some(_)) => self.local("Linked a machine · {access}"),
            (Some(_), Some(_)) => self.local("Linked {target} · {access}"),
        };
        label
            .replace("{access}", access.as_deref().unwrap_or_default())
            .replace("{target}", target.as_deref().unwrap_or_default())
    }

    pub(super) fn link_card(&self, item: &str, link: &Link, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let heading = match &link.url {
            None => self.local("Link a machine to this environment"),
            Some(url) => self
                .local("Link {target} to this environment")
                .replace("{target}", &destination(url)),
        };
        let card = ask_frame(p)
            .child(asks::ask_intro(heading, &link.reason, p))
            .children(self.ask_error(item, p));
        if !self.panel_allows(|access| access.access_write) {
            return card.child(small(
                self.local("Only a session that manages access here can answer this."),
                p.muted,
            ));
        }
        let declining = self.busy(item);
        let review = if link.environment.is_none() && link.url.is_none() {
            "Choose machine…"
        } else {
            "Review link…"
        };
        let (open, decline) = (item.to_owned(), item.to_owned());
        let label = self.local("Decline");
        card.child(
            action(
                "review-link".into(),
                self.local(review),
                Tone::Primary,
                !declining,
                p,
            )
            .when(!declining, |button| {
                button.on_click(
                    cx.listener(move |app, _, window, cx| app.open_link(&open, window, cx)),
                )
            }),
        )
        .child(
            div()
                .id("decline-link")
                .debug_selector(|| "decline-link".into())
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .self_end()
                .px(px(3.5))
                .py(px(3.5))
                .child(small(label, p.muted))
                .when(declining, |button| button.opacity(0.5))
                .when(!declining, |button| {
                    button
                        .on_click(cx.listener(move |app, _, _, cx| app.decline_link(&decline, cx)))
                }),
        )
    }

    fn decline_link(&mut self, item: &str, cx: &mut Context<Self>) {
        let Some((owner, _)) = self.panel_target() else {
            return;
        };
        self.fail_ask(item, None, cx);
        let payload = self.ask_payload(item, json!({"answer": {"type": "decline"}}));
        let id = item.to_owned();
        self.run(
            item,
            (owner, Method::AnswerLink, payload),
            cx,
            move |app, answer, _, cx| {
                if let Err(failure) = answer {
                    let error = link_failure(app, &failure);
                    app.fail_ask(&id, Some(error), cx);
                }
            },
        );
    }

    fn asked_link(&self, item: &str) -> Option<Link> {
        match &self.panels.asks.get(item)?.ask.body {
            Body::Link(link) => Some(link.clone()),
            _ => None,
        }
    }

    fn open_link(&mut self, item: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.asked_link(item) else {
            return;
        };
        self.load_links(cx);
        let paste = self.local("Paste the code");
        let field = |hint: &str, text: &str, cx: &mut Context<Self>| {
            let input = cx.new(|cx| TextInput::new(hint, text, cx).inline());
            cx.subscribe(&input, |_, _, _: &Edited, cx| cx.notify())
                .detach();
            input
        };
        self.panels.link = Some(Form {
            item: item.to_owned(),
            choice: None,
            address: field(PLACEHOLDER, link.url.as_deref().unwrap_or_default(), cx),
            code: field(&paste, "", cx),
            access: link.access.unwrap_or_else(|| "approval-required".into()),
            refused: HashSet::new(),
            error: None,
        });
        self.open_sheet(Content::Link, window, cx);
    }

    pub(super) fn linking(&self) -> bool {
        self.busy(BUSY)
    }

    fn ranked(&self, link: &Link) -> Vec<Machine> {
        let mut machines = self.machines();
        if let Some(hint) = hint(link) {
            machines.sort_by_key(|machine| rank(hint, &machine.label));
        }
        machines
    }

    fn link_plan(&self, form: &Form, link: &Link, machines: &[Machine], cx: &gpui::App) -> Plan {
        let choice = form.choice.clone().or_else(|| initial(link, machines));
        let target = target(link, choice, machines);
        let known = match &target {
            Target::Machine { known, .. } => known.as_ref(),
            _ => None,
        };
        let name = match (&target, known) {
            (Target::Machine { .. }, Some(machine)) => Some(machine.label.clone()),
            (Target::Machine { .. }, None) => Some(
                link.url
                    .as_deref()
                    .map_or_else(|| self.local("a machine"), destination),
            ),
            _ => link.url.as_deref().map(destination),
        };
        let chosen = !matches!(target, Target::None);
        let needs_address = chosen && known.is_none_or(|machine| machine.urls.is_empty());
        let mints = !needs_address
            && known.is_some_and(|machine| machine.grants && !form.refused.contains(&machine.id));
        let existing = known.is_some_and(|machine| machine.linked);
        let filled = |input: &Entity<TextInput>| !input.read(cx).text().trim().is_empty();
        let ready = chosen
            && (existing
                || ((!needs_address || filled(&form.address)) && (mints || filled(&form.code))));
        Plan {
            target,
            name,
            needs_address,
            mints,
            existing,
            ready,
        }
    }

    fn submit_link(&mut self, cx: &mut Context<Self>) {
        let Some((form, link)) = self
            .panels
            .link
            .as_ref()
            .and_then(|form| Some((form, self.asked_link(&form.item)?)))
        else {
            return;
        };
        let plan = self.link_plan(form, &link, &self.ranked(&link), cx);
        if !plan.ready || self.linking() {
            return;
        }
        let access = form.access.clone();
        let code = form.code.read(cx).text().trim().to_owned();
        let address = form.address.read(cx).text().trim().to_owned();
        let known = match plan.target {
            Target::Machine {
                known: Some(machine),
                ..
            } => Some(machine),
            _ => None,
        };
        if let Some(form) = &mut self.panels.link {
            form.error = None;
        }
        match known {
            Some(machine) if machine.linked => self.answer_link(
                json!({"type": "use-existing", "environmentId": machine.id}),
                cx,
            ),
            Some(machine) if plan.mints => self.run(
                BUSY,
                (
                    machine.owner,
                    Method::PairingCode,
                    json!({"access": access}),
                ),
                cx,
                move |app, answer, _, cx| match answer {
                    Ok(code) => app.answer_link(machine_answer(&machine, &access, code), cx),
                    Err(failure) => {
                        let error = link_failure(app, &failure);
                        if let Some(form) = &mut app.panels.link {
                            form.refused.insert(machine.id);
                            form.error = Some(error);
                        }
                    }
                },
            ),
            Some(machine) if !machine.urls.is_empty() => {
                self.answer_link(machine_answer(&machine, &access, json!(code)), cx)
            }
            _ => self.answer_link(
                json!({"type": "link", "urls": [address], "access": access, "pairingCode": code}),
                cx,
            ),
        }
    }

    fn answer_link(&mut self, answer: Value, cx: &mut Context<Self>) {
        let (Some((owner, _)), Some(form)) = (self.panel_target(), &self.panels.link) else {
            return;
        };
        let payload = self.ask_payload(&form.item, json!({ "answer": answer }));
        self.run(
            BUSY,
            (owner, Method::AnswerLink, payload),
            cx,
            |app, answer, window, cx| match answer {
                Ok(_) => {
                    if let Some(form) = &app.panels.link {
                        let code = form.code.clone();
                        code.update(cx, |code, cx| code.reset("", cx));
                    }
                    app.close_sheet(window, cx);
                }
                Err(failure) => {
                    let error = link_failure(app, &failure);
                    if let Some(form) = &mut app.panels.link {
                        form.error = Some(error);
                    }
                }
            },
        );
    }

    pub(super) fn link_sheet(&mut self, cx: &Context<Self>) -> (String, Div) {
        let p = self.settings.prefs.appearance.palette();
        let plain = self.local("Link a machine");
        let Some((form, link)) = self
            .panels
            .link
            .as_ref()
            .and_then(|form| Some((form, self.asked_link(&form.item)?)))
        else {
            return (plain, div());
        };
        let machines = self.ranked(&link);
        let plan = self.link_plan(form, &link, &machines, cx);
        let busy = self.linking();
        let picks = link.environment.is_none() && link.url.is_none();
        let heading = match &plan.name {
            Some(name) if !picks => self
                .local("Link {targetName}")
                .replace("{targetName}", name),
            _ => plain,
        };
        let address = form.address.read(cx).text();
        let machine_chosen = matches!(plan.target, Target::Machine { .. });
        let column = column(17.5).p(px(17.5))
            .child(
                column(3.5)
                    .child(body(self.local("Agents here can then launch, message and wait on threads there. It appears under Authorized clients in that machine's Sharing & access, where it can be revoked."), p.muted))
                    .children(link.url.clone().filter(|_| machine_chosen).map(|url| small(url, p.muted).truncate())),
            )
            .when(plan.needs_address && !plan.existing && !address.trim().is_empty(), |sheet| {
                sheet.child(
                    column(3.5)
                        .p(px(10.5))
                        .rounded(px(14.))
                        .border_1()
                        .border_color(rgb(p.warning_border))
                        .bg(rgb(p.warning_bg))
                        .child(note_text(self.local("Check this address"), p.warning).font_weight(gpui::FontWeight::BOLD))
                        .child(small(self.local("This app cannot confirm it is one of your machines. The pairing code you paste is sent there."), p.warning))
                        .child(small(destination(&address), p.warning)),
                )
            })
            .when(picks, |sheet| {
                let mut rows: Vec<_> = machines
                    .iter()
                    .enumerate()
                    .map(|(index, machine)| {
                        let selected = matches!(&plan.target, Target::Machine { id, .. } if *id == machine.id);
                        self.machine_row(machine, selected, index == 0, busy, cx)
                    })
                    .collect();
                let another = row(
                    Row {
                        id: "link-address".into(),
                        label: self.local("Another address…"),
                        note: Some(self.local("Link a machine this app does not know, by its https or Tailscale address.")),
                        selected: matches!(plan.target, Target::Address),
                        disabled: busy,
                        ..Default::default()
                    },
                    rows.is_empty(),
                    p,
                );
                rows.push(another.when(!busy, |row| {
                    row.on_click(cx.listener(|app, _, _, cx| app.choose_environment(Choice::Address, cx)))
                }));
                sheet.child(section(self.local("Machine"), rows, p))
            })
            .when(plan.needs_address && link.url.is_none(), |sheet| {
                sheet.child(
                    super::column(7.)
                        .child(entry("link-address-field", self.local("Address"), &form.address, None, busy, p))
                        .children(plan.name.as_ref().filter(|_| machine_chosen).map(|name| {
                            small(
                                self.local("This app has no address for {label} that another machine can reach. Enter its https or Tailscale address.")
                                    .replace("{label}", name),
                                p.muted,
                            )
                        })),
                )
            });
        let sheet = if plan.existing {
            column.child(body(
                self.local("This environment is already linked to {targetName}. The agent can use that link as it is; change its access in Settings → Environments.")
                    .replace("{targetName}", plan.name.as_deref().unwrap_or_default()),
                p.muted,
            ))
        } else if matches!(plan.target, Target::None) {
            column
        } else {
            let help = match &plan.name {
                None => self.local("Create a link on a machine: Settings → Sharing & access → Authorized clients → Create link, then paste its code here."),
                Some(name) => self
                    .local("Create a link on {targetName}: Settings → Sharing & access → Authorized clients → Create link, then paste its code here.")
                    .replace("{targetName}", name),
            };
            column
                .when(!plan.mints, |sheet| {
                    sheet.child(
                        super::column(7.)
                            .child(entry("link-code", self.local("Pairing code"), &form.code, None, busy, p))
                            .child(small(help, p.muted)),
                    )
                })
                .child(self.access_section(&form.access, true, busy, cx, |app, access, _| {
                    if let Some(form) = &mut app.panels.link {
                        form.access = access.to_owned();
                    }
                }))
                .child(small(
                    self.local("An agent here never gets more there than its own mode here either. Threads it starts there cannot change that environment's own threads, projects or settings."),
                    p.muted,
                ))
        };
        let label = self.local(match (busy, plan.existing) {
            (true, _) => "Linking…",
            (_, true) => "Use this link",
            _ => "Link",
        });
        let ready = plan.ready && !busy;
        let sheet = sheet
            .children(form.error.clone().map(|error| refused(error, p)))
            .child(
                action("submit-link".into(), label, Tone::Primary, ready, p)
                    .when(ready, |button| {
                        button.on_click(cx.listener(|app, _, _, cx| app.submit_link(cx)))
                    }),
            )
            .child(
                action(
                    "cancel-link".into(),
                    self.local("Cancel"),
                    Tone::Secondary,
                    !busy,
                    p,
                )
                .when(!busy, |button| {
                    button.on_click(cx.listener(|app, _, window, cx| app.close_sheet(window, cx)))
                }),
            );
        (heading, sheet)
    }

    fn choose_environment(&mut self, choice: Choice, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.panels.link {
            form.choice = Some(choice);
            form.error = None;
        }
        cx.notify();
    }

    fn machine_row(
        &self,
        machine: &Machine,
        selected: bool,
        first: bool,
        busy: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let status = if machine.linked {
            Some("Linked")
        } else {
            (!machine.connected).then_some("Not connected")
        };
        let info = self
            .environments
            .iter()
            .find(|env| env.id == machine.owner)
            .and_then(|env| env.info.as_deref());
        let choice = Choice::Machine(machine.id.clone());
        row(
            Row {
                id: format!("link-machine-{}", machine.id),
                label: machine.label.clone(),
                note: status.map(|status| self.local(status)),
                icon: Some(crate::icons::machine(info, 18., controls::ICON_MUTED)),
                selected,
                disabled: busy,
            },
            first,
            p,
        )
        .when(!busy, |row| {
            row.on_click(
                cx.listener(move |app, _, _, cx| app.choose_environment(choice.clone(), cx)),
            )
        })
    }
}

fn machine_answer(machine: &Machine, access: &str, code: Value) -> Value {
    json!({
        "type": "link",
        "environmentId": machine.id,
        "label": machine.label,
        "urls": machine.urls,
        "access": access,
        "pairingCode": code,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(id: &str, label: &str, urls: &[&str]) -> Machine {
        Machine {
            id: id.into(),
            label: label.into(),
            owner: 1,
            connected: true,
            linked: false,
            grants: true,
            urls: urls.iter().map(|url| url.to_string()).collect(),
        }
    }

    fn request(url: Option<&str>, hint: Option<&str>) -> Link {
        let value = json!({
            "id": "item", "threadId": "t", "type": "link_request", "linkStatus": "pending",
            "reason": "", "url": url, "hint": hint,
        });
        match crate::net::asks::Ask::read(&value).unwrap().body {
            Body::Link(link) => link,
            _ => unreachable!(),
        }
    }

    #[test]
    fn an_address_from_the_agent_is_a_machine_only_when_one_machine_answers_there() {
        let shared = "http://10.0.0.2:3773";
        let machines = [
            machine("a", "Studio", &["https://studio.ts.net/x"]),
            machine("b", "Box", &[shared]),
            machine("c", "Other", &[shared]),
        ];
        let at = |url| target(&request(Some(url), None), None, &machines);
        assert!(matches!(at("https://studio.ts.net"), Target::Machine { id, .. } if id == "a"));
        assert!(matches!(at(shared), Target::Address));
        assert!(matches!(at("https://elsewhere.test"), Target::Address));
        assert_eq!(
            destination("https://studio.ts.net@evil.test/x"),
            "https://evil.test"
        );
    }

    #[test]
    fn a_hint_in_the_users_words_picks_the_closest_machine() {
        assert_eq!(rank("my Studio", "studio"), 0);
        assert_eq!(rank("stu", "Studio"), 1);
        assert_eq!(rank("the box on hetzner", "Hetzner"), 3);
        assert_eq!(rank("laptop", "Studio"), NO_MATCH);
    }
}
