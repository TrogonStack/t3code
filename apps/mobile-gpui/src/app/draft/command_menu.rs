//! The composer's `/ $ # @` popover, ported from the mobile app's
//! `use-composer-command-menu` and `ComposerCommandPopover`.
use super::*;
use crate::{
    composer_context as context,
    composer_pull_requests::{self as pulls, PullRequest},
    composer_trigger::{self as triggers, Kind as Trigger},
    net::composer_search::{Ask, Reply, Request},
    provider_commands::{Offer, Scan},
    shell_model::PullRequestState,
};
use gpui::EntityInputHandler;
use serde_json::Value;
use std::{collections::HashSet, time::Duration};
use unicode_normalization::UnicodeNormalization;

macro_rules! glyph {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../../mobile-nitro/src/ui/icons/tabler-git-",
            $name,
            ".svg"
        ))
    };
}

const MAX_RECORDS: usize = 200;
const LIST_HEIGHT: f32 = 180.;

#[derive(Default)]
pub(super) struct CommandMenu {
    trigger: Option<triggers::Trigger>,
    seen: (String, std::ops::Range<usize>),
    items: Vec<Item>,
    serial: u64,
    searching: bool,
    error: Option<String>,
    paths: Vec<Entry>,
    pulls: Pulls,
    peers: Option<(u64, HashSet<String>)>,
    scan: Scan,
    timer: Option<gpui::Task<()>>,
    scroll: gpui::ScrollHandle,
}

struct Entry {
    path: String,
    directory: bool,
}

#[derive(Default)]
struct Pulls {
    listed: Option<(String, Vec<PullRequest>)>,
    exact: Option<PullRequest>,
}

#[derive(Clone)]
enum Look {
    Symbol(&'static str),
    File(String),
    Provider(String),
    Machine(Owner),
    PullRequest(PullRequestState),
}

#[derive(Clone)]
enum Pick {
    Insert(String),
    Record(Value),
    PullRequest(PullRequest),
    Models,
    Fresh,
    Limits,
}

#[derive(Clone)]
struct Item {
    id: String,
    look: Look,
    lead: Option<String>,
    label: String,
    detail: String,
    pick: Pick,
}

fn safe(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with(['/', '\\'])
        && path.as_bytes().get(1) != Some(&b':')
        && !path.contains(['\n', '\r', '\0'])
        && !path.split(['/', '\\']).any(|part| part == "..")
}

fn parent(path: &str) -> String {
    path.rfind(['/', '\\'])
        .map(|at| path[..at].nfc().collect())
        .unwrap_or_default()
}

const HAIRLINE: f32 = 1. / 3.;

impl App {
    pub(in crate::app) fn follow_command_trigger(&mut self, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let selection = input.selection();
        let text = input.text();
        let cursor = selection.end;
        let menu = &mut self.draft.commands;
        let collapsed = selection.is_empty();
        if menu.seen.1 == selection && menu.seen.0 == text {
            return;
        }
        let edited = menu.seen.0 != text;
        let trigger = collapsed
            .then(|| triggers::detect(&text, cursor))
            .flatten()
            .filter(|_| !triggers::inside_code(&text, cursor));
        menu.seen = (text, selection);
        if edited {
            self.rescan_commands();
        }
        if self.draft.commands.trigger == trigger {
            return;
        }
        self.draft.commands.trigger = trigger;
        self.draft.commands.scroll = Default::default();
        self.search_commands(true, cx);
        cx.notify();
    }

    /// Another answer from the server may add or remove what the open popover offers.
    pub(in crate::app) fn refresh_command_menu(&mut self, owner: Owner, cx: &mut Context<Self>) {
        if self.draft.commands.trigger.is_none()
            || self.composer_env().is_none_or(|(env, _)| env.id != owner)
        {
            return;
        }
        if self.draft.commands.searching && self.draft.commands.timer.is_none() {
            self.search_commands(false, cx);
        } else {
            self.list_commands();
        }
        cx.notify();
    }

    fn command_folder(&self) -> Option<String> {
        let (_, project) = self.composer_env()?;
        self.open_row()
            .and_then(|row| row.search.folder.clone())
            .or_else(|| self.draft_worktree().map(str::to_owned))
            .or_else(|| Some(project.root.clone()))
            .filter(|folder| !folder.is_empty())
    }

