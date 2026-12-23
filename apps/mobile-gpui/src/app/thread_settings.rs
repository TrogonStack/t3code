use super::*;
use crate::icons::{self, Chevron};
use crate::model_catalog::{self as catalog, Catalog, Group, Mode, Place, Unavailable, options};
use crate::net::model_settings::{Action, Reply, Request};
use crate::net::queue::Action as QueueAction;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

mod choices;
mod list;
mod notices;
mod sheet;
mod toolbar;

pub(super) use sheet::{Sheet, round_button};

/// The server answers from a settings file someone may have just changed.
const LIMITS_FRESH: Duration = Duration::from_secs(5);

/// An environment, a provider instance and a model.
type Key = (Owner, String, String);

#[derive(Default)]
pub(super) struct State {
    pub(super) sheet: Option<Sheet>,
    alert: Option<Alert>,
    staged: HashMap<(Owner, String), Staged>,
    stars: HashMap<Key, Flag>,
    hides: HashMap<Key, Flag>,
    /// Modes the provider's own settings turn off, by instance and folder.
    limits: HashMap<Key, (Instant, Vec<(String, String)>)>,
}

/// Choices for an open thread that its next message still has to carry.
#[derive(Default)]
struct Staged {
    model: Option<Model>,
    /// The model can be saved on the thread right away, before any message.
    due: bool,
    runtime: Option<String>,
}

/// A favorite or hidden model the server has not confirmed yet.
struct Flag {
    on: bool,
    saved: bool,
}

#[derive(Clone, PartialEq)]
enum Target {
    New(Owner, String),
    Thread(Owner, String),
    /// A queued message being edited. Its permissions still belong to the thread.
    Queued(Owner, String, String),
}

struct Host {
    target: Target,
    owner: Owner,
    project: String,
    cwd: Option<String>,
    lock: Option<String>,
    model: Option<Model>,
    runtime: String,
}

impl Host {
    fn place(&self) -> Place<'_> {
        Place {
            project: &self.project,
            cwd: self.cwd.as_deref(),
            lock: self.lock.as_deref(),
        }
    }
}

fn key(owner: Owner, pick: &Model) -> Key {
    (owner, pick.instance_id.clone(), pick.slug.clone())
}

impl State {
    pub(super) fn forget(&mut self, owner: Owner) {
        self.staged.retain(|(machine, _), _| *machine != owner);
        self.disconnected(owner);
    }

    pub(super) fn disconnected(&mut self, owner: Owner) {
        self.stars.retain(|(machine, ..), _| *machine != owner);
        self.hides.retain(|(machine, ..), _| *machine != owner);
        self.limits.retain(|(machine, ..), _| *machine != owner);
        if let Some(sheet) = &mut self.sheet {
            sheet.refreshing = false;
        }
    }

    /// Drops the choices a thread has taken over.
    pub(super) fn settle(&mut self, owner: Owner, rows: &[ThreadRow]) {
        self.staged.retain(|(machine, thread), staged| {
            let row = rows.iter().find(|row| row.id == *thread);
            if let Some(row) = row.filter(|_| *machine == owner) {
                if !staged.due {
                    staged.model.take_if(|pick| runs(row, pick));
                }
                staged.runtime.take_if(|mode| *mode == row.runtime);
            }
            staged.model.is_some() || staged.runtime.is_some()
        });
    }
}

fn runs(row: &ThreadRow, pick: &Model) -> bool {
    row.model
        .as_ref()
        .is_some_and(|(instance, slug)| *instance == pick.instance_id && *slug == pick.slug)
        && row.model_options == pick.options
}

impl App {
    fn catalog(&self, owner: Owner) -> Option<&Catalog> {
        let env = self.environments.iter().find(|env| env.id == owner)?;
        Some(&env.info.as_ref()?.catalog)
    }

    fn staged(&self, owner: Owner, thread: &str) -> Option<&Staged> {
        self.thread_settings.staged.get(&(owner, thread.to_owned()))
    }

    /// What the next message of a thread has to change first: its model and its mode.
    pub(super) fn staged_choices(
        &self,
        owner: Owner,
        thread: &str,
    ) -> (Option<Model>, Option<String>) {
        self.staged(owner, thread)
            .map(|staged| (staged.model.clone(), staged.runtime.clone()))
            .unwrap_or_default()
    }