    /// A folder can hold skills the server has not looked for yet.
    fn rescan_commands(&mut self) {
        let Some((env, _)) = self.composer_env() else {
            return;
        };
        let (Some(folder), Some(model)) = (self.command_folder(), self.chosen_model(env)) else {
            return;
        };
        if env.status != Status::Connected || !env.access.operate {
            return;
        }
        let (owner, epoch) = (env.id, env.access.epoch);
        let Some(provider) = self
            .environments
            .iter()
            .find(|env| env.id == owner)
            .and_then(|env| env.info.as_ref())
            .and_then(|info| {
                info.providers
                    .iter()
                    .find(|p| p.instance == model.instance_id)
            })
        else {
            return;
        };
        if self
            .draft
            .commands
            .scan
            .due(&provider.instance, &folder, &provider.offer, now_ms())
        {
            let _ = self.commands.try_send((
                owner,
                Command::ComposerSearch(Some(Request {
                    epoch,
                    serial: 0,
                    ask: Ask::Rescan {
                        instance: model.instance_id,
                        cwd: folder,
                    },
                })),
            ));
        }
    }

    fn search_commands(&mut self, debounce: bool, cx: &mut Context<Self>) {
        let menu = &mut self.draft.commands;
        menu.serial += 1;
        menu.timer = None;
        menu.error = None;
        menu.pulls.exact = None;
        let was = std::mem::take(&mut menu.searching);
        let Some(trigger) = menu.trigger.clone() else {
            menu.items.clear();
            menu.paths.clear();
            menu.pulls = Pulls::default();
            if was && let Some((env, _)) = self.composer_env() {
                let _ = self
                    .commands
                    .try_send((env.id, Command::ComposerSearch(None)));
            }
            return;
        };
        let wait = match trigger.kind {
            Trigger::Mention => 200,
            Trigger::PullRequest => 180,
            _ => 0,
        };
        let searches = match trigger.kind {
            Trigger::Mention => self
                .composer_env()
                .is_some_and(|(env, _)| env.access.files_read),
            Trigger::PullRequest => self
                .composer_env()
                .is_some_and(|(_, project)| repository(project).is_some()),
            _ => false,
        };
        if searches {
            self.draft.commands.searching = true;
            if debounce {
                self.draft.commands.timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(wait))
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.draft.commands.timer = None;
                        app.ask_commands(cx);
                    });
                }));
            } else {
                self.ask_commands(cx);
            }
        }
        if trigger.kind == Trigger::Mention && !trigger.query.trim().is_empty() {
            self.learn_peers(cx);
        }
        self.list_commands();
    }

    fn ask_commands(&mut self, cx: &mut Context<Self>) {
        let Some(trigger) = self.draft.commands.trigger.clone() else {
            return;
        };
        let Some((env, project)) = self.composer_env() else {
            return;
        };
        if env.status != Status::Connected {
            return;
        }
        let (owner, epoch, project_id) = (env.id, env.access.epoch, project.id.clone());
        let ask = match trigger.kind {
            Trigger::Mention => {
                let Some(cwd) = self.command_folder() else {
                    return;
                };
                Ask::Paths {
                    cwd,
                    query: head(trigger.query.trim(), 256),
                }
            }
            Trigger::PullRequest => {
                let query = if pulls::numeric(&trigger.query) {
                    String::new()
                } else {
                    head(&trigger.query, 200)
                };
                let listed = self.draft.commands.pulls.listed.as_ref();
                if listed.is_some_and(|(known, _)| *known == query) {
                    self.find_exact_pull(cx);
                    return;
                }
                Ask::PullRequests {
                    project: project_id,
                    query,
                }
            }
            _ => return,
        };
        self.send_ask(owner, epoch, ask);
    }

    fn send_ask(&mut self, owner: Owner, epoch: u64, ask: Ask) {
        let serial = self.draft.commands.serial;
        let request = Request { epoch, serial, ask };
        if self
            .commands
            .try_send((owner, Command::ComposerSearch(Some(request))))
            .is_err()
        {
            self.draft.commands.searching = false;
        }
    }

    /// The list holds recent pull requests only, so an older number needs its own lookup.
    fn find_exact_pull(&mut self, cx: &mut Context<Self>) {
        self.draft.commands.searching = false;
        let ask = self
            .draft
            .commands
            .trigger
            .as_ref()
            .and_then(|trigger| {
                pulls::numeric(&trigger.query)
                    .then(|| trigger.query.parse::<u64>().ok())
                    .flatten()
            })
            .filter(|number| (1..=(1 << 53) - 1).contains(number))
            .filter(|number| {
                let listed = self.draft.commands.pulls.listed.as_ref();
                !listed.is_some_and(|(_, found)| found.iter().any(|pr| pr.number == *number))
            })
            .and_then(|number| {
                let (env, project) = self.composer_env()?;
                let ask = Ask::PullRequest {
                    project: project.id.clone(),
                    repository: repository(project)?.to_owned(),
                    number,
                };
                Some((env.id, env.access.epoch, ask))
            });
        if let Some((owner, epoch, ask)) = ask {
            self.draft.commands.searching = true;
            self.send_ask(owner, epoch, ask);
        }
        self.list_commands();
        cx.notify();
    }

    fn learn_peers(&mut self, cx: &mut Context<Self>) {
        let Some((env, _)) = self.composer_env() else {
            return;
        };
        let (owner, epoch) = (env.id, env.access.epoch);
        let known = self.draft.commands.peers.as_ref();
        if env.status != Status::Connected || known.is_some_and(|(at, _)| *at == epoch) {
            return;
        }
        let (reply, names) = async_channel::bounded(1);
        if self
            .commands
            .try_send((owner, Command::ThreadPeers { epoch, reply }))
            .is_err()
        {
            return;
        }
        self.draft.commands.peers = Some((epoch, HashSet::new()));
        cx.spawn(async move |this, cx| {
            let Ok(peers) = names.recv().await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                let known = &mut app.draft.commands.peers;
                if known.as_ref().is_some_and(|(at, _)| *at == epoch) {
                    *known = Some((epoch, peers));
                    app.refresh_command_menu(owner, cx);
                }
            });
        })
        .detach();
    }

    pub(in crate::app) fn command_menu_reply(
        &mut self,
        owner: Owner,
        reply: Reply,
        cx: &mut Context<Self>,
    ) {
        if let Ask::Rescan { .. } = reply.request.ask {
            let Some(info) = self
                .environments
                .iter_mut()
                .find(|env| env.id == owner)
                .and_then(|env| env.info.as_mut())
            else {
                return;
            };
            let found = reply.result.unwrap_or_default();
            for value in found["providers"].as_array().into_iter().flatten() {
                if let Some(provider) = info
                    .providers
                    .iter_mut()
                    .find(|provider| value["instanceId"] == provider.instance.as_str())
                {
                    provider.offer = Offer::read(value);
                }
            }
            self.refresh_command_menu(owner, cx);
            return;
        }
        if reply.request.serial != self.draft.commands.serial
            || self
                .composer_env()
                .is_none_or(|(env, _)| env.id != owner || env.access.epoch != reply.request.epoch)
        {
            return;
        }
        let repository = self
            .composer_env()
            .and_then(|(_, project)| repository(project))
            .unwrap_or_default()
            .to_owned();
        let menu = &mut self.draft.commands;
        menu.searching = false;
        let result = match reply.result {
            Ok(value) => value,
            Err(error) => {
                menu.error = Some(error).filter(|error| !error.is_empty());
                self.list_commands();
                cx.notify();
                return;
            }
        };
        match reply.request.ask {
            Ask::Paths { .. } => {
                menu.paths = result["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| {
                        Some(Entry {
                            path: entry["path"].as_str().filter(|path| safe(path))?.to_owned(),
                            directory: entry["kind"] == "directory",
                        })
                    })
                    .collect();
            }
            Ask::PullRequests { project, query } => {
                let found = result["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|entry| {
                        entry["projectId"].is_null() || entry["projectId"] == project.as_str()
                    })
                    .filter_map(PullRequest::read)
                    .filter(|entry| entry.is_in(&repository))
                    .collect();
                menu.error = result["errors"][0]["message"].as_str().map(str::to_owned);
                menu.pulls.listed = Some((query, found));
                self.find_exact_pull(cx);
                return;
            }
            Ask::PullRequest { .. } => {
                menu.pulls.exact = PullRequest::read(&result).filter(|pr| pr.is_in(&repository));
            }
            Ask::Rescan { .. } => {}
        }
        self.list_commands();
        cx.notify();
    }

    fn list_commands(&mut self) {
        let items = match self.draft.commands.trigger.as_ref() {
            Some(trigger) => match trigger.kind {
                Trigger::Command => self.slash_items(trigger),
                Trigger::Skill => self.skill_items(&trigger.query),
                Trigger::Mention => self.mention_items(&trigger.query),
                Trigger::PullRequest => self.pull_items(&trigger.query),
            },
            None => vec![],
        };
        self.draft.commands.items = items;
    }

    fn command_catalog(&self) -> Option<&crate::provider_commands::Catalog> {
        let (env, _) = self.composer_env()?;
        let model = self.chosen_model(env)?;
        let provider = env
            .info
            .as_ref()?
            .providers
            .iter()
            .find(|p| p.instance == model.instance_id)?;
        Some(provider.offer.at(self.command_folder().as_deref()))
    }

    pub(in crate::app) fn may_start_fresh(&self) -> bool {
        let Some(opened) = self.opened() else {
            return false;
        };
        opened.operate
            && self.queue.edited().is_none()
            && self.queue.state.as_ref().is_none_or(|state| {
                state.requests.approvals.is_empty() && state.requests.inputs.is_empty()
            })
            && self.open_row().is_some_and(|row| row.search.ran)
            && self
                .composer_env()
                .and_then(|(env, _)| env.info.as_ref())
                .is_some_and(|info| info.fresh_context)
    }

    fn compactable(&self) -> bool {
        self.queue
            .state
            .as_ref()
            .is_none_or(|state| !state.compacting)
            && self.transcript.as_ref().is_some_and(|entries| {
                entries.iter().any(|entry| {
                    entry.kind == crate::thread::Kind::User
                        && !entry.text.trim().eq_ignore_ascii_case("/compact")
                })
            })
    }

    fn slash_items(&self, trigger: &triggers::Trigger) -> Vec<Item> {
        let query = trigger.query.to_lowercase();
        let command = |name: &str, detail: String, pick| Item {
            id: format!("command:{name}"),
            look: Look::Symbol("terminal"),
            lead: None,
            label: format!("/{name}"),
            detail,
            pick,
        };
        let mut items = Vec::new();
        if "model".contains(&query) {
            items.push(command("model", self.local("Switch model"), Pick::Models));
        }
        let Some(catalog) = self.command_catalog() else {
            return items;
        };
        if trigger.range.start == 0 {
            if self.offers_side_chat() {
                for (name, detail) in [
                    ("side", self.local("Ask a side question in a new side chat")),
                    ("btw", self.local("Same as /side")),
                ] {
                    if name.contains(&query) {
                        items.push(command(name, detail, Pick::Insert(format!("/{name} "))));
                    }
                }
            }
            let fresh = self.may_start_fresh();
            if fresh && "clear".contains(&query) {
                items.push(command(
                    "clear",
                    self.local("Start a fresh session"),
                    Pick::Fresh,
                ));
            }
            let thread = matches!(self.screen, Screen::Thread { .. });
            let codex = self
                .composer_env()
                .and_then(|(env, _)| {
                    let model = self.chosen_model(env)?;
                    let info = env.info.as_ref()?;
                    let provider = info
                        .providers
                        .iter()
                        .find(|p| p.instance == model.instance_id)?;
                    Some(provider.driver == "codex")
                })
                .unwrap_or_default();
            items.extend(
                catalog
                    .commands()
                    .filter(|offered| offered.name.to_lowercase().contains(&query))
                    .filter(|offered| match offered.name.as_str() {
                        "clear" => !fresh,
                        "compact" => self.compactable(),
                        "usage-limits" => thread || !self.limits_offered(),
                        "feedback" => thread || !codex,
                        _ => true,
                    })
                    .map(|offered| {
                        let pick = if offered.name == "usage-limits"
                            && self.limits_offered()
                            && self.draft.attachments.is_empty()
                        {
                            Pick::Limits
                        } else {
                            Pick::Insert(format!("/{} ", offered.name))
                        };
                        command(&offered.name, offered.description.clone(), pick)
                    }),
            );
        }
        items.extend(
            catalog
                .slash_skills(&trigger.query)
                .into_iter()
                .map(|skill| Item {
                    id: format!("skill:{}", skill.name),
                    look: Look::Symbol(skill.symbol),
                    lead: Some("skill:".into()),
                    label: skill.title().to_owned(),
                    detail: skill.detail().to_owned(),
                    pick: Pick::Insert(format!("${} ", skill.name)),
                }),
        );
        items
    }

    fn skill_items(&self, query: &str) -> Vec<Item> {
        let Some(catalog) = self.command_catalog() else {
            return vec![];
        };
        catalog
            .skills(query)
            .into_iter()
            .map(|skill| Item {
                id: format!("skill:{}", skill.name),
                look: Look::Symbol(skill.symbol),
                lead: None,
                label: skill.title().to_owned(),
                detail: skill.detail().to_owned(),
                pick: Pick::Insert(format!("${} ", skill.name)),
            })
            .collect()
    }

    fn mention_items(&self, query: &str) -> Vec<Item> {
        let Some((home, _)) = self.composer_env() else {
            return vec![];
        };
        let mut items = Vec::new();
        let needle = triggers::fold(query);
        if !needle.is_empty() {
            items.extend(self.thread_items(home, query));
            items.extend(self.machine_items(home, &needle));
        }
        items.extend(self.model_items(home, query));
        if !needle.is_empty() {
            items.extend(
                home.projects
                    .iter()
                    .filter(|project| {
                        !project.scratch
                            && (triggers::fold(&project.title).contains(&needle)
                                || triggers::fold(triggers::basename(&project.root))
                                    .contains(&needle))
                    })
                    .take(5)
                    .map(|project| Item {
                        id: format!("project:{}", project.id),
                        look: Look::Symbol("folder"),
                        lead: None,
                        label: project.title.clone(),
                        detail: project.root.clone(),
                        pick: Pick::Insert(format!("{} ", triggers::file_link(&project.root))),
                    }),
            );
        }
        items.extend(self.draft.commands.paths.iter().map(|entry| Item {
            id: format!("path:{}", entry.path),
            look: if entry.directory {
                Look::Symbol("folder")
            } else {
                Look::File(entry.path.clone())
            },
            lead: None,
            label: triggers::basename(&entry.path).nfc().collect(),
            detail: parent(&entry.path),
            pick: Pick::Insert(format!("{} ", triggers::file_link(&entry.path))),
        }));
        items
    }

    fn is_peer(&self, home: &Environment, environment: &str) -> bool {
        self.draft
            .commands
            .peers
            .as_ref()
            .is_some_and(|(epoch, peers)| {
                *epoch == home.access.epoch && peers.contains(environment)
            })
    }

    fn thread_items(&self, home: &Environment, query: &str) -> Vec<Item> {
        use crate::search::{Query, Subject, match_threads, order};
        let query = Query::new(query);
        if query.is_empty() {
            return vec![];
        }
        let current = match &self.screen {
            Screen::Thread { id, .. } => Some(id),
            _ => None,
        };
        let candidates: Vec<_> = self
            .environments
            .iter()
            .filter_map(|env| Some((env, env.info.as_ref()?.environment_id.as_deref()?)))
            .filter(|(env, id)| env.id == home.id || self.is_peer(home, id))
            .flat_map(|(env, id)| env.rows.iter().map(move |row| (env, id, row)))
            .filter(|(env, _, row)| {
                row.placement.delegated.is_none()
                    && row.placement.departed.is_none()
                    && !(env.id == home.id && Some(&row.id) == current)
            })
            .collect();
        let hits = match_threads(
            candidates.iter().map(|(_, _, row)| Subject {
                project: None,
                ..row.subject(None)
            }),
            &query,
            now_ms(),
        );
        order(candidates.into_iter().zip(hits))
            .into_iter()
            .take(5)
            .map(|(env, id, row)| Item {
                id: format!("thread:{id}:{}", row.id),
                look: Look::Symbol("text.bubble"),
                lead: None,
                label: row.title.clone(),
                detail: if env.id == home.id {
                    self.local("Thread")
                } else {
                    self.local("Thread on {machine}")
                        .replace("{machine}", thread_filters::name(env))
                },
                pick: Pick::Record(triggers::thread_record(id, &row.id, &row.title)),
            })
            .collect()
    }

    fn machine_items(&self, home: &Environment, needle: &str) -> Vec<Item> {
        self.environments
            .iter()
            .filter(|env| env.id != home.id)
            .filter_map(|env| Some((env, env.info.as_ref()?.environment_id.as_deref()?)))
            .filter(|(env, _)| triggers::fold(thread_filters::name(env)).contains(needle))
            .map(|(env, id)| {
                let name = thread_filters::name(env);
                Item {
                    id: format!("environment:{id}"),
                    look: Look::Machine(env.id),
                    lead: None,
                    label: name.to_owned(),
                    detail: self.local("Machine"),
                    pick: Pick::Record(triggers::machine_record(id, name)),
                }
            })
            .collect()
    }

    fn model_items(&self, home: &Environment, query: &str) -> Vec<Item> {
        let Some(info) = home.info.as_ref() else {
            return vec![];
        };
        let offered: Vec<_> = home
            .models
            .iter()
            .filter_map(|model| {
                let provider = info
                    .providers
                    .iter()
                    .find(|p| p.instance == model.instance_id && p.ready)?;
                let note = provider.models.iter().find(|note| note.slug == model.slug);
                if note.is_some_and(|note| note.legacy) {
                    return None;
                }
                let (label, name) = model
                    .label
                    .split_once(" · ")
                    .unwrap_or((&provider.name, &model.label));
                let backend = note.and_then(|note| note.backend.as_deref());
                Some((model, provider, label, name, backend))
            })
            .collect();
        let names: Vec<_> = offered
            .iter()
            .map(
                |(model, provider, label, name, backend)| triggers::ModelNames {
                    name,
                    backend: *backend,
                    driver: &provider.driver,
                    provider: label,
                    slug: &model.slug,
                },
            )
            .collect();
        triggers::rank_models(&names, query)
            .into_iter()
            .map(|at| {
                let (model, provider, label, name, backend) = &offered[at];
                Item {
                    id: format!("model:{}:{}", model.instance_id, model.slug),
                    look: Look::Provider(provider.driver.clone()),
                    lead: None,
                    label: (*name).to_owned(),
                    detail: match backend {
                        Some(backend) => format!("{label} · {backend}"),
                        None => (*label).to_owned(),
                    },
                    pick: Pick::Insert(format!("model:{}/{} ", model.instance_id, model.slug)),
                }
            })
            .collect()
    }

    fn pull_items(&self, query: &str) -> Vec<Item> {
        let Some(repository) = self
            .composer_env()
            .and_then(|(_, project)| repository(project))
        else {
            return vec![];
        };
        let nothing = vec![];
        let linked = self.open_row().map_or(&nothing, |row| &row.search.linked);
        let wanted = if pulls::numeric(query) {
            String::new()
        } else {
            head(query, 200)
        };
        let menu = &self.draft.commands;
        let mut found: Vec<_> = menu.pulls.exact.iter().cloned().collect();
        if let Some((known, listed)) = &menu.pulls.listed
            && *known == wanted
            && menu.timer.is_none()
        {
            found.extend(listed.iter().cloned());
        }
        pulls::matches(&found, linked, query)
            .into_iter()
            .map(|pull| {
                let state = pull.state();
                let word = self.local(match state {
                    PullRequestState::Draft => "Draft",
                    PullRequestState::Open => "open",
                    PullRequestState::Merged => "merged",
                    _ => "closed",
                });
                Item {
                    id: format!("pull-request:{}", pull.id()),
                    look: Look::PullRequest(state),
                    lead: None,
                    label: format!("#{}", pull.number),
                    detail: if pull.is_in(repository) {
                        format!("{word} · {}", pull.title)
                    } else {
                        format!("{word} · {} · {}", pull.repository, pull.title)
                    },
                    pick: Pick::PullRequest(pull),
                }
            })
            .collect()
    }

    fn pick_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(trigger) = self.draft.commands.trigger.clone() else {
            return;
        };
        let Some(item) = self.draft.commands.items.iter().find(|item| item.id == id) else {
            return;
        };
        let (insertion, record) = match item.pick.clone() {
            Pick::Insert(text) => (text, None),
            Pick::Record(record) => (format!("{} ", triggers::reference(&record)), Some(record)),
            Pick::PullRequest(pull) => {
                let Ok(id) = crate::compose::new_id() else {
                    return;
                };
                let record = pull.record(&id);
                (format!("{} ", triggers::reference(&record)), Some(record))
            }
            Pick::Models => {
                self.replace_trigger(&trigger.range, "", window, cx);
                self.open_thread_settings(window, cx);
                return;
            }
            Pick::Fresh => {
                self.replace_trigger(&trigger.range, "", window, cx);
                self.start_fresh();
                return;
            }
            Pick::Limits => {
                self.replace_trigger(&trigger.range, "", window, cx);
                self.show_usage_limits(window, cx);
                return;
            }
        };
        let before = self.draft_frame(cx);
        if let Some(record) = record
            && !self.attach_record(record, cx)
        {
            self.alert(
                "Too many context items",
                "Remove some context from the draft and try again.",
                window,
                cx,
            );
            return;
        }
        self.replace_trigger(&trigger.range, &insertion, window, cx);
        self.record_draft_action(before);
        self.save_draft(cx);
    }

    /// Keeps a record with the draft, unless the same one is there already.
    pub(in crate::app) fn attach_record(&mut self, record: Value, cx: &mut Context<Self>) -> bool {
        let Some((env, project)) = self.composer_env() else {
            return false;
        };
        let mut options = match (&self.screen, self.model.as_ref()) {
            (Screen::New { .. }, Some(model)) => self.options(env, &project.id, model),
            _ => self.draft.options.clone().unwrap_or_default(),
        };
        options.context = context::retained(&self.input.read(cx).text(), &options.context);
        if !options
            .context
            .iter()
            .any(|known| known["contextId"] == record["contextId"])
        {
            if options.context.len() >= MAX_RECORDS {
                return false;
            }
            options.context.push(record);
        }
        self.draft.options = Some(options);
        true
    }

    /// Changes a part of the draft as one step that can be undone.
    pub(in crate::app) fn change_draft(
        &mut self,
        range: &std::ops::Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.draft_frame(cx);
        self.replace_trigger(range, text, window, cx);
        self.record_draft_action(before);
        self.save_draft(cx);
    }

    pub(in crate::app) fn replace_trigger(
        &mut self,
        range: &std::ops::Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input.update(cx, |input, cx| {
            let current = input.text();
            let units = |at: usize| current.get(..at).map(|t| t.encode_utf16().count());
            if let (Some(start), Some(end)) = (units(range.start), units(range.end)) {
                input.grouped(|input| {
                    input.replace_text_in_range(Some(start..end), text, window, cx)
                });
            }
        });
    }

    fn command_note(&self, kind: Trigger) -> String {
        let menu = &self.draft.commands;
        if kind == Trigger::PullRequest {
            let project = self.composer_env().map(|(_, project)| project);
            if project.and_then(repository).is_none() {
                return self.local("Pull requests are unavailable for this project.");
            }
            if let Some(error) = &menu.error {
                return self.local(error);
            }
        }
        self.local(if menu.searching {
            "Loading…"
        } else {
            "No matching pull requests."
        })
    }

    pub(super) fn command_popover(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let menu = &self.draft.commands;
        let kind = menu.trigger.as_ref()?.kind;
        if (menu.items.is_empty() && kind != Trigger::PullRequest)
            || self.pending.is_some()
            || self.queue.edited().is_some()
            || self.draft_voice.is_some()
            || self.composer_env().is_none()
        {
            return None;
        }
        let a = &self.settings.prefs.appearance;
        let p = a.palette();
        let light = a.is_light();
        let line = if light { 0xe4e4e7 } else { 0x191919 };
        let muted = if light { 0x6f6f79 } else { 0x838383 };
        let title = self.local(match kind {
            Trigger::PullRequest => "Pull requests",
            Trigger::Command => "Commands",
            Trigger::Skill => "Skills",
            Trigger::Mention if menu.items.iter().all(|item| item.is_path()) => "Files",
            Trigger::Mention => "Mentions",
        });
        let last = menu.items.len().saturating_sub(1);
        let rows = menu.items.iter().enumerate().map(|(at, item)| {
            let id = item.id.clone();
            let thread = matches!(item.look, Look::Symbol("text.bubble"));
            row()
                .id(SharedString::from(format!("command-{}", item.id)))
                .debug_selector({
                    let id = item.id.clone();
                    move || format!("command-{id}")
                })
                .role(gpui::Role::Button)
                .aria_label(if item.detail.is_empty() {
                    item.label.clone()
                } else {
                    format!("{}, {}", item.label, item.detail)
                })
                .gap(px(8.75))
                .px(px(12.25))
                .py(px(8.75))
                .when(at != last, |d| {
                    d.border_b(px(HAIRLINE)).border_color(rgb(line))
                })
                .active(|d| d.opacity(0.6))
                .child(self.command_icon(&item.look, muted))
                .child(
                    row()
                        .flex_shrink_0()
                        .max_w(gpui::relative(if thread { 0.45 } else { 0.8 }))
                        .text_size(px(16.))
                        .line_height(px(23.))
                        .font_weight(crate::MEDIUM)
                        .children(
                            item.lead
                                .as_ref()
                                .map(|lead| div().text_color(rgb(muted)).child(self.local(lead))),
                        )
                        .child(div().min_w_0().truncate().child(item.label.clone())),
                )
                .when(!item.detail.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(17.))
                            .text_color(rgb(muted))
                            .child(item.detail.clone()),
                    )
                })
                .on_click(cx.listener(move |app, _, window, cx| app.pick_command(&id, window, cx)))
        });
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(gpui::relative(1.))
                .mb(px(7.))
                .child(
                    column()
                        .debug_selector(|| "command-popover".into())
                        .occlude()
                        .overflow_hidden()
                        .rounded(px(16.))
                        .border_1()
                        .border_color(rgb(if light { 0xe4e4e7 } else { 0x3c3c3d }))
                        .bg(rgb(if light { 0xffffff } else { 0x292929 }))
                        .text_color(rgb(p.text))
                        .child(
                            div()
                                .px(px(12.25))
                                .pt(px(8.75))
                                .pb(px(3.5))
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(muted))
                                .child(title.to_uppercase()),
                        )
                        .child(
                            div()
                                .id("command-list")
                                .max_h(px(LIST_HEIGHT))
                                .overflow_y_scroll()
                                .track_scroll(&menu.scroll)
                                .children(rows)
                                .when(menu.items.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .debug_selector(|| "command-note".into())
                                            .px(px(12.25))
                                            .py(px(8.75))
                                            .text_size(px(13.))
                                            .line_height(px(17.))
                                            .text_color(rgb(p.tertiary))
                                            .child(self.command_note(kind)),
                                    )
                                }),
                        ),
                )
                .into_any_element(),
        )
    }

    fn command_icon(&self, look: &Look, muted: u32) -> Div {
        let light = self.settings.prefs.appearance.is_light();
        let subtle = if light { 0x71717b } else { 0x818181 };
        let icon = match look {
            Look::Symbol(name) => icons::feed(name, 14., subtle),
            Look::File(path) => div()
                .size(px(16.))
                .children(transcript::file_icon(path).map(|mark| gpui::img(mark).size_full())),
            Look::Provider(driver) => icons::provider_sized(driver, light, 16.),
            Look::Machine(owner) => {
                let env = self.environments.iter().find(|env| env.id == *owner);
                icons::machine(env.and_then(|env| env.info.as_deref()), 14., subtle)
            }
            Look::PullRequest(state) => {
                let glyph: &'static [u8] = match state {
                    PullRequestState::Merged => glyph!("merge"),
                    PullRequestState::Closed => glyph!("pull-request-closed"),
                    PullRequestState::Draft => glyph!("pull-request-draft"),
                    _ => glyph!("pull-request"),
                };
                let tint = match (state, light) {
                    (PullRequestState::Merged, true) => 0x7f22fe,
                    (PullRequestState::Merged, false) => 0xa684ff,
                    (PullRequestState::Closed, true) => 0xec003f,
                    (PullRequestState::Closed, false) => 0xff637e,
                    (PullRequestState::Draft, _) => muted,
                    (_, true) => 0x009966,
                    (_, false) => 0x00d492,
                };
                div().child(gpui::svg().data(glyph).size(px(14.)).text_color(rgb(tint)))
            }
        };
        icon.flex_none()
    }
}