    pub(super) fn thread_model(&self) -> Option<Model> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        if let Some(pick) = self.staged(*owner, id).and_then(|s| s.model.clone()) {
            return Some(pick);
        }
        let row = self.open_row()?;
        let (instance, slug) = row.model.as_ref()?;
        Some(self.named_model(instance, slug, row.model_options.clone()))
    }

    /// The model with the name its environment gives it.
    pub(super) fn named_model(&self, instance: &str, slug: &str, options: Vec<Value>) -> Model {
        let mut pick = Model {
            instance_id: instance.into(),
            slug: slug.into(),
            label: slug.into(),
            options,
        };
        let env = match self.screen {
            Screen::Thread { owner, .. } | Screen::New { owner, .. } => {
                self.environments.iter().find(|env| env.id == owner)
            }
            _ => None,
        };
        if let Some(env) = env {
            let listed = env.models.iter().find(|model| model.same(&pick));
            if let Some(label) = listed.map(|model| model.label.clone()).or_else(|| {
                let catalog = &env.info.as_ref()?.catalog;
                Some(catalog.entry(Place::default(), &pick)?.pick.label)
            }) {
                pick.label = label;
            }
        }
        pick
    }

    /// The model the composer writes for: a queued message being edited has its own.
    pub(super) fn composer_model(&self) -> Option<Model> {
        if let Some((row, draft)) = self.queue.edited() {
            if draft.model.is_some() {
                return draft.model.clone();
            }
            if !row.follows_thread {
                return self.queued_model(row);
            }
        }
        let (env, _) = self.composer_env()?;
        self.chosen_model(env)
    }

    fn settings_host(&self) -> Option<Host> {
        let (env, project) = self.composer_env()?;
        let model = self.composer_model();
        if let Screen::New { .. } = self.screen {
            let runtime = match &model {
                Some(model) => self.launch_runtime(env, &project.id, model),
                None => "approval-required".into(),
            };
            let worktree = self.draft_worktree().map(str::to_owned);
            return Some(Host {
                target: Target::New(env.id, project.id.clone()),
                owner: env.id,
                project: project.id.clone(),
                cwd: worktree.or_else(|| Some(project.root.clone())),
                lock: None,
                model,
                runtime,
            });
        }
        let row = self.open_row()?;
        let target = match &self.queue.edit {
            Some(draft) => Target::Queued(env.id, row.id.clone(), draft.id.clone()),
            None => Target::Thread(env.id, row.id.clone()),
        };
        let switches = self
            .queue
            .state
            .as_ref()
            .map_or(row.fresh, |state| state.hands_off);
        let lock = model.as_ref().filter(|_| !switches);
        let staged = self.staged(env.id, &row.id);
        Some(Host {
            target,
            owner: env.id,
            project: project.id.clone(),
            cwd: row.worktree.clone().or_else(|| Some(project.root.clone())),
            lock: lock.map(|model| model.instance_id.clone()),
            model,
            runtime: staged
                .and_then(|staged| staged.runtime.clone())
                .unwrap_or_else(|| row.runtime.clone()),
        })
    }

    /// The modes of a provider, with the reason beside each one that is turned off.
    fn runtime_modes(&self, host: &Host, instance: &str) -> Vec<Mode> {
        let Some(catalog) = self.catalog(host.owner) else {
            return vec![];
        };
        let limit = catalog.ceiling_message().map(|text| {
            self.local(text)
                .replace("{organization}", &self.organization(catalog))
        });
        let place = (
            host.owner,
            instance.to_owned(),
            host.cwd.clone().unwrap_or_default(),
        );
        let limits = self.thread_settings.limits.get(&place);
        let mut modes = catalog.modes(instance);
        for mode in &mut modes {
            let reason = limits.and_then(|(_, list)| list.iter().find(|(id, _)| id == mode.id));
            mode.description = match (&limit, reason) {
                (Some(limit), _) if mode.disabled => limit.clone(),
                (_, Some((_, reason))) => {
                    mode.disabled = true;
                    self.local(catalog::limit_message(reason))
                }
                _ => self.local(&mode.description),
            };
        }
        modes
    }

    fn organization(&self, catalog: &Catalog) -> String {
        self.local(catalog.organization())
    }

    /// The modes both the model being picked and the one in use can run.
    fn runtime_choices(&self, host: &Host, pending: Option<&Model>) -> Vec<Mode> {
        let Some(applied) = &host.model else {
            return pending
                .map_or_else(Vec::new, |pick| self.runtime_modes(host, &pick.instance_id));
        };
        let modes = self.runtime_modes(host, &applied.instance_id);
        let Some(pick) = pending.filter(|pick| pick.instance_id != applied.instance_id) else {
            return modes;
        };
        let staged = self.runtime_modes(host, &pick.instance_id);
        shared_modes(staged, &modes)
    }

    pub(super) fn open_thread_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.thread_settings.sheet.is_some() {
            return;
        }
        let Some(host) = self.settings_host() else {
            return;
        };
        self.popup = None;
        self.thread_settings.sheet = Some(self.settings_sheet(host.target.clone(), window, cx));
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.regroup(cx);
        if self
            .catalog(host.owner)
            .is_some_and(|catalog| catalog.refreshes)
        {
            self.request_models(
                host.owner,
                Action::Refresh(json!({ "modelCatalogOnly": true })),
            );
        }
        if let Some(model) = &host.model {
            self.ask_limits(&host, &model.instance_id, cx);
        }
        cx.notify();
    }

    fn request_models(&mut self, owner: Owner, action: Action) -> bool {
        let Some(env) = self.environments.iter().find(|env| env.id == owner) else {
            return false;
        };
        let request = Request {
            epoch: env.access.epoch,
            action,
        };
        env.status == Status::Connected
            && self
                .commands
                .try_send((owner, Command::ModelSettings(request)))
                .is_ok()
    }

    fn ask_limits(&mut self, host: &Host, instance: &str, cx: &Context<Self>) {
        let Some(cwd) = host.cwd.clone() else {
            return;
        };
        let now = cx.background_executor().now();
        let place = (host.owner, instance.to_owned(), cwd.clone());
        let known = self.thread_settings.limits.get(&place);
        if known.is_some_and(|(at, _)| now.saturating_duration_since(*at) < LIMITS_FRESH) {
            return;
        }
        let instance = instance.to_owned();
        self.request_models(host.owner, Action::Limits { instance, cwd });
    }

    pub(super) fn receive_model_settings(
        &mut self,
        owner: Owner,
        reply: Reply,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.environments.iter().find(|env| env.id == owner) else {
            return;
        };
        let epoch = env.access.epoch;
        if reply.request.epoch != epoch {
            return;
        }
        let refresh = |app: &Self| {
            let _ = app
                .commands
                .try_send((owner, Command::RefreshEnvironment { epoch }));
        };
        match (reply.request.action, reply.result) {
            (Action::Save(patch), result) => {
                self.saved_flags(owner, &patch, result.is_ok());
                if result.is_ok() {
                    refresh(self);
                }
                self.regroup(cx);
            }
            (Action::Limits { instance, cwd }, Ok(value)) => {
                let limits = value["limits"].as_array().into_iter().flatten();
                let limits = limits
                    .filter_map(|limit| {
                        let text = |key: &str| limit[key].as_str().map(str::to_owned);
                        Some((text("mode")?, text("reason").unwrap_or_default()))
                    })
                    .collect();
                let now = cx.background_executor().now();
                self.thread_settings
                    .limits
                    .insert((owner, instance, cwd), (now, limits));
            }
            (Action::Limits { .. }, Err(_)) => {}
            (Action::Refresh(input), Ok(_)) => {
                refresh(self);
                let everything = input.as_object().is_some_and(|input| input.is_empty());
                if !everything || !self.scan_folder(owner) {
                    self.refreshed_models(&input);
                }
            }
            (Action::Refresh(input), Err(message)) => {
                self.refreshed_models(&input);
                let everything = input.as_object().is_some_and(|input| input.is_empty());
                if everything && self.thread_settings.sheet.is_some() {
                    self.refresh_failed(message);
                }
            }
        }
        cx.notify();
    }

    fn refreshed_models(&mut self, input: &Value) {
        if let Some(sheet) = &mut self.thread_settings.sheet
            && input["modelCatalogOnly"].is_null()
        {
            sheet.refreshing = false;
        }
    }

    /// A folder can add models of its own to one provider.
    fn scan_folder(&mut self, owner: Owner) -> bool {
        let Some(host) = self.settings_host().filter(|host| host.owner == owner) else {
            return false;
        };
        let Some(sheet) = &self.thread_settings.sheet else {
            return false;
        };
        let chosen = host.model.map(|model| model.instance_id);
        let (Some(instance), Some(cwd)) = (sheet.provider.clone().or(chosen), host.cwd) else {
            return false;
        };
        let input = json!({ "instanceId": instance, "cwd": cwd, "fresh": true });
        self.request_models(owner, Action::Refresh(input))
    }

    fn refresh_models(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.settings_host() else {
            return;
        };
        if self
            .thread_settings
            .sheet
            .as_ref()
            .is_none_or(|sheet| sheet.refreshing)
        {
            return;
        }
        let asked = self.request_models(host.owner, Action::Refresh(json!({})));
        if let Some(sheet) = &mut self.thread_settings.sheet {
            sheet.refreshing = asked;
        }
        if !asked {
            self.refresh_failed(String::new());
        }
        cx.notify();
    }

    fn refresh_failed(&mut self, message: String) {
        self.thread_settings.alert = Some(Alert {
            title: self.local("Could not refresh models"),
            message: if message.is_empty() {
                self.local("Provider discovery failed.")
            } else {
                message
            },
        });
    }

    fn saved_flags(&mut self, owner: Owner, patch: &Value, success: bool) {
        let state = &mut self.thread_settings;
        for (list, value, flags) in [
            ("setModelFavorites", "favorite", &mut state.stars),
            ("setModelsHidden", "hidden", &mut state.hides),
        ] {
            for change in patch[list].as_array().into_iter().flatten() {
                let text = |name: &str| change[name].as_str().unwrap_or_default().to_owned();
                let key = (owner, text("provider"), text("model"));
                let current = flags.get(&key).map(|flag| flag.on) == change[value].as_bool();
                if !current {
                    continue;
                }
                if success {
                    flags.entry(key).and_modify(|flag| flag.saved = true);
                } else {
                    flags.remove(&key);
                }
            }
        }
    }

    /// The environment sent its providers again.
    pub(super) fn models_changed(&mut self, owner: Owner, cx: &mut Context<Self>) {
        let state = &mut self.thread_settings;
        for flags in [&mut state.stars, &mut state.hides] {
            flags.retain(|(machine, ..), flag| *machine != owner || !flag.saved);
        }
        self.regroup(cx);
    }

    /// The sheet belongs to what the composer shows; it closes when that is gone.
    pub(super) fn check_thread_settings(&mut self) {
        let Some(sheet) = &self.thread_settings.sheet else {
            return;
        };
        if self
            .settings_host()
            .is_none_or(|host| host.target != sheet.target)
        {
            self.thread_settings.sheet = None;
            self.popup = None;
        }
    }

    fn toggle_favorite(&mut self, pick: &Model, cx: &mut Context<Self>) {
        let Some(host) = self.settings_host() else {
            return;
        };
        let Some(catalog) = self.catalog(host.owner) else {
            return;
        };
        let key = key(host.owner, pick);
        let on = match self.thread_settings.stars.get(&key) {
            Some(flag) => !flag.on,
            None => !catalog.is_favorite(pick),
        };
        let patch = catalog.favorite_patch(pick, on);
        if self.request_models(host.owner, Action::Save(patch)) {
            crate::phone::selection_tick();
            let flag = Flag { on, saved: false };
            self.thread_settings.stars.insert(key, flag);
            self.regroup(cx);
        }
    }

    fn toggle_hidden(&mut self, pick: &Model, hidden: bool, cx: &mut Context<Self>) {
        let Some(host) = self.settings_host() else {
            return;
        };
        let key = key(host.owner, pick);
        if self.thread_settings.hides.contains_key(&key) {
            return;
        }
        let patch = catalog::hidden_patch(pick, hidden);
        if self.request_models(host.owner, Action::Save(patch)) {
            crate::phone::selection_tick();
            let flag = Flag {
                on: hidden,
                saved: false,
            };
            self.thread_settings.hides.insert(key, flag);
            cx.notify();
        }
    }

    fn can_save_models(&self, owner: Owner) -> bool {
        self.environments
            .iter()
            .any(|env| env.id == owner && env.access.settings_write)
    }

    /// The choices last used with a model come back when it is picked again.
    fn remembered_options(&self, pick: &Model) -> Vec<Value> {
        if let Some(row) = self.open_row()
            && row.model.as_ref() == Some(&(pick.instance_id.clone(), pick.slug.clone()))
            && !row.model_options.is_empty()
        {
            return row.model_options.clone();
        }
        self.settings
            .prefs
            .model_options
            .get(&pick.instance_id)
            .and_then(|models| models.get(&pick.slug))
            .cloned()
            .unwrap_or_default()
    }

    fn apply_model(&mut self, pick: Model, cx: &mut Context<Self>) {
        let Some(host) = self.settings_host() else {
            return;
        };
        if !pick.options.is_empty() {
            let models = &mut self.settings.prefs.model_options;
            models
                .entry(pick.instance_id.clone())
                .or_default()
                .insert(pick.slug.clone(), pick.options.clone());
            self.save_preferences(cx);
        }
        match host.target {
            Target::New(..) => {
                self.model = Some(pick);
                self.send_error = None;
            }
            Target::Queued(..) => {
                if let Some(draft) = &mut self.queue.edit {
                    draft.model = Some(pick);
                }
            }
            Target::Thread(owner, thread) => self.stage_model(owner, thread, pick, cx),
        }
        self.regroup(cx);
        cx.notify();
    }

    pub(super) fn stage_model(
        &mut self,
        owner: Owner,
        thread: String,
        pick: Model,
        cx: &mut Context<Self>,
    ) {
        let env = self.environments.iter().find(|env| env.id == owner);
        let row = env.and_then(|env| env.rows.iter().find(|row| row.id == thread));
        let same_provider = row
            .and_then(|row| row.model.as_ref())
            .is_some_and(|(instance, _)| *instance == pick.instance_id);
        let taken = row.is_some_and(|row| runs(row, &pick));
        let staged = self
            .thread_settings
            .staged
            .entry((owner, thread))
            .or_default();
        // A save already on its way must be answered with the model the thread has now.
        staged.due = same_provider;
        staged.model = (!taken || self.queue.pending).then_some(pick);
        self.save_staged_model(cx);
    }

    /// Saves a new model on the thread itself, so other devices see it before a message goes out.
    pub(super) fn save_staged_model(&mut self, cx: &mut Context<Self>) {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        let place = (*owner, id.clone());
        let pick = self
            .thread_settings
            .staged
            .get(&place)
            .filter(|staged| staged.due)
            .and_then(|staged| staged.model.clone());
        let Some(pick) = pick else {
            return;
        };
        if self.request_queue(
            QueueAction::Model(pick.clone()),
            move |app, saved, cx| {
                if !saved {
                    app.model_not_saved(&pick, cx);
                }
            },
            cx,
        ) && let Some(staged) = self.thread_settings.staged.get_mut(&place)
        {
            staged.due = false;
        }
    }

    fn model_not_saved(&mut self, pick: &Model, cx: &mut Context<Self>) {
        let latest = self.thread_model().as_ref() == Some(pick);
        if latest {
            let detail = self.local("Try again.");
            self.thread_settings.alert = Some(Alert {
                title: self.local("Could not apply model selection"),
                message: self
                    .local("This model pick was not saved. {detail}")
                    .replace("{detail}", &detail),
            });
        }
        cx.notify();
    }

    fn apply_runtime(&mut self, mode: &str, cx: &mut Context<Self>) {
        let Some(host) = self.settings_host() else {
            return;
        };
        match host.target {
            Target::New(..) => self.set_launch_runtime(mode),
            Target::Thread(owner, thread) | Target::Queued(owner, thread, _) => {
                let kept = self.open_row().is_some_and(|row| row.runtime == mode);
                self.thread_settings
                    .staged
                    .entry((owner, thread))
                    .or_default()
                    .runtime = (!kept).then(|| mode.to_owned());
            }
        }
        cx.notify();
    }

    /// Puts the choices of a message taken back into the composer in place of older ones.
    pub(super) fn restage(
        &mut self,
        owner: Owner,
        thread: &str,
        model: Option<Model>,
        runtime: Option<String>,
    ) {
        let staged = self
            .thread_settings
            .staged
            .entry((owner, thread.to_owned()))
            .or_default();
        staged.model = staged.model.take().or(model);
        staged.runtime = staged.runtime.take().or(runtime);
    }
}

struct Alert {
    title: String,
    message: String,
}

fn shared_modes(staged: Vec<Mode>, applied: &[Mode]) -> Vec<Mode> {
    staged
        .into_iter()
        .filter_map(|mode| {
            let other = applied.iter().find(|other| other.id == mode.id)?;
            let blocked = !mode.disabled && other.disabled;
            Some(if blocked { other.clone() } else { mode })
        })
        .collect()
}

/// The mode a thread keeps when its choices change.
fn compatible(modes: &[Mode], mode: &str) -> String {
    modes
        .iter()
        .find(|choice| choice.id == mode)
        .or_else(|| modes.first())
        .map_or(mode, |choice| choice.id)
        .to_owned()
}