impl Item {
    fn is_path(&self) -> bool {
        self.id.starts_with("path:") || self.id.starts_with("project:")
    }
}

fn repository(project: &Project) -> Option<&str> {
    project.repository.as_ref()?.name.as_deref()
}

/// The first `units` UTF-16 units, without half a character at the end.
fn head(text: &str, units: usize) -> String {
    let mut left = units;
    text.chars()
        .take_while(|ch| {
            let fits = ch.len_utf16() <= left;
            left = left.saturating_sub(ch.len_utf16());
            fits
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use serde_json::json;

    #[gpui::test]
    fn mentions_follow_the_newest_search(cx: &mut gpui::TestAppContext) {
        let (commands, calls) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut app = App::new(commands, window, cx);
            let mut env = Environment::new(1, "https://example.test".into());
            env.status = Status::Connected;
            env.access = Access {
                read: true,
                operate: true,
                files_read: true,
                epoch: 3,
                ..Default::default()
            };
            let mut shell = crate::shell_model::Shell::default();
            shell.apply(&json!({"kind":"snapshot","snapshot":{
                "projects":[{"id":"p","title":"Project","workspaceRoot":"/project"}],"threads":[]}}));
            env.projects = shell.projects();
            app.environments.push(env);
            app.begin_thread(1, "p".into(), cx);
            app
        });
        draw(cx);
        tap(cx, "message-input");
        let searched = |cx: &mut gpui::VisualTestContext| {
            cx.executor().advance_clock(Duration::from_millis(201));
            cx.run_until_parked();
            let mut asked = Vec::new();
            while let Ok((_, command)) = calls.try_recv() {
                if let Command::ComposerSearch(Some(request)) = command {
                    asked.push(request);
                }
            }
            asked
        };
        let answer = |request: &Request, path: &str, cx: &mut gpui::VisualTestContext| {
            let reply = Reply {
                request: request.clone(),
                result: Ok(json!({"entries":[{"path":path,"kind":"file"}]})),
            };
            view.update(cx, |app, cx| {
                app.apply(1, Update::ComposerSearch(reply), cx)
            });
            draw(cx);
        };

        cx.simulate_input("See @m");
        cx.simulate_input("a");
        let first = searched(cx);
        assert_eq!(first.len(), 1);
        assert!(matches!(&first[0].ask, Ask::Paths { query, .. } if query == "ma"));

        cx.simulate_input("p");
        let second = searched(cx);
        answer(&second[0], "src/map.ts", cx);
        answer(&first[0], "src/main.ts", cx);
        assert!(cx.debug_bounds("command-path:src/main.ts").is_none());

        tap(cx, "command-path:src/map.ts");
        draw(cx);
        assert!(cx.debug_bounds("command-popover").is_none());
        let text = view.read_with(cx, |app, cx| app.input.read(cx).text());
        assert_eq!(text, "See [map.ts](src/map.ts) ");
    }
}
