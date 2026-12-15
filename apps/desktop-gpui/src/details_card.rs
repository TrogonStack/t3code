//! The thread details card (`ThreadDetailsCard.tsx`): the editor split button
//! (`OpenInPicker.tsx`), the branch picker (`BranchToolbarBranchSelector.tsx`), the git action
//! split button (`GitActionsControl.tsx`), the changes row and the usage limits
//! (`ThreadDetailsUsage.tsx`). The entity owns the open popovers, the calls in flight and the
//! progress of a running action; `MainView` feeds it the thread's state through `sync`.

use crate::assets::editor_icon;
use crate::connection::{Action, ActionSender, Call};
use crate::details::{self, ChangedFile, Density, Inputs, Repository, Show, VcsStatus};
use crate::git_actions::{
    self, Action as GitAction, MenuId, Outcome, Progress, QuickKind, Terminology,
};
use crate::localization::{
    format as localized, format_count, format_select, key, key_or_text, text as tr,
};
use crate::ref_picker::RefMenu;
use crate::refs::Page;
use crate::settings::DeviceSettings;
use crate::settings_appearance::{RuntimeAppearance, THREAD_BLOCKS, THREAD_ITEMS};
use crate::settings_projects::Script;
use crate::settings_scheduled_tasks::{self, Task};
use crate::status::CallEvent;
use crate::status::{RelatedThread, RelationshipKind};
use crate::thread::ThreadDetails;
use crate::usage::{self, Limits, Tone};
use gpui::{
    Anchor, AnyElement, App, Context, Entity, EventEmitter, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement, Render, RenderOnce, ScrollHandle,
    StatefulInteractiveElement as _, Styled, WeakEntity, Window, div, img, prelude::*, px,
    relative,
};
use gpui_component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable, WindowExt as _,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    input::{InputEvent, InputState, Textarea, TextareaState},
    popover::Popover,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit_assets::IconName as Icons;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// `GIT_ACTION_SUCCESS_VISIBLE_MS`.
const SUCCESS_VISIBLE: Duration = Duration::from_secs(10);
/// The ref picker's page size (`REF_PAGE_SIZE`).
const REF_PAGE: u64 = 100;

/// What `MainView` knows about the thread the card is for.
#[derive(Clone)]
pub struct Props {
    pub cwd: String,
    /// The project's own checkout, which decides what the worktree tag means.
    pub project_cwd: String,
    pub status: Option<VcsStatus>,
    pub editors: Vec<&'static str>,
    pub limits: Option<Limits>,
    pub thread_id: Option<String>,
    pub project_id: Option<String>,
    pub has_run: bool,
    pub can_publish: bool,
    pub max_height: f32,
    pub appearance: Arc<RuntimeAppearance>,
    /// The environment whose connection and permissions own every row below.
    pub sender: ActionSender,
    pub environment_id: String,
    pub environment_label: String,
    pub environment_is_local: bool,
    pub live_generation: Option<u64>,
    pub project_name: Option<String>,
    pub scripts: Vec<Script>,
    pub repositories: Vec<Repository>,
    pub relationships: Vec<RelatedThread>,
    pub thread_details: ThreadDetails,
    pub can_operate: bool,
    pub can_run_scripts: bool,
    pub can_open_servers: bool,
    pub can_stop_servers: bool,
}

enum Pending {
    Refs { query: String, append: bool },
    Switch,
    Create,
    Pull,
    Stacked,
    Refresh,
    AutomationWatch,
    AutomationSetEnabled,
    AutomationRunNow,
    ServerWatch,
    ServerStop,
    ServerOpen,
    HostResources,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LiveKey {
    environment: String,
    generation: Option<u64>,
    thread_id: Option<String>,
    automations: bool,
    servers: bool,
    machine_load: bool,
}

#[derive(Clone, Debug, Default)]
enum Load<T> {
    #[default]
    Idle,
    Loading,
    Loaded(T),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalServer {
    pub host: String,
    pub port: u64,
    pub url: String,
    pub process_name: Option<String>,
    pub pid: Option<u64>,
    pub terminal_thread: Option<String>,
    pub agent_thread: Option<String>,
}

impl LocalServer {
    fn decode(value: &Value) -> Option<Self> {
        Some(Self {
            host: value.get("host")?.as_str()?.to_owned(),
            port: value.get("port")?.as_u64()?,
            url: value.get("url")?.as_str()?.to_owned(),
            process_name: value
                .get("processName")
                .and_then(Value::as_str)
                .map(str::to_owned),
            pid: value.get("pid").and_then(Value::as_u64),
            terminal_thread: value
                .get("terminal")
                .and_then(|terminal| terminal.get("threadId"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            agent_thread: value
                .get("agent")
                .and_then(|agent| agent.get("threadId"))
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }

    fn belongs_to(&self, thread_id: &str) -> bool {
        self.terminal_thread.as_deref() == Some(thread_id)
            || self.agent_thread.as_deref() == Some(thread_id)
    }

    fn browser_url(&self, props: &Props) -> Option<url::Url> {
        let url = url::Url::parse(&self.url).ok()?;
        // The attached environment opens its own loopback in the system browser. A linked
        // environment's loopback is opened by that environment's server browser, so only a
        // loopback URL may be sent to it.
        let host_allowed = url.host().is_some_and(|host| {
            props.environment_is_local
                || (is_loopback(host)
                    && url.port_or_known_default().map(u64::from) == Some(self.port))
        });
        (props.can_open_servers
            && host_allowed
            && matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none())
        .then_some(url)
    }
}

pub(super) fn is_loopback(host: url::Host<&str>) -> bool {
    match host {
        url::Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
        url::Host::Ipv4(address) => address.is_loopback(),
        url::Host::Ipv6(address) => address.is_loopback(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HostResources {
    pub cpu_utilization: Option<f64>,
    pub cpu_count: u64,
    pub available_memory_bytes: u64,
    pub total_memory_bytes: u64,
    pub disk_free_bytes: Option<u64>,
    pub disk_total_bytes: Option<u64>,
}

impl HostResources {
    fn decode(value: &Value) -> Option<Self> {
        let disks = value
            .get("disks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        let mut first_disk = None;
        let mut t3_disk = None;
        for disk in disks {
            let free = disk.get("freeBytes").and_then(Value::as_u64);
            let total = disk.get("totalBytes").and_then(Value::as_u64);
            if let (Some(free), Some(total)) = (free, total) {
                if first_disk.is_none() {
                    first_disk = Some((free, total));
                }
                if disk.get("isT3Storage").and_then(Value::as_bool) == Some(true) {
                    t3_disk = Some((free, total));
                }
            }
        }
        let (disk_free_bytes, disk_total_bytes) = t3_disk.or(first_disk).unzip();
        Some(Self {
            cpu_utilization: value.get("cpuUtilization").and_then(Value::as_f64),
            cpu_count: value.get("cpuCount").and_then(Value::as_u64)?,
            available_memory_bytes: value.get("availableMemoryBytes").and_then(Value::as_u64)?,
            total_memory_bytes: value.get("totalMemoryBytes").and_then(Value::as_u64)?,
            disk_free_bytes: value
                .get("diskFreeBytes")
                .and_then(Value::as_u64)
                .or(disk_free_bytes),
            disk_total_bytes: value
                .get("diskTotalBytes")
                .and_then(Value::as_u64)
                .or(disk_total_bytes),
        })
    }
}

/// Opens a related thread on the environment that owns it.
pub struct OpenThread {
    pub environment: String,
    pub thread_id: String,
}

impl EventEmitter<OpenThread> for DetailsCard {}

pub struct ServerPreviewOpened {
    pub owner: crate::preview::Thread,
    pub snapshot: crate::preview::Browser,
}

impl EventEmitter<ServerPreviewOpened> for DetailsCard {}

/// Opens a subagent or side chat using the Chat setting, on the environment that owns it.
pub struct OpenRelated {
    pub environment: String,
    pub thread_id: String,
    pub title: String,
}

impl EventEmitter<OpenRelated> for DetailsCard {}

/// Runs a project script in the owning environment's terminal.
pub struct RunProjectScript(pub String);

impl EventEmitter<RunProjectScript> for DetailsCard {}

/// A git action in flight: the primary button shows its progress.
struct Run {
    started: Instant,
    progress: Progress,
}

enum Notice {
    Success {
        title: String,
        description: Option<String>,
    },
    Error(String),
}

/// The Changes row asks the view to open the right panel's Diff, like the web's.
pub struct OpenDiff;

impl EventEmitter<OpenDiff> for DetailsCard {}

pub struct OpenPublish(pub String);

impl EventEmitter<OpenPublish> for DetailsCard {}

pub struct DetailsCard {
    actions: ActionSender,
    props: Option<Props>,
    live_key: Option<LiveKey>,
    automations: Load<Vec<Task>>,
    servers: Load<Vec<LocalServer>>,
    host_resources: Load<HostResources>,
    automation_watch: Option<u64>,
    server_watch: Option<u64>,
    host_request: Option<u64>,
    host_poll: Option<gpui::Task<()>>,
    tasks_expanded: bool,
    expanded_repositories: HashSet<String>,
    show_all_repositories: bool,
    server_visible_count: usize,
    /// The editor last picked or launched, in place of the web's `t3code:last-editor`.
    pick: Option<String>,
    editor_open: bool,
    ref_open: bool,
    git_open: bool,
    search: Entity<InputState>,
    ref_scroll: ScrollHandle,
    refs: Page,
    refs_query: String,
    refs_loading: bool,
    refs_error: Option<String>,
    next_token: u64,
    pending: HashMap<u64, Pending>,
    run: Option<Run>,
    notice: Option<Notice>,
    notice_epoch: u64,
}

impl DetailsCard {
    pub fn refresh_localized_placeholders(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |state, cx| {
            state.set_placeholder(tr("Search refs..."), window, cx)
        });
    }

    pub fn new(actions: ActionSender, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search refs...")));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query_changed(cx);
            }
        })
        .detach();
        Self {
            actions,
            props: None,
            live_key: None,
            automations: Load::Idle,
            servers: Load::Idle,
            host_resources: Load::Idle,
            automation_watch: None,
            server_watch: None,
            host_request: None,
            host_poll: None,
            tasks_expanded: false,
            expanded_repositories: HashSet::new(),
            show_all_repositories: false,
            server_visible_count: 4,
            pick: DeviceSettings::last_editor(),
            editor_open: false,
            ref_open: false,
            git_open: false,
            search,
            ref_scroll: ScrollHandle::new(),
            refs: Page::default(),
            refs_query: String::new(),
            refs_loading: false,
            refs_error: None,
            next_token: 0,
            pending: HashMap::new(),
            run: None,
            notice: None,
            notice_epoch: 0,
        }
    }

    /// Takes the thread's current state; a new directory drops what was loaded for the last one.
    pub fn sync(&mut self, props: Props, cx: &mut Context<Self>) {
        if self.props.as_ref().is_none_or(|old| {
            old.cwd != props.cwd
                || old.thread_id != props.thread_id
                || old.environment_id != props.environment_id
        }) {
            self.refs = Page::default();
            self.refs_query.clear();
            self.refs_error = None;
            self.notice = None;
            self.expanded_repositories.clear();
            self.show_all_repositories = false;
            self.server_visible_count = 4;
            self.close_popovers();
        }
        let visible = |key: &str| {
            THREAD_ITEMS
                .iter()
                .find(|item| item.key == key)
                .is_some_and(|item| props.appearance.item_on(item))
        };
        let key = LiveKey {
            environment: props.environment_id.clone(),
            generation: props.live_generation,
            thread_id: props.thread_id.clone(),
            automations: props.live_generation.is_some() && visible("automations"),
            servers: props.live_generation.is_some() && visible("servers"),
            machine_load: props.live_generation.is_some() && visible("machineLoad"),
        };
        if self.live_key.as_ref() != Some(&key) {
            self.stop_live();
            self.pending.clear();
            self.live_key = Some(key.clone());
            self.host_request = None;
            self.automations = if key.automations && key.thread_id.is_some() {
                Load::Loading
            } else {
                Load::Idle
            };
            self.servers = if key.servers && key.thread_id.is_some() {
                Load::Loading
            } else {
                Load::Idle
            };
            self.host_resources = if key.machine_load {
                Load::Loading
            } else {
                Load::Idle
            };
            self.actions = props.sender.clone();
            self.props = Some(props);
            self.start_live(key, cx);
            return;
        }
        self.actions = props.sender.clone();
        self.props = Some(props);
    }

    fn stop_live(&mut self) {
        self.host_poll = None;
        for token in [self.automation_watch.take(), self.server_watch.take()]
            .into_iter()
            .flatten()
        {
            self.pending.remove(&token);
            let _ = self.actions.try_send(Action::EndCall { token });
        }
        if let Some(token) = self.host_request.take() {
            self.pending.remove(&token);
        }
        self.pending.retain(|_, request| {
            !matches!(
                request,
                Pending::AutomationSetEnabled
                    | Pending::AutomationRunNow
                    | Pending::ServerStop
                    | Pending::ServerOpen
            )
        });
    }

    /// Stops the card's environment subscriptions while the card is closed or has no room.
    pub fn suspend(&mut self) {
        if self.live_key.take().is_some() {
            self.stop_live();
        }
    }

    fn start_live(&mut self, key: LiveKey, _cx: &mut Context<Self>) {
        if key.automations && key.thread_id.is_some() {
            self.automation_watch = self.call(
                Call::WatchScheduledTasks,
                json!({}),
                Pending::AutomationWatch,
            );
            if self.automation_watch.is_none() {
                self.automations = Load::Failed("The connection is not ready.".to_owned());
            }
        }
        if key.servers && key.thread_id.is_some() {
            self.server_watch = self.call(
                Call::SubscribeDiscoveredLocalServers,
                json!({}),
                Pending::ServerWatch,
            );
            if self.server_watch.is_none() {
                self.servers = Load::Failed("The connection is not ready.".to_owned());
            }
        }
        if key.machine_load {
            self.request_host_resources();
            #[cfg(not(test))]
            {
                self.host_poll = Some(_cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_secs(15))
                            .await;
                        if this
                            .update(cx, |this, _| this.request_host_resources())
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            }
        }
    }

    fn request_host_resources(&mut self) {
        if self.host_request.is_none() {
            self.host_request =
                self.call(Call::GetHostResources, json!({}), Pending::HostResources);
            if self.host_request.is_none() && !matches!(self.host_resources, Load::Loaded(_)) {
                self.host_resources = Load::Failed("The connection is not ready.".to_owned());
            }
        }
    }

    pub fn close_popovers(&mut self) {
        self.editor_open = false;
        self.ref_open = false;
        self.git_open = false;
    }

    fn preferred(&self) -> Option<&'static str> {
        let props = self.props.as_ref()?;
        details::preferred_editor(self.pick.as_deref(), &props.editors)
    }

    pub fn last_editor(&self) -> Option<&str> {
        self.pick.as_deref()
    }

    fn open_in_editor(&mut self, editor: &'static str, cx: &mut Context<Self>) {
        let Some(props) = &self.props else { return };
        if self.pick.as_deref() != Some(editor) {
            DeviceSettings::remember_editor(editor);
            self.pick = Some(editor.to_owned());
        }
        let action = Action::OpenInEditor {
            cwd: props.cwd.clone(),
            editor: editor.to_owned(),
            token: None,
        };
        if self.actions.try_send(action).is_err() {
            eprintln!("[details] could not ask to open the editor");
        }
        cx.notify();
    }

    /// The web's `editor.openFavorite`.
    pub fn open_favorite(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.preferred() {
            self.open_in_editor(editor, cx);
        }
    }

    fn call(&mut self, call: Call, payload: Value, pending: Pending) -> Option<u64> {
        self.next_token += 1;
        let token = self.next_token;
        self.pending.insert(token, pending);
        let action = Action::Call {
            token,
            call,
            payload,
        };
        if self.actions.try_send(action).is_ok() {
            Some(token)
        } else {
            self.pending.remove(&token);
            eprintln!("[details] could not send the request");
            None
        }
    }

    pub fn refresh_status(&mut self) {
        let Some(cwd) = self.props.as_ref().map(|props| props.cwd.clone()) else {
            return;
        };
        self.call(
            Call::RefreshStatus,
            json!({"cwd": cwd, "localOnly": false}),
            Pending::Refresh,
        );
    }

    fn list_refs(&mut self, append: bool) {
        let Some(cwd) = self.props.as_ref().map(|props| props.cwd.clone()) else {
            return;
        };
        let mut payload = json!({"cwd": cwd, "limit": REF_PAGE});
        if !self.refs_query.is_empty() {
            payload["query"] = json!(self.refs_query);
        }
        if append {
            let Some(cursor) = self.refs.next_cursor else {
                return;
            };
            payload["cursor"] = json!(cursor);
        }
        self.refs_loading = true;
        self.refs_error = None;
        let query = self.refs_query.clone();
        self.call(Call::ListRefs, payload, Pending::Refs { query, append });
    }

    fn query_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        if query == self.refs_query {
            return;
        }
        self.refs_query = query;
        self.refs = Page::default();
        self.list_refs(false);
        cx.notify();
    }

    fn set_ref_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.ref_open = open;
        if open {
            self.refs_query.clear();
            self.refs = Page::default();
            self.search
                .update(cx, |state, cx| state.set_value("", window, cx));
            self.list_refs(false);
        }
        cx.notify();
    }

    fn switch_ref(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(cwd) = self.props.as_ref().map(|props| props.cwd.clone()) else {
            return;
        };
        self.ref_open = false;
        self.notice = None;
        self.call(
            Call::SwitchRef,
            json!({"cwd": cwd, "refName": name}),
            Pending::Switch,
        );
        cx.notify();
    }

    fn create_ref(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(cwd) = self.props.as_ref().map(|props| props.cwd.clone()) else {
            return;
        };
        self.ref_open = false;
        self.notice = None;
        self.call(
            Call::CreateRef,
            json!({"cwd": cwd, "refName": name, "switchRef": true}),
            Pending::Create,
        );
        cx.notify();
    }

    fn start_run(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.run = Some(Run {
            started: Instant::now(),
            progress: Progress::default(),
        });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |this, cx| {
                    cx.notify();
                    this.run.is_some()
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn finish(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        self.run = None;
        self.notice_epoch += 1;
        let epoch = self.notice_epoch;
        self.notice = Some(match outcome {
            Outcome::Success { title, description } => {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SUCCESS_VISIBLE).await;
                    this.update(cx, |this, cx| {
                        if this.notice_epoch == epoch {
                            this.notice = None;
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
                Notice::Success { title, description }
            }
            Outcome::Failed(message) => Notice::Error(message),
        });
        self.refresh_status();
        cx.notify();
    }

    /// `runGitAction`: one `git.runStackedAction` stream, its progress shown on the primary button.
    pub fn start_stacked(
        &mut self,
        action: GitAction,
        message: Option<String>,
        feature_branch: bool,
        file_paths: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        let Some(props) = &self.props else { return };
        if self.run.is_some() {
            return;
        }
        let mut payload = json!({
            "actionId": action_id(),
            "cwd": props.cwd,
            "action": action.wire(),
        });
        if let Some(message) = message.filter(|message| !message.trim().is_empty()) {
            payload["commitMessage"] = json!(message.trim());
        }
        if feature_branch {
            payload["featureBranch"] = json!(true);
        }
        if let Some(paths) = file_paths {
            payload["filePaths"] = json!(paths);
        }
        if let Some(id) = &props.thread_id {
            payload["threadId"] = json!(id);
        }
        if let Some(id) = &props.project_id {
            payload["projectId"] = json!(id);
        }
        self.start_run(cx);
        self.call(Call::RunStackedAction, payload, Pending::Stacked);
    }

    fn start_pull(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.props.as_ref().map(|props| props.cwd.clone()) else {
            return;
        };
        if self.run.is_some() {
            return;
        }
        self.start_run(cx);
        if let Some(run) = &mut self.run {
            run.progress.phase = Some(tr("Pulling latest changes..."));
        }
        self.call(Call::Pull, json!({"cwd": cwd}), Pending::Pull);
    }

    /// The outcome of a call the card sent.
    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let thread_id = self
            .props
            .as_ref()
            .and_then(|props| props.thread_id.clone());
        match event {
            CallEvent::Progress(value) => match self.pending.get(&token) {
                Some(Pending::Stacked) => {
                    if let Some(run) = &mut self.run
                        && let Some(outcome) = run.progress.apply(&value)
                    {
                        self.pending.remove(&token);
                        self.finish(outcome, cx);
                        return;
                    }
                }
                Some(Pending::AutomationWatch) => {
                    let tasks = settings_scheduled_tasks::decode_tasks(&value);
                    self.automations = Load::Loaded(
                        tasks
                            .into_iter()
                            .filter(|task| task.thread_id == thread_id)
                            .collect(),
                    );
                }
                Some(Pending::ServerWatch) => {
                    let servers = value
                        .get("servers")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(LocalServer::decode)
                        .filter(|server| {
                            thread_id
                                .as_deref()
                                .is_some_and(|thread_id| server.belongs_to(thread_id))
                        })
                        .collect();
                    self.servers = Load::Loaded(servers);
                }
                _ => {}
            },
            CallEvent::Done(value) => match self.pending.remove(&token) {
                Some(Pending::Refs { query, append }) => {
                    if query == self.refs_query {
                        let page = Page::decode(&value);
                        if append {
                            self.refs.refs.extend(page.refs);
                            self.refs.total = page.total;
                            self.refs.has_more = page.has_more;
                            self.refs.next_cursor = page.next_cursor;
                        } else {
                            self.refs = page;
                        }
                        self.refs_loading = false;
                    }
                }
                Some(Pending::Switch | Pending::Create) => self.refresh_status(),
                Some(Pending::Pull) => {
                    self.finish(git_actions::pull_outcome(&value), cx);
                    return;
                }
                Some(Pending::Stacked) => {
                    if self.run.is_some() {
                        self.finish(Progress::finished(&value), cx);
                        return;
                    }
                }
                Some(Pending::AutomationWatch) => {
                    if self.automation_watch != Some(token) {
                        return;
                    }
                    self.automation_watch = None;
                    if !matches!(self.automations, Load::Loaded(_)) {
                        self.automations = Load::Failed("The connection closed.".to_owned());
                    }
                }
                Some(Pending::ServerWatch) => {
                    if self.server_watch != Some(token) {
                        return;
                    }
                    self.server_watch = None;
                    if !matches!(self.servers, Load::Loaded(_)) {
                        self.servers = Load::Failed("The connection closed.".to_owned());
                    }
                }
                Some(Pending::HostResources) => {
                    if self.host_request == Some(token) {
                        self.host_request = None;
                        self.host_resources = HostResources::decode(&value).map_or_else(
                            || Load::Failed("Machine load is unavailable.".to_owned()),
                            Load::Loaded,
                        );
                    }
                }
                Some(Pending::ServerOpen) => {
                    if let Some(props) = self.props.as_ref().filter(|props| props.can_open_servers)
                        && let Some(id) = &props.thread_id
                        && let Ok(snapshot) = serde_json::from_value(value)
                    {
                        cx.emit(ServerPreviewOpened {
                            owner: crate::preview::Thread {
                                environment: props.environment_id.clone(),
                                id: id.clone(),
                            },
                            snapshot,
                        });
                    }
                }
                Some(
                    Pending::Refresh
                    | Pending::AutomationSetEnabled
                    | Pending::AutomationRunNow
                    | Pending::ServerStop,
                )
                | None => {}
            },
            CallEvent::Failed(message) => match self.pending.remove(&token) {
                Some(Pending::Refs { query, .. }) => {
                    if query == self.refs_query {
                        self.refs_loading = false;
                        self.refs_error = Some(message);
                    }
                }
                Some(Pending::Switch | Pending::Create) => {
                    self.notice = Some(Notice::Error(message));
                }
                Some(Pending::Pull | Pending::Stacked) => {
                    self.finish(Outcome::Failed(message), cx);
                    return;
                }
                Some(Pending::AutomationWatch) => {
                    if self.automation_watch == Some(token) {
                        self.automation_watch = None;
                        self.automations = Load::Failed(message);
                    }
                }
                Some(Pending::ServerWatch) => {
                    if self.server_watch == Some(token) {
                        self.server_watch = None;
                        self.servers = Load::Failed(message);
                    }
                }
                Some(Pending::HostResources) => {
                    if self.host_request == Some(token) {
                        self.host_request = None;
                        self.host_resources = Load::Failed(message);
                    }
                }
                Some(Pending::AutomationSetEnabled | Pending::AutomationRunNow) => {
                    self.notice = Some(Notice::Error(message));
                }
                Some(Pending::ServerStop | Pending::ServerOpen) => {
                    self.notice = Some(Notice::Error(message));
                }
                Some(Pending::Refresh) | None => {}
            },
        }
        cx.notify();
    }

    fn set_automation_enabled(&mut self, task: &Task, cx: &mut Context<Self>) {
        if !self.props.as_ref().is_some_and(|props| props.can_operate) {
            return;
        }
        self.call(
            Call::SetScheduledTaskEnabled,
            json!({"id": task.id, "enabled": !task.enabled}),
            Pending::AutomationSetEnabled,
        );
        cx.notify();
    }

    fn run_automation(&mut self, task: &Task, cx: &mut Context<Self>) {
        if !self.props.as_ref().is_some_and(|props| props.can_operate) || task.is_webhook() {
            return;
        }
        self.call(
            Call::RunScheduledTask,
            json!({"id": task.id}),
            Pending::AutomationRunNow,
        );
        cx.notify();
    }

    fn stop_server(&mut self, server: &LocalServer, cx: &mut Context<Self>) {
        let Some(pid) = server.pid else { return };
        if !self
            .props
            .as_ref()
            .is_some_and(|props| props.can_stop_servers)
        {
            return;
        }
        self.call(
            Call::StopLocalServer,
            json!({"pid": pid, "port": server.port}),
            Pending::ServerStop,
        );
        cx.notify();
    }

    /// The row's server must still be in the latest discovery snapshot. A row can outlive the
    /// server it was rendered for, and opening a stale target would aim the owner's browser at a
    /// port that may now belong to something else.
    fn discovered_server(&self, server: &LocalServer) -> Option<&LocalServer> {
        let Load::Loaded(servers) = &self.servers else {
            return None;
        };
        servers.iter().find(|candidate| {
            candidate.host == server.host
                && candidate.port == server.port
                && candidate.pid == server.pid
                && candidate.url == server.url
        })
    }

    fn open_server(
        &mut self,
        server: &LocalServer,
        owner: &crate::preview::Thread,
        cx: &mut Context<Self>,
    ) {
        let Some((url, discovered_url, thread_id, local)) = self.props.as_ref().and_then(|props| {
            if props.environment_id != owner.environment
                || props.thread_id.as_deref() != Some(owner.id.as_str())
            {
                return None;
            }
            let server = self.discovered_server(server)?;
            let url = server.browser_url(props)?;
            Some((
                url,
                server.url.clone(),
                props.thread_id.clone(),
                props.environment_is_local,
            ))
        }) else {
            return;
        };
        if local {
            cx.open_url(url.as_str());
            return;
        }
        let Some(thread_id) = thread_id else {
            return;
        };
        // The tab runs in the owning environment's server browser, which is on the same machine
        // as the discovered loopback. The owning connection enforces preview:operate.
        self.call(
            Call::OpenPreview,
            json!({
                "threadId": thread_id,
                "url": discovered_url,
                "runtime": "server",
                "reveal": true,
            }),
            Pending::ServerOpen,
        );
        cx.notify();
    }

    fn open_related(&mut self, related: &RelatedThread, cx: &mut Context<Self>) {
        let Some(environment) = self
            .props
            .as_ref()
            .map(|props| props.environment_id.clone())
        else {
            return;
        };
        if matches!(
            related.kind,
            RelationshipKind::Subagent | RelationshipKind::SideChat
        ) {
            cx.emit(OpenRelated {
                environment,
                thread_id: related.id.clone(),
                title: related.title.clone(),
            });
        } else {
            cx.emit(OpenThread {
                environment,
                thread_id: related.id.clone(),
            });
        }
    }

    /// A quick or menu action: the default ref confirms first, a commit with a dialog.
    fn request(&mut self, action: GitAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some(props) = self.props.clone() else {
            return;
        };
        let Some(status) = &props.status else { return };
        let local = &status.local;
        if git_actions::requires_default_branch_confirmation(action, local.is_default_ref) {
            let includes_commit = local.has_working_tree_changes
                && matches!(action, GitAction::CommitPush | GitAction::CommitPushPr);
            let branch = local.ref_name.clone().unwrap_or_default();
            let copy = git_actions::default_branch_dialog_copy(
                action,
                &branch,
                includes_commit,
                Terminology::of(Some(status)),
            );
            let unavailable =
                git_actions::feature_branch_unavailable_reason(&branch, includes_commit);
            self.open_default_branch_dialog(action, copy, unavailable, window, cx);
            return;
        }
        self.start_stacked(action, None, false, None, cx);
    }

    fn open_default_branch_dialog(
        &mut self,
        action: GitAction,
        copy: git_actions::DialogCopy,
        unavailable: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let card = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let run = |feature_branch: bool| {
                let card = card.clone();
                move |_: &_, window: &mut Window, cx: &mut App| {
                    window.close_dialog(cx);
                    card.update(cx, |card, cx| {
                        card.start_stacked(action, None, feature_branch, None, cx)
                    })
                    .ok();
                }
            };
            dialog.title(copy.title.clone()).w(px(440.)).child(
                v_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(copy.description.clone()),
                    )
                    .children(
                        unavailable
                            .clone()
                            .map(|reason| div().text_xs().text_color(muted).child(reason)),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .flex_wrap()
                            .child(
                                Button::new("default-ref-abort")
                                    .label(tr("Abort"))
                                    .outline()
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("default-ref-continue")
                                    .label(copy.continue_label.clone())
                                    .outline()
                                    .on_click(run(false)),
                            )
                            .child(
                                Button::new("default-ref-feature")
                                    .label(tr("Check out feature branch & continue"))
                                    .primary()
                                    .disabled(unavailable.is_some())
                                    .on_click(run(true)),
                            ),
                    ),
            )
        });
    }

    fn open_commit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(status) = self.props.as_ref().and_then(|props| props.status.clone()) else {
            return;
        };
        let card = cx.weak_entity();
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr("Leave empty to auto-generate"))
                .auto_grow(3, 8)
        });
        let state = cx.new(|_| CommitDialog {
            card,
            branch: status.local.ref_name.clone(),
            is_default: status.local.is_default_ref,
            files: status.local.files.clone(),
            excluded: HashSet::new(),
            editing: false,
            message,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title(tr("Commit changes"))
                .w(px(480.))
                .child(state.clone())
        });
    }

    fn pick_menu(&mut self, id: MenuId, window: &mut Window, cx: &mut Context<Self>) {
        self.git_open = false;
        cx.notify();
        match id {
            MenuId::Commit => self.open_commit_dialog(window, cx),
            MenuId::Push => self.request(GitAction::Push, window, cx),
            MenuId::Pr => self.request(GitAction::CreatePr, window, cx),
        }
    }
}

/// A random version 4 UUID for `actionId`.
fn action_id() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        bytes = nanos.to_le_bytes();
    }
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

pub(crate) fn tip(
    text: impl Into<gpui::SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    let text = text.into();
    move |window, cx| {
        Tooltip::new(text.clone())
            .text_xs()
            .py_1()
            .rounded(px(6.))
            .build(window, cx)
    }
}

/// The panel row hover fill: white 8% in dark, black 3.5% in light.
fn hover_fill(dark: bool) -> Hsla {
    if dark {
        gpui::white().opacity(0.08)
    } else {
        gpui::black().opacity(0.035)
    }
}

type TriggerBuild = Box<dyn FnOnce(bool, &App) -> AnyElement>;

/// A popover trigger styled by the card, which knows whether the popover is open.
#[derive(IntoElement)]
struct Trigger {
    open: bool,
    build: Option<TriggerBuild>,
}

impl Trigger {
    fn new(build: impl FnOnce(bool, &App) -> AnyElement + 'static) -> Self {
        Self {
            open: false,
            build: Some(Box::new(build)),
        }
    }
}

impl Selectable for Trigger {
    fn selected(self, _: bool) -> Self {
        self
    }

    fn is_selected(&self) -> bool {
        false
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl RenderOnce for Trigger {
    fn render(mut self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let build = self.build.take().expect("a trigger renders once");
        build(self.open, cx)
    }
}

/// The chevron segment of a split button.
fn chevron(
    id: &'static str,
    label: impl Into<gpui::SharedString> + 'static,
    open: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, foreground, fill) = (
        theme.muted_foreground,
        theme.foreground,
        hover_fill(theme.is_dark()),
    );
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w_8()
        .h_full()
        .flex_shrink_0()
        .rounded_r(px(8.))
        .cursor_pointer()
        .hover(move |style| style.bg(fill))
        .when(open, |chevron| chevron.bg(fill))
        .text_color(if open { foreground } else { muted })
        .tooltip(tip(label))
        .child(Icon::new(Icons::ChevronDown).size_4())
        .into_any_element()
}

/// A `h-8` panel row: the primary segment, a separator on hover, and the chevron. Like the web,
/// the row fills on hover and the hovered half stacks a second fill; an open menu keeps both.
fn split_row(
    group: &'static str,
    primary: impl IntoElement,
    chevron: impl IntoElement,
    open: bool,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    let (fill, separator) = (hover_fill(theme.is_dark()), theme.border);
    h_flex()
        .group(group)
        .h_8()
        .rounded(px(8.))
        .hover(move |style| style.bg(fill))
        .when(open, |row| row.bg(fill))
        .child(primary)
        .child(
            div()
                .w(px(1.))
                .h_4()
                .flex_shrink_0()
                .bg(separator.opacity(0.65))
                .when(!open, |line| {
                    line.opacity(0.)
                        .group_hover(group, |style| style.opacity(1.))
                }),
        )
        .child(chevron)
}

/// The primary segment of a split button: icon, label, `flex-1`.
fn primary_segment(
    id: &'static str,
    icon: impl IntoElement,
    label: String,
    enabled: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    let (foreground, fill) = (theme.foreground, hover_fill(theme.is_dark()));
    let label_selector = format!("{id}-label-{label}");
    h_flex()
        .id(id)
        .flex_1()
        .min_w_0()
        .h_full()
        .px(px(10.))
        .gap(px(10.))
        .rounded_l(px(8.))
        .when(enabled, |segment| {
            segment.cursor_pointer().hover(move |style| style.bg(fill))
        })
        .when(!enabled, |segment| segment.opacity(0.5).cursor_default())
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(foreground.opacity(0.8))
        .child(icon)
        .child(
            div()
                .debug_selector(move || label_selector.clone())
                .min_w_0()
                .truncate()
                .child(label),
        )
}

/// A plain `h-8` panel row.
fn panel_row(id: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    let (fill, foreground) = (hover_fill(theme.is_dark()), theme.foreground);
    h_flex()
        .id(id)
        .h_8()
        .px(px(10.))
        .gap(px(10.))
        .rounded(px(8.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(foreground.opacity(0.8))
        .hover(move |style| style.bg(fill))
}

fn row_icon(icon: Icons, cx: &App) -> Icon {
    Icon::new(icon)
        .size_4()
        .flex_shrink_0()
        .text_color(cx.theme().muted_foreground)
}

fn editor_mark(editor: &str, cx: &App) -> AnyElement {
    match editor_icon(editor, cx.theme().is_dark()) {
        Some(path) => img(path).size_4().flex_shrink_0().into_any_element(),
        None => row_icon(Icons::SquareArrowOutUpRight, cx).into_any_element(),
    }
}

fn quick_icon(kind: QuickKind, label: &str) -> Icons {
    match kind {
        QuickKind::Run(GitAction::Commit) => Icons::GitCommitHorizontal,
        QuickKind::Run(GitAction::Push | GitAction::CommitPush) | QuickKind::Publish => {
            Icons::CloudUpload
        }
        QuickKind::Run(GitAction::CreatePr | GitAction::CommitPushPr) => Icons::GitPullRequest,
        QuickKind::Pull => Icons::CloudDownload,
        QuickKind::Hint => match label {
            "Commit" => Icons::GitCommitHorizontal,
            "Push" => Icons::CloudUpload,
            _ => Icons::Info,
        },
    }
}

fn menu_icon(id: MenuId) -> Icons {
    match id {
        MenuId::Commit => Icons::GitCommitHorizontal,
        MenuId::Push => Icons::CloudUpload,
        MenuId::Pr => Icons::GitPullRequest,
    }
}

impl DetailsCard {
    fn open_in_section(
        &self,
        editors: &[&'static str],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let preferred = self.preferred();
        let view = cx.entity();
        let label = preferred.map_or_else(
            || key_or_text("9cabf6351248fa9d", "Open in editor"),
            |id| {
                let editor = details::editor_label(id);
                localized("e24e37b097fc521a", &[("editor", editor)])
                    .unwrap_or_else(|| format!("Open in {editor}"))
            },
        );
        let icon = match preferred {
            Some(id) => editor_mark(id, cx),
            None => row_icon(Icons::SquareArrowOutUpRight, cx).into_any_element(),
        };
        let primary = primary_segment("open-in-editor", icon, label, true, cx)
            .on_click(cx.listener(|this, _, _, cx| this.open_favorite(cx)));
        let editors = editors.to_vec();
        let open = self.editor_open;
        let popover = Popover::new("editor-menu")
            .anchor(Anchor::TopRight)
            .open(open)
            .p_0()
            .on_open_change({
                let view = view.clone();
                move |open, _, cx| {
                    view.update(cx, |this, cx| {
                        this.editor_open = *open;
                        cx.notify();
                    });
                }
            })
            .trigger(Trigger::new(move |open, cx| {
                chevron("editor-menu-trigger", tr("Choose editor"), open, cx)
            }))
            .content(move |_, _, cx| {
                let theme = cx.theme();
                let (foreground, muted, hover) =
                    (theme.foreground, theme.muted_foreground, theme.accent);
                v_flex()
                    .w(px(details::CARD_ROW_WIDTH))
                    .p_1()
                    .children(editors.iter().map(|&id| {
                        let view = view.clone();
                        h_flex()
                            .id(id)
                            .h_8()
                            .px_2()
                            .gap_2()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_sm()
                            .text_color(foreground)
                            .hover(move |style| style.bg(hover))
                            .child(editor_mark(id, cx))
                            .child(div().flex_1().truncate().child(details::editor_label(id)))
                            .when(preferred == Some(id), |row| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(muted)
                                        .child(details::OPEN_FAVORITE_SHORTCUT),
                                )
                            })
                            .on_click(move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.editor_open = false;
                                    this.pick = Some(id.to_owned());
                                    cx.notify();
                                });
                            })
                    }))
            });
        split_row("open-in-split", primary, popover, open, cx)
    }

    fn branch_row(&self, status: &VcsStatus, cx: &mut Context<Self>) -> AnyElement {
        let Some(props) = self.props.clone() else {
            return div().into_any_element();
        };
        let view = cx.entity();
        let label = status
            .local
            .ref_name
            .clone()
            .unwrap_or_else(|| tr("Select ref"));
        let snapshot = RefMenu {
            query: self.refs_query.clone(),
            page: self.refs.clone(),
            loading: self.refs_loading,
            error: self.refs_error.clone(),
            cwd: props.cwd,
            project_cwd: props.project_cwd,
            search: self.search.clone(),
            scroll: self.ref_scroll.clone(),
            can_create: true,
            on_pick: Rc::new({
                let view = view.clone();
                move |name, current, cx| {
                    view.update(cx, |this, cx| {
                        if current {
                            this.ref_open = false;
                            cx.notify();
                        } else {
                            this.switch_ref(name, cx);
                        }
                    });
                }
            }),
            on_create: Rc::new({
                let view = view.clone();
                move |name, cx| view.update(cx, |this, cx| this.create_ref(name, cx))
            }),
            on_more: Rc::new({
                let view = view.clone();
                move |cx| {
                    view.update(cx, |this, cx| {
                        if !this.refs_loading {
                            this.list_refs(true);
                            cx.notify();
                        }
                    })
                }
            }),
            footer: None,
        };
        Popover::new("ref-picker")
            .anchor(Anchor::TopRight)
            .open(self.ref_open)
            .p_0()
            .on_open_change({
                let view = view.clone();
                move |open, window, cx| {
                    view.update(cx, |this, cx| this.set_ref_open(*open, window, cx));
                }
            })
            .trigger(Trigger::new(move |_, cx| {
                panel_row("branch-trigger", cx)
                    .w_full()
                    .cursor_pointer()
                    .child(row_icon(Icons::GitBranch, cx))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .into_any_element()
            }))
            .content(move |_, window, cx| snapshot.render(window, cx))
            .into_any_element()
    }

    fn git_row(&self, status: &VcsStatus, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger, foreground) = (theme.muted_foreground, theme.danger, theme.foreground);
        if let Some(run) = &self.run {
            let seconds = run.started.elapsed().as_secs();
            return v_flex()
                .min_h_8()
                .px(px(10.))
                .py_1()
                .justify_center()
                .text_size(px(13.))
                .child(
                    h_flex()
                        .gap(px(10.))
                        .text_color(foreground.opacity(0.8))
                        .child(row_icon(Icons::CircleDotDashed, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(run.progress.label()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(git_actions::format_elapsed(seconds)),
                        ),
                )
                .children(run.progress.output.clone().map(|line| {
                    div()
                        .pl(px(26.))
                        .text_xs()
                        .text_color(muted)
                        .truncate()
                        .child(line)
                }))
                .into_any_element();
        }
        match &self.notice {
            Some(Notice::Success { title, description }) => {
                let row = panel_row("git-success", cx)
                    .child(Icon::new(Icons::Check).size_4().text_color(foreground))
                    .child(div().flex_1().min_w_0().truncate().child(title.clone()));
                return match description {
                    Some(text) => row.tooltip(tip(text.clone())).into_any_element(),
                    None => row.into_any_element(),
                };
            }
            Some(Notice::Error(message)) => {
                let view = cx.entity();
                return panel_row("git-error", cx)
                    .cursor_pointer()
                    .text_color(danger)
                    .child(Icon::new(Icons::CircleAlert).size_4().text_color(danger))
                    .child(div().flex_1().min_w_0().truncate().child(message.clone()))
                    .tooltip(tip(message.clone()))
                    .on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| {
                            this.notice = None;
                            cx.notify();
                        });
                    })
                    .into_any_element();
            }
            None => {}
        }
        let local = &status.local;
        let busy = self.run.is_some();
        let quick = git_actions::resolve_quick_action(
            Some(status),
            busy,
            local.is_default_ref,
            local.has_primary_remote,
        );
        let denied = quick.kind == QuickKind::Publish
            && !self.props.as_ref().is_some_and(|props| props.can_publish);
        let disabled = quick.disabled || denied;
        let hint = if denied {
            Some("This connection cannot publish repositories.".to_owned())
        } else {
            quick.hint.clone()
        };
        let icon = row_icon(quick_icon(quick.kind, &quick.label), cx);
        let mut primary =
            primary_segment("git-quick-action", icon, quick.label.clone(), !disabled, cx)
                .debug_selector(|| "git-quick-action".into());
        if disabled {
            if let Some(hint) = hint {
                primary = primary.tooltip(tip(hint));
            }
        } else {
            let kind = quick.kind;
            primary = primary.on_click(cx.listener(move |this, _, window, cx| match kind {
                QuickKind::Run(action) => this.request(action, window, cx),
                QuickKind::Pull => this.start_pull(cx),
                QuickKind::Publish => {
                    if let Some(props) = &this.props
                        && props.can_publish
                    {
                        cx.emit(OpenPublish(props.cwd.clone()));
                    }
                }
                QuickKind::Hint => {}
            }));
        }
        let items = git_actions::build_menu_items(Some(status), busy, local.has_primary_remote);
        let warning = menu_warning(status);
        let view = cx.entity();
        let popover = Popover::new("git-menu")
            .anchor(Anchor::TopRight)
            .open(self.git_open)
            .p_0()
            .on_open_change({
                let view = view.clone();
                move |open, _, cx| {
                    view.update(cx, |this, cx| {
                        this.git_open = *open;
                        if *open {
                            this.refresh_status();
                        }
                        cx.notify();
                    });
                }
            })
            .trigger(Trigger::new(move |open, cx| {
                chevron("git-menu-trigger", tr("Git actions"), open, cx)
            }))
            .content(move |_, _, cx| {
                let theme = cx.theme();
                let (foreground, muted, hover) =
                    (theme.foreground, theme.muted_foreground, theme.accent);
                v_flex()
                    .w(px(240.))
                    .p_1()
                    .children(items.iter().map(|item| {
                        let (view, id, disabled) = (view.clone(), item.id, item.disabled);
                        h_flex()
                            .id(match item.id {
                                MenuId::Commit => "git-menu-commit",
                                MenuId::Push => "git-menu-push",
                                MenuId::Pr => "git-menu-pr",
                            })
                            .h_8()
                            .px_2()
                            .gap_2()
                            .rounded(px(6.))
                            .text_sm()
                            .text_color(foreground)
                            .when(disabled, |row| row.opacity(0.5))
                            .when(!disabled, |row| {
                                row.cursor_pointer()
                                    .hover(move |style| style.bg(hover))
                                    .on_click(move |_, window, cx| {
                                        view.update(cx, |this, cx| this.pick_menu(id, window, cx));
                                    })
                            })
                            .child(Icon::new(menu_icon(item.id)).size_4().text_color(muted))
                            .child(div().flex_1().truncate().child(item.label.clone()))
                    }))
                    .children(warning.clone().map(|text| {
                        let selector = format!("details-git-warning-{text}");
                        div()
                            .debug_selector(move || selector.clone())
                            .px_2()
                            .py_1()
                            .text_xs()
                            .text_color(theme.warning)
                            .child(text)
                    }))
            });
        split_row("git-split", primary, popover, self.git_open, cx).into_any_element()
    }

    fn changes_row(&self, status: &VcsStatus, cx: &mut Context<Self>) -> impl IntoElement {
        let totals = status.changes_totals();
        let opens_diff = self
            .props
            .as_ref()
            .is_some_and(|props| props.thread_id.is_some());
        let open_diff = cx.listener(|_, _, _, cx| cx.emit(OpenDiff));
        let theme = cx.theme();
        let (muted, mono) = (theme.muted_foreground, theme.mono_font_family.clone());
        let count = |sign: char, count: u64, tint: Hsla| {
            div()
                .text_color(if count == 0 { muted } else { tint })
                .child(format!("{sign}{}", details::format_diff_count(count)))
        };
        panel_row("changes-row", cx)
            .when(opens_diff, |row| row.cursor_pointer().on_click(open_diff))
            .child(row_icon(Icons::FileDiff, cx))
            .child(div().flex_1().min_w_0().truncate().child(tr("Changes")))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .text_xs()
                    .font_family(mono)
                    .child(count('+', totals.insertions, gpui::rgb(0x22c55e).into()))
                    .child(count('-', totals.deletions, gpui::rgb(0xef4444).into())),
            )
    }

    fn usage_section(&self, limits: &Limits, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (muted, foreground) = (theme.muted_foreground, theme.foreground);
        let (danger, warning, fill) = (theme.danger, theme.warning, hover_fill(theme.is_dark()));
        let row = |id: usize| {
            h_flex()
                .id(("usage", id))
                .debug_selector(move || format!("details-usage-{id}"))
                .h_6()
                .px(px(10.))
                .gap_2()
                .rounded(px(6.))
                .text_xs()
                .hover(move |style| style.bg(fill))
        };
        if let Some(notice) = limits.notice() {
            return v_flex()
                .child(
                    row(0)
                        .text_color(muted)
                        .tooltip(tip(notice))
                        .child(div().flex_1().child(tr("Limits")))
                        .child(tr("Unavailable")),
                )
                .into_any_element();
        }
        let now = now_ms();
        v_flex()
            .children(limits.windows.iter().enumerate().map(|(index, window)| {
                let left = window.remaining_percent();
                let bar = match usage::tone(left) {
                    Some(Tone::Error) => danger,
                    Some(Tone::Warning) => warning,
                    None => foreground.opacity(0.8),
                };
                row(index)
                    .tooltip(tip(window.tooltip(now).join("\n")))
                    .child(
                        div()
                            .w(px(112.))
                            .flex_shrink_0()
                            .truncate()
                            .text_color(muted)
                            .child(window.label.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(3.))
                            .rounded_full()
                            .bg(muted.opacity(0.3))
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(bar)
                                    .min_w(px(6.))
                                    .w(relative(left.clamp(0, 100) as f32 / 100.)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(32.))
                            .flex_shrink_0()
                            .text_right()
                            .text_color(foreground.opacity(0.8))
                            .child(format!("{left}%")),
                    )
            }))
            .into_any_element()
    }

    fn heading(title: &str, cx: &App) -> AnyElement {
        div()
            .h_6()
            .px(px(10.))
            .flex()
            .items_center()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(title.to_owned())
            .into_any_element()
    }

    fn environment_section(&self, status: Option<&VcsStatus>, cx: &App) -> AnyElement {
        let Some(props) = self.props.as_ref() else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let workspace = if props.cwd == props.project_cwd {
            "Local workspace".to_owned()
        } else {
            tr("Worktree")
        };
        let branch = status
            .and_then(|status| status.local.ref_name.clone())
            .unwrap_or_else(|| props.project_name.clone().unwrap_or_default());
        v_flex()
            .child(
                panel_row("details-environment", cx)
                    .debug_selector(|| "details-environment".to_owned())
                    .child(row_icon(Icons::Server, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(props.environment_label.clone()),
                    ),
            )
            .child(
                panel_row("details-worktree", cx)
                    .debug_selector(|| "details-worktree".to_owned())
                    .child(row_icon(Icons::GitBranch, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(if branch.is_empty() {
                                workspace.to_owned()
                            } else {
                                format!("{workspace} · {branch}")
                            }),
                    )
                    .child(
                        div()
                            .max_w(px(90.))
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(props.project_name.clone().unwrap_or_default()),
                    ),
            )
            .into_any_element()
    }

    fn scripts_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(props) = self.props.as_ref() else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows = props.scripts.iter().map(|script| {
            let id = format!("details-script-{}", script.id);
            let run_id = format!("details-script-run-{}", script.id);
            let selector = id.clone();
            let run_selector = run_id.clone();
            let script_id = script.id.clone();
            h_flex()
                .id(id)
                .debug_selector(move || selector.clone())
                .h_8()
                .px(px(10.))
                .gap(px(10.))
                .rounded(px(8.))
                .hover(|style| style.bg(hover_fill(theme.is_dark())))
                .child(row_icon(Icons::SquareTerminal, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground.opacity(0.8))
                        .child(script.name.clone()),
                )
                .child(
                    Button::new(run_id)
                        .debug_selector(move || run_selector.clone())
                        .label("Run")
                        .ghost()
                        .xsmall()
                        .disabled(!props.can_run_scripts)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(RunProjectScript(script_id.clone()));
                        })),
                )
        });
        v_flex()
            .child(Self::heading(&tr("Project scripts"), cx))
            .children(rows)
            .child(div().h_0().text_color(muted))
            .into_any_element()
    }

    fn repositories_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(props) = self.props.as_ref() else {
            return div().into_any_element();
        };
        let is_dark = cx.theme().is_dark();
        let muted = cx.theme().muted_foreground;
        let foreground = cx.theme().foreground;
        let mono = cx.theme().mono_font_family.clone();
        let total = props.repositories.len();
        let shown = if self.show_all_repositories {
            total
        } else {
            total.min(4)
        };
        let hidden = total.saturating_sub(shown);
        let mut rows = Vec::new();
        for repository in props.repositories.iter().take(shown) {
            let path = repository.path.clone();
            let selector = format!("details-repository-{}", repository.path);
            let expanded = self.expanded_repositories.contains(&repository.path);
            let branch = repository.branch.clone().unwrap_or_else(|| {
                if repository.is_repo {
                    tr("Detached HEAD")
                } else {
                    tr("Not a Git repository")
                }
            });
            let toggle = repository.path.clone();
            let mut row = h_flex()
                .id(format!("details-repository-{}", repository.path))
                .debug_selector(move || selector.clone())
                .h_8()
                .px(px(10.))
                .gap(px(8.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|style| style.bg(hover_fill(is_dark)))
                .tooltip(tip(path.clone()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.expanded_repositories.remove(&toggle) {
                        this.expanded_repositories.insert(toggle.clone());
                    }
                    cx.notify();
                }))
                .child(
                    Icon::new(if expanded {
                        Icons::ChevronDown
                    } else {
                        Icons::ChevronRight
                    })
                    .size(px(12.))
                    .text_color(muted),
                )
                .child(row_icon(Icons::FolderGit, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(foreground.opacity(0.8))
                        .child(repository.name.clone()),
                )
                .child(
                    div()
                        .max_w(px(96.))
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(branch),
                );
            if repository.changed_files > 0 {
                row = row.child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1()
                        .text_xs()
                        .font_family(mono.clone())
                        .child(
                            div()
                                .text_color(gpui::rgb(0x22c55e))
                                .child(format!("+{}", repository.insertions)),
                        )
                        .child(
                            div()
                                .text_color(gpui::rgb(0xef4444))
                                .child(format!("-{}", repository.deletions)),
                        ),
                );
            }
            rows.push(row.into_any_element());
            if expanded {
                let detail = if repository.path == props.cwd {
                    props.status.as_ref().map(|status| {
                        v_flex()
                            .pl(px(28.))
                            .child(self.git_row(status, cx))
                            .into_any_element()
                    })
                } else {
                    None
                };
                rows.push(detail.unwrap_or_else(|| {
                    div()
                        .px(px(28.))
                        .py_1()
                        .text_xs()
                        .text_color(muted)
                        .child(repository.path.clone())
                        .into_any_element()
                }));
            }
        }
        if total > 4 {
            let label = if hidden > 0 {
                format_count("9d9449dceadb1b2c", "count", hidden as u64, &[])
                    .unwrap_or_else(|| format!("Show {hidden} more"))
            } else {
                tr("Show less")
            };
            let selector = format!("details-repositories-more-{label}");
            rows.push(
                div()
                    .id("details-repositories-more")
                    .debug_selector(|| "details-repositories-more".to_owned())
                    .h_8()
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(muted)
                    .hover(|style| style.bg(hover_fill(is_dark)))
                    .child(div().debug_selector(move || selector.clone()).child(label))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_all_repositories = !this.show_all_repositories;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        v_flex()
            .child(Self::heading(&tr("Repositories"), cx))
            .children(rows)
            .into_any_element()
    }

    fn servers_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(props) = self.props.as_ref() else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let body: AnyElement = match &self.servers {
            Load::Idle | Load::Loading => div().into_any_element(),
            Load::Failed(message) => div()
                .px(px(10.))
                .py_1()
                .text_xs()
                .text_color(theme.danger)
                .child(message.clone())
                .into_any_element(),
            Load::Loaded(servers) if servers.is_empty() => div().into_any_element(),
            Load::Loaded(servers) => {
                let total = servers.len();
                let mut rows: Vec<AnyElement> = servers
                    .iter()
                    .take(self.server_visible_count)
                    .map(|server| {
                        let label = format!("localhost:{}", server.port);
                        let detail = [
                            server.terminal_thread.as_ref().map(|_| tr("Terminal")),
                            server.agent_thread.as_ref().map(|_| tr("Agent")),
                            server.process_name.clone(),
                        ]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · ");
                        let stoppable = server.pid.is_some() && props.can_stop_servers;
                        let openable = server.browser_url(props).is_some();
                        let stop = server.clone();
                        let open = server.clone();
                        let selector = format!("details-server-{}", server.port);
                        let mut row = h_flex()
                            .id(format!("details-server-{}", server.port))
                            .debug_selector(move || selector.clone())
                            .h_8()
                            .px(px(10.))
                            .gap(px(10.))
                            .rounded(px(8.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground.opacity(0.8))
                            .hover(|style| style.bg(hover_fill(theme.is_dark())))
                            .child(row_icon(Icons::Globe, cx))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().truncate().child(label))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .font_weight(FontWeight::NORMAL)
                                            .text_color(muted)
                                            .child(detail),
                                    ),
                            );
                        if openable && let Some(thread_id) = &props.thread_id {
                            let owner = crate::preview::Thread {
                                environment: props.environment_id.clone(),
                                id: thread_id.clone(),
                            };
                            row = row.cursor_pointer().on_click(cx.listener(
                                move |this, _, _, cx| this.open_server(&open, &owner, cx),
                            ));
                        }
                        if stoppable {
                            let stop_selector = format!("details-server-stop-{}", server.port);
                            row = row.child(
                                Button::new(format!("details-server-stop-{}", server.port))
                                    .debug_selector(move || stop_selector.clone())
                                    .label(tr("Stop"))
                                    .ghost()
                                    .xsmall()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.stop_server(&stop, cx)
                                    })),
                            );
                        }
                        row.into_any_element()
                    })
                    .collect();
                if total > 4 {
                    let hidden = total.saturating_sub(self.server_visible_count);
                    let label = if hidden > 0 {
                        format_count("9d9449dceadb1b2c", "count", hidden.min(4) as u64, &[])
                            .unwrap_or_else(|| format!("Show {} more", hidden.min(4)))
                    } else {
                        tr("Show less")
                    };
                    let selector = format!("details-servers-more-{label}");
                    rows.push(
                        div()
                            .id("details-servers-more")
                            .debug_selector(|| "details-servers-more".to_owned())
                            .h_8()
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(muted)
                            .hover(|style| style.bg(hover_fill(theme.is_dark())))
                            .child(div().debug_selector(move || selector.clone()).child(label))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.server_visible_count < total {
                                    this.server_visible_count =
                                        (this.server_visible_count + 4).min(total);
                                } else {
                                    this.server_visible_count = 4;
                                }
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                v_flex().children(rows).into_any_element()
            }
        };
        if matches!(self.servers, Load::Loaded(ref servers) if servers.is_empty())
            || matches!(self.servers, Load::Idle)
        {
            return div().into_any_element();
        }
        v_flex()
            .child(Self::heading(&tr("Servers"), cx))
            .child(body)
            .into_any_element()
    }

    fn automations_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(props) = self.props.as_ref() else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let zone = crate::usage_data::Zone::detect();
        let now = now_ms();
        let body: AnyElement = match &self.automations {
            Load::Idle | Load::Loading => div().into_any_element(),
            Load::Failed(message) => div()
                .px(px(10.))
                .py_1()
                .text_xs()
                .text_color(theme.danger)
                .child(message.clone())
                .into_any_element(),
            Load::Loaded(tasks) if tasks.is_empty() => div().into_any_element(),
            Load::Loaded(tasks) => v_flex()
                .children(tasks.iter().map(|task| {
                    let toggle = task.clone();
                    let run = task.clone();
                    let selector = format!("details-automation-{}", task.id);
                    let toggle_selector = format!("details-automation-toggle-{}", task.id);
                    let run_selector = format!("details-automation-run-{}", task.id);
                    h_flex()
                        .id(format!("details-automation-{}", task.id))
                        .debug_selector(move || selector.clone())
                        .h_8()
                        .px(px(10.))
                        .gap(px(10.))
                        .rounded(px(8.))
                        .hover(|style| style.bg(hover_fill(theme.is_dark())))
                        .child(row_icon(Icons::CalendarClock, cx))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.foreground.opacity(0.8))
                                        .child(task.title.clone()),
                                )
                                .child(div().truncate().text_xs().text_color(muted).child(
                                    settings_scheduled_tasks::summary_line(task, now, &zone),
                                )),
                        )
                        .child(
                            Button::new(format!("details-automation-toggle-{}", task.id))
                                .debug_selector(move || toggle_selector.clone())
                                .label(if task.enabled {
                                    "Pause".to_owned()
                                } else {
                                    tr("Resume")
                                })
                                .ghost()
                                .xsmall()
                                .disabled(!props.can_operate)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_automation_enabled(&toggle, cx)
                                })),
                        )
                        .when(!task.is_webhook(), |row| {
                            row.child(
                                Button::new(format!("details-automation-run-{}", task.id))
                                    .debug_selector(move || run_selector.clone())
                                    .label("Run")
                                    .ghost()
                                    .xsmall()
                                    .disabled(!props.can_operate)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.run_automation(&run, cx)
                                    })),
                            )
                        })
                }))
                .into_any_element(),
        };
        if matches!(self.automations, Load::Loaded(ref tasks) if tasks.is_empty())
            || matches!(self.automations, Load::Idle)
        {
            return div().into_any_element();
        }
        v_flex()
            .child(Self::heading(&tr("Automations"), cx))
            .child(body)
            .into_any_element()
    }

    fn relationships_section(&self, side_chats: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(props) = self.props.as_ref() else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows: Vec<AnyElement> = props
            .relationships
            .iter()
            .filter(|related| (related.kind == RelationshipKind::SideChat) == side_chats)
            .map(|related| {
                let open = related.clone();
                let selector = format!("details-related-{}", related.id);
                let icon = match related.kind {
                    RelationshipKind::Parent => Icons::GitBranch,
                    RelationshipKind::Fork => Icons::GitBranch,
                    RelationshipKind::Subagent => Icons::Bot,
                    RelationshipKind::SideChat => Icons::MessagesSquare,
                };
                let status = if related.failed {
                    tr("Failed")
                } else if related.active {
                    key("d3287679a6193a80")
                } else {
                    key("552052a11ae4c14c")
                };
                h_flex()
                    .id(format!("details-related-{}", related.id))
                    .debug_selector(move || selector.clone())
                    .h_8()
                    .px(px(10.))
                    .gap(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|style| style.bg(hover_fill(theme.is_dark())))
                    .child(row_icon(icon, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground.opacity(0.8))
                            .child(related.title.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if related.failed { theme.danger } else { muted })
                            .child(status),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_related(&open, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        if rows.is_empty() {
            return div().into_any_element();
        }
        v_flex()
            .child(Self::heading(
                &if side_chats {
                    tr("Side chats")
                } else {
                    tr("Lineage")
                },
                cx,
            ))
            .children(rows)
            .into_any_element()
    }

    fn tasks_section(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(props) = self.props.as_ref() else {
            return div().into_any_element();
        };
        let Some(plan) = props.thread_details.tasks.as_ref() else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let done = plan.done();
        let count = format!("{done}/{}", plan.steps.len());
        let current = plan.current();
        let expanded = self.tasks_expanded && !compact;
        let shown: Vec<_> = if expanded {
            plan.steps.iter().collect()
        } else {
            current.into_iter().collect()
        };
        let rows = shown.into_iter().map(|step| {
            let (icon, color) = match step.status {
                crate::thread::TaskStepStatus::Completed => (Icons::Check, theme.success),
                crate::thread::TaskStepStatus::Running => (Icons::Play, theme.foreground),
                crate::thread::TaskStepStatus::Pending => (Icons::CircleDashed, muted),
            };
            h_flex()
                .h_6()
                .px(px(10.))
                .gap_2()
                .text_xs()
                .child(Icon::new(icon).size_3p5().text_color(color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(if step.status == crate::thread::TaskStepStatus::Completed {
                            muted
                        } else {
                            theme.foreground.opacity(0.8)
                        })
                        .child(step.text.clone()),
                )
                .children(
                    step.duration_ms.map(|duration| {
                        div().text_color(muted).child(format_duration_ms(duration))
                    }),
                )
        });
        let mut header = h_flex()
            .id("details-tasks-toggle")
            .debug_selector(|| "details-tasks-toggle".to_owned())
            .h_6()
            .px(px(10.))
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(muted)
                    .child(tr("Tasks")),
            )
            .child(div().text_xs().text_color(muted).child(count))
            .child(
                Icon::new(if expanded {
                    Icons::ChevronDown
                } else {
                    Icons::ChevronRight
                })
                .size_3()
                .text_color(muted),
            );
        if !compact {
            header = header
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.tasks_expanded = !this.tasks_expanded;
                    cx.notify();
                }));
        }
        let mut section = v_flex().child(header);
        if !compact || expanded {
            section = section.children(rows);
        } else if let Some(step) = current {
            section = section.child(
                div()
                    .px(px(10.))
                    .pb_1()
                    .text_xs()
                    .text_color(theme.foreground.opacity(0.8))
                    .child(step.text.clone()),
            );
        } else {
            section = section.child(
                div()
                    .px(px(10.))
                    .pb_1()
                    .text_xs()
                    .text_color(muted)
                    .child(tr("All done")),
            );
        }
        section.into_any_element()
    }

    fn context_section(&self, cx: &App) -> AnyElement {
        let Some(usage) = self
            .props
            .as_ref()
            .and_then(|props| props.thread_details.context.as_ref())
        else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let used = usage.used_percentage.map(|value| value as f32);
        let value = match usage.max_tokens {
            Some(max) => format!(
                "{} / {}",
                format_tokens(usage.used_tokens),
                format_tokens(max)
            ),
            None => format_tokens(usage.used_tokens),
        };
        let tone = used.map_or(theme.foreground.opacity(0.8), |used| {
            if used >= 90. {
                theme.danger
            } else if used >= 80. {
                theme.warning
            } else {
                theme.foreground.opacity(0.8)
            }
        });
        let detail = used.map_or_else(
            || {
                let tokens = usage.used_tokens.to_string();
                localized("c881c77ced4aa81e", &[("usedTokens", &tokens)])
                    .unwrap_or_else(|| format!("{tokens} tokens used"))
            },
            |used| {
                let used = format!("{used:.0}");
                localized("a082cfba804653ff", &[("used", &used)])
                    .unwrap_or_else(|| format!("{used}% used"))
            },
        );
        meter_row(
            "Context",
            Some("000eb0d8ff801e9b"),
            used,
            value,
            tone,
            detail,
            cx,
        )
    }

    fn machine_load_section(&self, cx: &App) -> AnyElement {
        let Load::Loaded(resources) = &self.host_resources else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let cpus = format_count("9086c514bf648d6b", "count", resources.cpu_count, &[])
            .unwrap_or_else(|| format!("{} CPUs", resources.cpu_count));
        let available = format_bytes(resources.available_memory_bytes);
        let memory_tooltip = localized("1c528b5b00db717f", &[("available", &available)])
            .unwrap_or_else(|| format!("{available} available"));
        let mut rows = vec![
            meter_row(
                "CPU",
                Some("a249c54a2e2de3b4"),
                resources.cpu_utilization.map(|value| (value * 100.) as f32),
                resources.cpu_utilization.map_or_else(
                    || tr("Unavailable"),
                    |value| format!("{:.0}%", value * 100.),
                ),
                theme.foreground.opacity(0.8),
                cpus,
                cx,
            ),
            meter_row(
                "Memory",
                Some("74e11fa4858279e7"),
                (resources.total_memory_bytes > 0).then(|| {
                    resources
                        .total_memory_bytes
                        .saturating_sub(resources.available_memory_bytes) as f32
                        / resources.total_memory_bytes as f32
                        * 100.
                }),
                format!(
                    "{} / {}",
                    format_bytes(
                        resources
                            .total_memory_bytes
                            .saturating_sub(resources.available_memory_bytes),
                    ),
                    format_bytes(resources.total_memory_bytes)
                ),
                theme.foreground.opacity(0.8),
                memory_tooltip,
                cx,
            ),
        ];
        if let (Some(free), Some(total)) = (resources.disk_free_bytes, resources.disk_total_bytes)
            && total > 0
        {
            let free_label = format_bytes(free);
            let total_label = format_bytes(total);
            let detail = localized(
                "dad537d19fd2b20d",
                &[("free", &free_label), ("total", &total_label)],
            )
            .unwrap_or_else(|| format!("{free_label} free of {total_label}"));
            rows.push(meter_row(
                "Disk",
                Some("b4d3e3d43fd03323"),
                Some(total.saturating_sub(free) as f32 / total as f32 * 100.),
                format!(
                    "{} / {}",
                    format_bytes(total.saturating_sub(free)),
                    format_bytes(total)
                ),
                theme.foreground.opacity(0.8),
                detail,
                cx,
            ));
        }
        v_flex().children(rows).into_any_element()
    }
}

fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.)
    } else {
        tokens.to_string()
    }
}

fn format_duration_ms(duration_ms: u64) -> String {
    let seconds = duration_ms / 1000;
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m");
    }
    format!("{}h", minutes / 60)
}

fn format_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024. * 1024. * 1024.;
    const MIB: f64 = 1024. * 1024.;
    let bytes = bytes as f64;
    if bytes >= GIB {
        format!("{:.1} GB", bytes / GIB)
    } else {
        format!("{:.0} MB", bytes / MIB)
    }
}

fn meter_row(
    label: &'static str,
    catalog_key: Option<&'static str>,
    fill: Option<f32>,
    value: String,
    tone: Hsla,
    tooltip: String,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let tooltip_selector = format!("{label}-tooltip-{tooltip}");
    let label = catalog_key.map_or_else(|| tr(label), |key| key_or_text(key, label));
    h_flex()
        .id(label.clone())
        .debug_selector({
            let selector = label.clone();
            move || selector.clone()
        })
        .h_6()
        .px(px(10.))
        .gap_2()
        .rounded(px(6.))
        .text_xs()
        .hover(|style| style.bg(hover_fill(theme.is_dark())))
        .tooltip(tip(tooltip))
        .child(
            div()
                .w(px(72.))
                .flex_shrink_0()
                .text_color(muted)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(px(3.))
                .rounded_full()
                .bg(muted.opacity(0.3))
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .bg(tone)
                        .min_w(px(if fill.is_some() { 6. } else { 0. }))
                        .w(relative(fill.unwrap_or(0.).clamp(0., 100.) / 100.)),
                ),
        )
        .child(
            div()
                .min_w(px(80.))
                .text_right()
                .text_color(theme.foreground.opacity(0.8))
                .child(value),
        )
        .child(
            div()
                .w_0()
                .h_0()
                .debug_selector(move || tooltip_selector.clone()),
        )
        .into_any_element()
}

/// The warning under the menu: a detached HEAD or a branch behind its upstream.
fn menu_warning(status: &VcsStatus) -> Option<String> {
    let terminology = Terminology::of(Some(status));
    if status.local.ref_name.is_none() {
        let term = if status.local.provider_kind.as_deref() == Some("gitlab") {
            "mr"
        } else {
            "other"
        };
        return format_select("e6283a02e2eee449", "term", term, &[]).or_else(|| {
            Some(format!(
                "Detached HEAD: create and check out a branch to enable push and {} actions.",
                terminology.singular
            ))
        });
    }
    (status.remote.behind > 0).then(|| tr("Behind upstream. Pull/rebase first."))
}

impl Render for DetailsCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(props) = self.props.clone() else {
            return div().into_any_element();
        };
        let status = props.status.as_ref();
        let usage_rows = props.limits.as_ref().map_or(0, |limits| {
            if limits.notice().is_some() {
                1
            } else {
                limits.windows.len()
            }
        });
        let lineage_rows = props
            .relationships
            .iter()
            .filter(|related| related.kind != RelationshipKind::SideChat)
            .count();
        let side_chat_rows = props
            .relationships
            .iter()
            .filter(|related| related.kind == RelationshipKind::SideChat)
            .count();
        let automation_rows = match &self.automations {
            Load::Loaded(tasks) => tasks.len(),
            Load::Failed(_) => 1,
            _ => 0,
        };
        let server_rows = match &self.servers {
            Load::Loaded(servers) => servers.len(),
            Load::Failed(_) => 1,
            _ => 0,
        };
        let inputs = Inputs {
            has_cwd: true,
            is_repo: status.is_some_and(|status| status.local.is_repo),
            has_editors: !props.editors.is_empty(),
            quiet_empty_draft: self.run.is_none()
                && details::quiet_empty_draft(props.has_run, status),
            git_activity: self.run.is_some() || matches!(self.notice, Some(Notice::Success { .. })),
            usage_rows,
            environment_rows: (!props.environment_label.is_empty()) as usize * 2,
            scripts_rows: props.scripts.len(),
            repositories_rows: props.repositories.len(),
            servers_rows: server_rows,
            automations_rows: automation_rows,
            lineage_rows,
            side_chat_rows,
            task_rows: props
                .thread_details
                .tasks
                .as_ref()
                .map_or(0, |plan| plan.steps.len().max(1)),
            context_rows: props.thread_details.context.is_some() as usize,
            machine_load_rows: matches!(self.host_resources, Load::Loaded(_)) as usize * 3,
        };
        let density = details::density_for(props.max_height, inputs);
        let appearance = props.appearance.clone();
        let visible = |key: &str| {
            THREAD_ITEMS
                .iter()
                .find(|item| item.key == key)
                .is_some_and(|item| appearance.item_on(item))
        };
        let mut show = Show::resolve(density, inputs);
        show.open_in &= visible("openIn");
        show.branch &= visible("branch");
        show.git_actions &= visible("gitActions");
        show.changes &= visible("changes");
        show.usage &= visible("usage");
        show.environment &= visible("environment");
        show.scripts &= visible("scripts");
        show.repositories &= visible("repositories");
        show.servers &= visible("servers");
        show.automations &= visible("automations");
        show.lineage &= visible("lineage");
        show.side_chats &= visible("sideChats");
        show.tasks &= visible("tasks");
        show.context &= visible("context");
        show.machine_load &= visible("machineLoad");
        if show.is_empty() {
            return div().into_any_element();
        }
        let order = appearance.thread_order.clone();
        let group_of = |block: &str| {
            THREAD_BLOCKS
                .iter()
                .find(|candidate| candidate.id == block)
                .map_or("", |candidate| candidate.group)
        };
        let mut blocks: Vec<(&str, AnyElement)> = Vec::new();
        for block in &order {
            let element = match block.as_str() {
                "environment" if show.environment => Some(self.environment_section(status, cx)),
                "openIn" if show.open_in => {
                    Some(self.open_in_section(&props.editors, cx).into_any_element())
                }
                "scripts" if show.scripts => Some(self.scripts_section(cx)),
                "branch" if show.branch => status.map(|status| self.branch_row(status, cx)),
                "git" if status.is_some() && (show.git_actions || show.changes) => {
                    let status = status.expect("checked above");
                    let mut rows = Vec::new();
                    if show.git_actions {
                        rows.push(self.git_row(status, cx));
                    }
                    if show.changes {
                        rows.push(self.changes_row(status, cx).into_any_element());
                    }
                    Some(v_flex().children(rows).into_any_element())
                }
                "repositories" if show.repositories => Some(self.repositories_section(cx)),
                "servers" if show.servers => Some(self.servers_section(cx)),
                "automations" if show.automations => Some(self.automations_section(cx)),
                "relationships" if show.lineage || show.side_chats => {
                    let mut rows = Vec::new();
                    if show.lineage {
                        rows.push(self.relationships_section(false, cx));
                    }
                    if show.side_chats {
                        rows.push(self.relationships_section(true, cx));
                    }
                    Some(v_flex().children(rows).into_any_element())
                }
                "tasks" if show.tasks => Some(self.tasks_section(density != Density::Full, cx)),
                "usage" if show.usage => props
                    .limits
                    .as_ref()
                    .map(|limits| self.usage_section(limits, cx)),
                "context" if show.context => Some(self.context_section(cx)),
                "machineLoad" if show.machine_load => Some(self.machine_load_section(cx)),
                _ => None,
            };
            if let Some(element) = element {
                blocks.push((group_of(block), element));
            }
        }
        let mut sections: Vec<AnyElement> = Vec::new();
        let mut group: Option<&'static str> = None;
        let mut grouped: Vec<AnyElement> = Vec::new();
        for (block_group, element) in blocks {
            if !block_group.is_empty() && group == Some(block_group) {
                grouped.push(element);
                continue;
            }
            if !grouped.is_empty() {
                sections.push(
                    v_flex()
                        .children(std::mem::take(&mut grouped))
                        .into_any_element(),
                );
            }
            if block_group.is_empty() {
                sections.push(element);
                group = None;
            } else {
                group = Some(block_group);
                grouped.push(element);
            }
        }
        if !grouped.is_empty() {
            sections.push(v_flex().children(grouped).into_any_element());
        }
        let theme = cx.theme();
        let divider = theme.border;
        let last = sections.len().saturating_sub(1);
        let body = sections.into_iter().enumerate().map(|(index, section)| {
            v_flex()
                .pt_2()
                .pb(px(10.))
                .px_2()
                .when(density == Density::Full && index < last, |wrap| {
                    wrap.border_b_1().border_color(divider)
                })
                .child(section)
        });
        div()
            .id("thread-details-card")
            .debug_selector(|| "thread-details-card".to_owned())
            .w(px(details::CARD_WIDTH))
            .max_h(px(props.max_height))
            .overflow_y_scroll()
            .rounded(px(16.))
            .border_1()
            .border_color(gpui::white().opacity(0.05))
            .bg(theme.secondary.opacity(0.8))
            .shadow_lg()
            .children(body)
            .into_any_element()
    }
}

/// The web's `CommitDialog` body: the branch, the files to include, and the message.
struct CommitDialog {
    card: WeakEntity<DetailsCard>,
    branch: Option<String>,
    is_default: bool,
    files: Vec<ChangedFile>,
    excluded: HashSet<String>,
    editing: bool,
    message: Entity<TextareaState>,
}

impl CommitDialog {
    fn selected(&self) -> Vec<&ChangedFile> {
        self.files
            .iter()
            .filter(|file| !self.excluded.contains(&file.path))
            .collect()
    }

    fn submit(&self, feature_branch: bool, window: &mut Window, cx: &mut App) {
        let paths = (!self.excluded.is_empty()).then(|| {
            self.selected()
                .iter()
                .map(|file| file.path.clone())
                .collect()
        });
        let message = self.message.read(cx).value().to_string();
        window.close_dialog(cx);
        self.card
            .update(cx, |card, cx| {
                card.start_stacked(GitAction::Commit, Some(message), feature_branch, paths, cx)
            })
            .ok();
    }
}

impl Render for CommitDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, warning, border) = (theme.muted_foreground, theme.warning, theme.border);
        let mono = theme.mono_font_family.clone();
        let selected = self.selected();
        let none_selected = selected.is_empty();
        let lines = selected.iter().fold((0, 0), |(ins, del), file| {
            (ins + file.lines.insertions, del + file.lines.deletions)
        });
        let total = if none_selected {
            "none".to_owned()
        } else {
            format!(
                "{} of {} files  +{} -{}",
                selected.len(),
                self.files.len(),
                details::format_diff_count(lines.0),
                details::format_diff_count(lines.1)
            )
        };
        let editing = self.editing;
        let entity = cx.entity();
        let files = self.files.iter().enumerate().map(|(index, file)| {
            let (entity, path) = (entity.clone(), file.path.clone());
            let included = !self.excluded.contains(&file.path);
            h_flex()
                .gap_2()
                .h_6()
                .text_xs()
                .when(editing, |row| {
                    row.child(
                        Checkbox::new(("commit-file", index))
                            .checked(included)
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    if !this.excluded.remove(&path) {
                                        this.excluded.insert(path.clone());
                                    }
                                    cx.notify();
                                });
                            }),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(mono.clone())
                        .when(!included, |label| label.text_color(muted))
                        .child(file.path.clone()),
                )
                .child(div().text_color(gpui::rgb(0x22c55e)).child(format!(
                    "+{}",
                    details::format_diff_count(file.lines.insertions)
                )))
                .child(div().text_color(gpui::rgb(0xef4444)).child(format!(
                    "-{}",
                    details::format_diff_count(file.lines.deletions)
                )))
        });
        let toggle = entity.clone();
        v_flex()
            .gap_3()
            .child(div().text_sm().text_color(muted).child(tr(
                "Review and confirm your commit. Leave the message blank to auto-generate one.",
            )))
            .child(
                v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(border)
                    .text_sm()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().text_color(muted).child(tr("Branch")))
                            .child(
                                div().font_weight(FontWeight::MEDIUM).child(
                                    self.branch
                                        .clone()
                                        .unwrap_or_else(|| "(detached HEAD)".to_owned()),
                                ),
                            )
                            .when(self.is_default, |row| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .text_color(warning)
                                        .child(tr("Default branch")),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().text_color(muted).child(tr("Files")))
                            .child(div().flex_1().text_xs().text_color(muted).child(total))
                            .when(self.files.len() > 1, |row| {
                                row.child(
                                    Button::new("commit-edit")
                                        .label(if editing { tr("Done") } else { tr("Edit") })
                                        .ghost()
                                        .xsmall()
                                        .on_click(move |_, _, cx| {
                                            toggle.update(cx, |this, cx| {
                                                this.editing = !this.editing;
                                                cx.notify();
                                            });
                                        }),
                                )
                            }),
                    )
                    .child(
                        v_flex()
                            .id("commit-files")
                            .max_h(px(200.))
                            .overflow_y_scroll()
                            .children(files),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr("Commit message (optional)")),
                    )
                    .child(Textarea::new(&self.message)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("commit-cancel")
                            .label(tr("Cancel"))
                            .outline()
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("commit-new-branch")
                            .label(tr("Commit on new branch"))
                            .outline()
                            .disabled(none_selected)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.submit(true, window, cx)),
                            ),
                    )
                    .child(
                        Button::new("commit-confirm")
                            .label(key("e97081b544864b59"))
                            .primary()
                            .disabled(none_selected)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.submit(false, window, cx)),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_appearance::{EnvironmentIdentification, THREAD_ITEMS};
    use crate::sidebar_row_layout::Layout;
    use crate::thread::{ContextUsage, TaskPlan, TaskStep, TaskStepStatus};
    use crate::usage::{Kind, Limits, Window};
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn appearance(enabled: &[&str]) -> Arc<RuntimeAppearance> {
        Arc::new(RuntimeAppearance {
            chat_width: crate::settings_appearance::ChatWidth::Comfortable,
            html_preview_width: crate::settings_appearance::HtmlPreviewWidth::Chat,
            environment_identification: EnvironmentIdentification::Artwork,
            thread_items: THREAD_ITEMS
                .iter()
                .map(|item| (item.key.to_owned(), enabled.contains(&item.key)))
                .collect(),
            thread_usage_flag: false,
            thread_order: crate::settings_appearance::default_thread_order(),
            sidebar_row_layout: Layout::default(),
        })
    }

    fn script() -> Script {
        Script {
            id: "build".to_owned(),
            name: "Build".to_owned(),
            command: "bun run build".to_owned(),
            icon: "play".to_owned(),
            run_on_worktree_create: false,
            wait_for_setup: false,
            run_on_settle: false,
            stop_on_settle: false,
            preview_url: String::new(),
            auto_open_preview: false,
            close_on_success: false,
        }
    }

    fn limits() -> Limits {
        Limits {
            windows: vec![Window {
                id: "session".to_owned(),
                kind: Kind::Session,
                label: "Session".to_owned(),
                used_percent: 25.,
                resets_at: None,
                duration_mins: None,
            }],
            unavailable: None,
            checked_at: None,
            fingerprint: None,
            reset_credits: None,
            external: None,
        }
    }

    fn repository(index: usize) -> Repository {
        Repository {
            name: format!("repo-{index}"),
            path: format!("/work/repo-{index}"),
            branch: Some("main".to_owned()),
            is_repo: true,
            changed_files: 0,
            insertions: 0,
            deletions: 0,
        }
    }

    fn server(index: u64) -> LocalServer {
        LocalServer {
            host: "127.0.0.1".to_owned(),
            port: 3000 + index,
            url: format!("http://127.0.0.1:{}", 3000 + index),
            process_name: Some("vite".to_owned()),
            pid: Some(1000 + index),
            terminal_thread: Some("thread-1".to_owned()),
            agent_thread: None,
        }
    }

    fn detached_gitlab_status() -> VcsStatus {
        VcsStatus::apply(
            None,
            &serde_json::json!({"_tag": "snapshot", "local": {
                "isRepo": true,
                "hasPrimaryRemote": true,
                "isDefaultRef": false,
                "refName": null,
                "hasWorkingTreeChanges": false,
                "workingTree": {"files": [], "insertions": 0, "deletions": 0},
                "sourceControlProvider": {"kind": "gitlab"},
            }, "remote": {
                "hasUpstream": true,
                "aheadCount": 0,
                "behindCount": 0,
                "pr": null,
            }}),
        )
        .expect("status")
    }

    fn props(actions: ActionSender, enabled: &[&str]) -> Props {
        Props {
            cwd: "/work/app".to_owned(),
            project_cwd: "/work/app".to_owned(),
            status: None,
            editors: vec!["vscode"],
            limits: None,
            thread_id: Some("thread-1".to_owned()),
            project_id: Some("project".to_owned()),
            has_run: true,
            can_publish: true,
            max_height: 1200.,
            appearance: appearance(enabled),
            sender: actions,
            environment_id: "environment-1".to_owned(),
            environment_label: "Studio".to_owned(),
            environment_is_local: true,
            live_generation: Some(1),
            project_name: Some("App".to_owned()),
            scripts: vec![script()],
            repositories: vec![Repository {
                name: "app".to_owned(),
                path: "/work/app".to_owned(),
                branch: Some("main".to_owned()),
                is_repo: true,
                changed_files: 2,
                insertions: 10,
                deletions: 3,
            }],
            relationships: vec![
                RelatedThread {
                    id: "parent-1".to_owned(),
                    project_id: "project".to_owned(),
                    title: "Parent thread".to_owned(),
                    kind: RelationshipKind::Parent,
                    active: false,
                    failed: false,
                },
                RelatedThread {
                    id: "side-1".to_owned(),
                    project_id: "project".to_owned(),
                    title: "Side chat".to_owned(),
                    kind: RelationshipKind::SideChat,
                    active: true,
                    failed: false,
                },
            ],
            thread_details: ThreadDetails {
                tasks: Some(TaskPlan {
                    steps: vec![
                        TaskStep {
                            text: "Inspect the card".to_owned(),
                            status: TaskStepStatus::Completed,
                            duration_ms: Some(1200),
                        },
                        TaskStep {
                            text: "Render the sections".to_owned(),
                            status: TaskStepStatus::Running,
                            duration_ms: None,
                        },
                    ],
                }),
                context: Some(ContextUsage {
                    used_tokens: 42_000,
                    max_tokens: Some(128_000),
                    used_percentage: Some(32.8),
                    auto_compact_threshold: Some(100_000),
                    updated_at: "2026-12-14T00:00:00Z".to_owned(),
                }),
            },
            can_operate: true,
            can_run_scripts: true,
            can_open_servers: true,
            can_stop_servers: true,
        }
    }

    fn mount(
        cx: &mut TestAppContext,
        props: Props,
    ) -> (Entity<DetailsCard>, &mut VisualTestContext) {
        cx.update(gpui_component::init);
        let (card, cx) =
            cx.add_window_view(|window, cx| DetailsCard::new(props.sender.clone(), window, cx));
        cx.update(|_, cx| card.update(cx, |card, cx| card.sync(props, cx)));
        (card, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, Modifiers::default());
        draw(cx);
    }

    fn take_calls(receiver: &async_channel::Receiver<Action>) -> Vec<(u64, Call, Value)> {
        std::iter::from_fn(|| receiver.try_recv().ok())
            .filter_map(|action| match action {
                Action::Call {
                    token,
                    call,
                    payload,
                } => Some((token, call, payload)),
                _ => None,
            })
            .collect()
    }

    fn token_for(calls: &[(u64, Call, Value)], wanted: Call) -> u64 {
        calls
            .iter()
            .find_map(|(token, call, _)| (*call == wanted).then_some(*token))
            .unwrap_or_else(|| panic!("missing {wanted:?} call"))
    }

    fn feed(card: &Entity<DetailsCard>, cx: &mut VisualTestContext, token: u64, event: CallEvent) {
        cx.update(|_, cx| card.update(cx, |card, cx| card.on_call(token, event, cx)));
        draw(cx);
    }

    fn feed_live(
        card: &Entity<DetailsCard>,
        cx: &mut VisualTestContext,
        calls: &async_channel::Receiver<Action>,
    ) {
        let calls = take_calls(calls);
        feed(
            card,
            cx,
            token_for(&calls, Call::WatchScheduledTasks),
            CallEvent::Progress(json!({"tasks": [{
                "id": "task-1",
                "title": "Nightly checks",
                "prompt": "Check the build",
                "enabled": true,
                "schedule": {"type": "interval", "everyMs": 60000},
                "projectId": "project",
                "threadId": "thread-1",
                "nextRunAt": null,
                "lastRunStatus": "never"
            }]})),
        );
        feed(
            card,
            cx,
            token_for(&calls, Call::SubscribeDiscoveredLocalServers),
            CallEvent::Progress(json!({"servers": [{
                "host": "127.0.0.1",
                "port": 3000,
                "url": "http://127.0.0.1:3000",
                "processName": "vite",
                "pid": 1234,
                "terminal": {"threadId": "thread-1", "terminalId": "terminal-1"}
            }]})),
        );
        feed(
            card,
            cx,
            token_for(&calls, Call::GetHostResources),
            CallEvent::Done(json!({
                "cpuUtilization": 0.25,
                "cpuCount": 8,
                "availableMemoryBytes": 8u64 * 1024 * 1024 * 1024,
                "totalMemoryBytes": 16u64 * 1024 * 1024 * 1024,
                "diskFreeBytes": 100u64 * 1024 * 1024 * 1024,
                "diskTotalBytes": 500u64 * 1024 * 1024 * 1024
            })),
        );
    }

    #[gpui::test]
    fn the_mounted_card_renders_every_available_section_in_order(cx: &mut TestAppContext) {
        let (actions, receiver) = async_channel::unbounded();
        let (card, cx) = mount(
            cx,
            props(
                actions,
                &[
                    "environment",
                    "openIn",
                    "scripts",
                    "repositories",
                    "servers",
                    "automations",
                    "lineage",
                    "sideChats",
                    "tasks",
                    "context",
                    "machineLoad",
                ],
            ),
        );
        feed_live(&card, cx, &receiver);
        for selector in [
            "details-environment",
            "details-worktree",
            "details-script-build",
            "details-repository-/work/app",
            "details-server-3000",
            "details-automation-task-1",
            "details-related-parent-1",
            "details-related-side-1",
            "details-tasks-toggle",
            "Context",
            "CPU",
            "Memory",
            "Disk",
        ] {
            assert!(cx.debug_bounds(selector).is_some(), "missing {selector}");
        }
        let mut top = |selector: &'static str| cx.debug_bounds(selector).unwrap().top();
        assert!(top("details-environment") < top("details-script-build"));
        assert!(top("details-script-build") < top("details-repository-/work/app"));
        assert!(top("details-repository-/work/app") < top("details-server-3000"));
        assert!(top("details-server-3000") < top("details-automation-task-1"));
        assert!(top("details-automation-task-1") < top("details-tasks-toggle"));
        assert!(top("details-tasks-toggle") < top("Context"));
        assert!(top("Context") < top("CPU"));
    }

    #[gpui::test]
    fn empty_sections_stay_unmounted(cx: &mut TestAppContext) {
        let (actions, _receiver) = async_channel::unbounded();
        let mut props = props(
            actions,
            &["environment", "scripts", "servers", "machineLoad"],
        );
        props.thread_id = None;
        props.environment_label.clear();
        props.editors.clear();
        props.scripts.clear();
        props.repositories.clear();
        props.relationships.clear();
        props.thread_details = ThreadDetails::default();
        let (_card, cx) = mount(cx, props);
        draw(cx);
        assert!(cx.debug_bounds("details-environment").is_none());
        assert!(cx.debug_bounds("details-script-build").is_none());
        assert!(cx.debug_bounds("details-server-3000").is_none());
        assert!(cx.debug_bounds("CPU").is_none());
    }

    #[gpui::test]
    fn mounted_rows_emit_owning_actions(cx: &mut TestAppContext) {
        let (actions, receiver) = async_channel::unbounded();
        let (card, cx) = mount(
            cx,
            props(
                actions,
                &[
                    "openIn",
                    "scripts",
                    "servers",
                    "automations",
                    "lineage",
                    "sideChats",
                    "tasks",
                    "machineLoad",
                ],
            ),
        );
        feed_live(&card, cx, &receiver);
        let scripts = Rc::new(RefCell::new(Vec::new()));
        let opened = Rc::new(RefCell::new(Vec::new()));
        let related = Rc::new(RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            cx.subscribe(&card, {
                let scripts = scripts.clone();
                move |_, event: &RunProjectScript, _| scripts.borrow_mut().push(event.0.clone())
            })
            .detach();
            cx.subscribe(&card, {
                let opened = opened.clone();
                move |_, event: &OpenThread, _| {
                    opened
                        .borrow_mut()
                        .push((event.environment.clone(), event.thread_id.clone()))
                }
            })
            .detach();
            cx.subscribe(&card, {
                let related = related.clone();
                move |_, event: &OpenRelated, _| {
                    related.borrow_mut().push((
                        event.environment.clone(),
                        event.thread_id.clone(),
                        event.title.clone(),
                    ))
                }
            })
            .detach();
        });

        click(cx, "details-script-run-build");
        assert_eq!(scripts.borrow().as_slice(), ["build"]);

        let before = take_calls(&receiver).len();
        click(cx, "details-automation-toggle-task-1");
        let calls = take_calls(&receiver);
        assert!(calls.len() > before);
        let (_, call, payload) = calls.last().unwrap();
        assert_eq!(*call, Call::SetScheduledTaskEnabled);
        assert_eq!(payload, &json!({"id": "task-1", "enabled": false}));

        click(cx, "details-automation-run-task-1");
        let calls = take_calls(&receiver);
        let (_, call, payload) = calls.last().unwrap();
        assert_eq!(*call, Call::RunScheduledTask);
        assert_eq!(payload, &json!({"id": "task-1"}));

        click(cx, "details-server-stop-3000");
        let calls = take_calls(&receiver);
        let (_, call, payload) = calls.last().unwrap();
        assert_eq!(*call, Call::StopLocalServer);
        assert_eq!(payload, &json!({"pid": 1234, "port": 3000}));

        click(cx, "details-related-parent-1");
        assert_eq!(
            opened.borrow().as_slice(),
            [("environment-1".to_owned(), "parent-1".to_owned())]
        );

        let opened_before_side = opened.borrow().clone();
        click(cx, "details-related-side-1");
        assert_eq!(*opened.borrow(), opened_before_side);
        assert_eq!(
            related.borrow().as_slice(),
            [(
                "environment-1".to_owned(),
                "side-1".to_owned(),
                "Side chat".to_owned()
            )]
        );
    }

    #[gpui::test]
    fn usage_rows_follow_the_thread_details_visibility(cx: &mut TestAppContext) {
        let (actions, _) = async_channel::unbounded();
        let mut visible = props(actions, &["usage"]);
        visible.limits = Some(limits());
        let (card, cx) = mount(cx, visible);
        draw(cx);
        assert!(cx.debug_bounds("details-usage-0").is_some());

        let (actions, _) = async_channel::unbounded();
        let mut hidden = props(actions, &[]);
        hidden.limits = Some(limits());
        cx.update(|_, cx| card.update(cx, |card, cx| card.sync(hidden, cx)));
        draw(cx);
        assert!(cx.debug_bounds("details-usage-0").is_none());

        let (actions, _) = async_channel::unbounded();
        let mut empty = props(actions, &["usage"]);
        empty.limits = None;
        cx.update(|_, cx| card.update(cx, |card, cx| card.sync(empty, cx)));
        draw(cx);
        assert!(cx.debug_bounds("details-usage-0").is_none());
    }

    #[gpui::test]
    fn repository_and_server_rows_page_like_the_web(cx: &mut TestAppContext) {
        let (actions, _) = async_channel::unbounded();
        let mut props = props(actions, &["repositories", "servers"]);
        props.repositories = (0..6).map(repository).collect();
        let (card, cx) = mount(cx, props);
        cx.update(|_, cx| {
            card.update(cx, |card, _| {
                card.servers = Load::Loaded((0..6).map(server).collect());
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("details-repository-/work/repo-3").is_some());
        assert!(cx.debug_bounds("details-repository-/work/repo-4").is_none());
        assert!(cx.debug_bounds("details-server-3003").is_some());
        assert!(cx.debug_bounds("details-server-3004").is_none());

        click(cx, "details-repositories-more");
        click(cx, "details-servers-more");
        assert!(cx.debug_bounds("details-repository-/work/repo-5").is_some());
        assert!(cx.debug_bounds("details-server-3005").is_some());
    }

    #[gpui::test]
    fn details_copy_follows_the_runtime_language(cx: &mut TestAppContext) {
        let _english = crate::localization::test_locale("en");
        let (actions, _) = async_channel::unbounded();
        let mut props = props(actions, &["repositories", "gitActions"]);
        props.repositories = (0..6).map(repository).collect();
        props.status = Some(detached_gitlab_status());
        let (card, cx) = mount(cx, props);
        cx.update(|_, cx| card.update(cx, |card, _| card.git_open = true));
        draw(cx);
        assert!(
            cx.debug_bounds("details-repositories-more-Show 2 more")
                .is_some()
        );
        assert!(
            cx.debug_bounds(
                "details-git-warning-Detached HEAD: create and check out a branch to enable push and merge request actions."
            )
            .is_some()
        );

        let _german = crate::localization::test_locale("de");
        cx.update(|_, cx| card.update(cx, |_, cx| cx.notify()));
        draw(cx);
        assert!(
            cx.debug_bounds("details-repositories-more-2 weitere anzeigen")
                .is_some()
        );
        assert!(
            cx.debug_bounds(
                "details-git-warning-Detached HEAD: Erstelle einen Branch und checke ihn aus, um Push- und Merge-Request-Aktionen zu aktivieren."
            )
            .is_some()
        );
    }

    #[gpui::test]
    fn machine_load_free_display_follows_the_runtime_language(cx: &mut TestAppContext) {
        let _english = crate::localization::test_locale("en");
        let (actions, calls) = async_channel::unbounded();
        let props = props(actions, &["machineLoad"]);
        let (card, cx) = mount(cx, props);
        let calls = take_calls(&calls);
        feed(
            &card,
            cx,
            token_for(&calls, Call::GetHostResources),
            CallEvent::Done(json!({
                "cpuUtilization": 0.25,
                "cpuCount": 8,
                "availableMemoryBytes": 8u64 * 1024 * 1024 * 1024,
                "totalMemoryBytes": 16u64 * 1024 * 1024 * 1024,
                "diskFreeBytes": 100u64 * 1024 * 1024 * 1024,
                "diskTotalBytes": 500u64 * 1024 * 1024 * 1024
            })),
        );
        assert!(
            cx.debug_bounds("Disk-tooltip-100.0 GB free of 500.0 GB")
                .is_some(),
            "English disk tooltip"
        );

        let _spanish = crate::localization::test_locale("es");
        cx.update(|_, cx| card.update(cx, |_, cx| cx.notify()));
        draw(cx);
        assert!(
            cx.debug_bounds("Disk-tooltip-100.0 GB libres de 500.0 GB")
                .is_some(),
            "Spanish disk tooltip"
        );
    }

    #[test]
    fn unselected_open_in_uses_the_web_catalog_label() {
        let _english = crate::localization::test_locale("en");
        assert_eq!(
            key_or_text("9cabf6351248fa9d", "Open in editor"),
            "Open in editor"
        );
        let _spanish = crate::localization::test_locale("es");
        assert_eq!(
            key_or_text("9cabf6351248fa9d", "Open in editor"),
            "Abrir en el editor"
        );
    }

    #[test]
    fn linked_loopback_urls_open_only_with_preview_access() {
        let (actions, _) = async_channel::unbounded();
        let mut props = props(actions, &["servers"]);
        props.environment_is_local = false;
        props.can_open_servers = true;
        assert_eq!(
            server(0).browser_url(&props).map(|url| url.to_string()),
            Some("http://127.0.0.1:3000/".to_owned())
        );

        props.can_open_servers = false;
        assert!(server(0).browser_url(&props).is_none());

        props.can_open_servers = true;
        let mut remote = server(0);
        remote.url = "http://192.168.1.20:3000".to_owned();
        assert!(remote.browser_url(&props).is_none());
    }

    #[gpui::test]
    fn linked_server_stop_uses_the_owning_sender(cx: &mut TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let mut props = props(actions, &["servers"]);
        props.environment_id = "linked".to_owned();
        props.environment_is_local = false;
        props.can_open_servers = false;
        props.can_stop_servers = true;
        let (card, cx) = mount(cx, props);
        let token = token_for(&take_calls(&calls), Call::SubscribeDiscoveredLocalServers);
        feed(
            &card,
            cx,
            token,
            CallEvent::Progress(json!({"servers": [{
                "host": "127.0.0.1",
                "port": 3000,
                "url": "http://127.0.0.1:3000",
                "processName": "vite",
                "pid": 1234,
                "terminal": {"threadId": "thread-1", "terminalId": "terminal-1"}
            }]})),
        );
        click(cx, "details-server-stop-3000");
        let calls = take_calls(&calls);
        let (_, call, payload) = calls.last().unwrap();
        assert_eq!(*call, Call::StopLocalServer);
        assert_eq!(payload, &json!({"pid": 1234, "port": 3000}));
    }

    #[gpui::test]
    fn linked_server_open_uses_the_owning_preview(cx: &mut TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let mut props = props(actions, &["servers"]);
        props.environment_id = "linked".to_owned();
        props.environment_is_local = false;
        props.can_open_servers = true;
        props.can_stop_servers = true;
        let (card, cx) = mount(cx, props);
        let token = token_for(&take_calls(&calls), Call::SubscribeDiscoveredLocalServers);
        feed(
            &card,
            cx,
            token,
            CallEvent::Progress(json!({"servers": [{
                "host": "127.0.0.1",
                "port": 3000,
                "url": "http://127.0.0.1:3000",
                "processName": "vite",
                "pid": 1234,
                "terminal": {"threadId": "thread-1", "terminalId": "terminal-1"}
            }]})),
        );

        click(cx, "details-server-3000");

        let calls = take_calls(&calls);
        let (_, call, payload) = calls.last().unwrap();
        assert_eq!(*call, Call::OpenPreview);
        assert_eq!(
            payload,
            &json!({
                "threadId": "thread-1",
                "url": "http://127.0.0.1:3000",
                "runtime": "server",
                "reveal": true,
            })
        );
    }

    #[gpui::test]
    fn linked_server_open_rejects_stale_or_missing_targets(cx: &mut TestAppContext) {
        let (actions, calls) = async_channel::unbounded();
        let mut props = props(actions, &["servers"]);
        props.environment_id = "linked".to_owned();
        props.environment_is_local = false;
        props.can_open_servers = true;
        let (card, cx) = mount(cx, props);
        let token = token_for(&take_calls(&calls), Call::SubscribeDiscoveredLocalServers);
        feed(
            &card,
            cx,
            token,
            CallEvent::Progress(json!({"servers": [{
                "host": "127.0.0.1",
                "port": 3000,
                "url": "http://127.0.0.1:3000",
                "processName": "vite",
                "pid": 1234,
                "terminal": {"threadId": "thread-1", "terminalId": "terminal-1"}
            }]})),
        );

        let mut stale = server(0);
        stale.pid = Some(9999);
        let missing = server(1);
        cx.update(|_, cx| {
            card.update(cx, |card, cx| {
                let owner = crate::preview::Thread {
                    environment: "linked".to_owned(),
                    id: "thread-1".to_owned(),
                };
                card.open_server(&stale, &owner, cx);
                card.open_server(&missing, &owner, cx);
                let previous_owner = crate::preview::Thread {
                    environment: "other".to_owned(),
                    ..owner
                };
                card.open_server(&server(0), &previous_owner, cx);
            })
        });

        assert!(take_calls(&calls).is_empty());
    }

    #[gpui::test]
    fn switching_environment_drops_stale_live_results(cx: &mut TestAppContext) {
        let (first_actions, first_calls) = async_channel::unbounded();
        let mut first = props(first_actions, &["servers"]);
        first.environment_id = "environment-1".to_owned();
        first.live_generation = Some(1);
        let (card, cx) = mount(cx, first);
        let token = token_for(
            &take_calls(&first_calls),
            Call::SubscribeDiscoveredLocalServers,
        );

        let (second_actions, _) = async_channel::unbounded();
        let mut second = props(second_actions, &["servers"]);
        second.environment_id = "environment-2".to_owned();
        second.live_generation = Some(1);
        cx.update(|_, cx| card.update(cx, |card, cx| card.sync(second, cx)));
        cx.update(|_, cx| {
            card.update(cx, |card, cx| {
                card.on_call(
                    token,
                    CallEvent::Progress(json!({"servers": [{
                        "host": "127.0.0.1", "port": 3000, "url": "http://127.0.0.1:3000"
                    }]})),
                    cx,
                )
            });
        });

        assert!(cx.update(|_, cx| {
            !matches!(card.read(cx).servers, Load::Loaded(ref servers) if !servers.is_empty())
        }));
    }

    #[gpui::test]
    fn mounted_actions_stay_disabled_without_their_permissions(cx: &mut TestAppContext) {
        let (actions, receiver) = async_channel::unbounded();
        let mut props = props(
            actions,
            &[
                "openIn",
                "scripts",
                "servers",
                "automations",
                "lineage",
                "sideChats",
                "machineLoad",
            ],
        );
        props.can_operate = false;
        props.can_run_scripts = false;
        props.can_open_servers = false;
        props.can_stop_servers = false;
        let (card, cx) = mount(cx, props);
        feed_live(&card, cx, &receiver);
        let scripts = Rc::new(RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            cx.subscribe(&card, {
                let scripts = scripts.clone();
                move |_, event: &RunProjectScript, _| scripts.borrow_mut().push(event.0.clone())
            })
            .detach();
        });
        assert!(take_calls(&receiver).is_empty());

        click(cx, "details-script-run-build");
        click(cx, "details-automation-toggle-task-1");
        click(cx, "details-automation-run-task-1");
        assert!(cx.debug_bounds("details-server-stop-3000").is_none());

        assert!(scripts.borrow().is_empty());
        assert!(take_calls(&receiver).is_empty());

        cx.update(|_, cx| {
            card.update(cx, |card, cx| {
                let mut props = card.props.clone().unwrap();
                props.live_generation = None;
                card.sync(props, cx);
                assert!(matches!(card.servers, Load::Idle));
                assert!(matches!(card.automations, Load::Idle));
            });
        });
        let stopped: Vec<_> = std::iter::from_fn(|| receiver.try_recv().ok()).collect();
        assert_eq!(stopped.len(), 2);
        assert!(
            stopped
                .iter()
                .all(|action| matches!(action, Action::EndCall { .. }))
        );
    }

    #[test]
    fn action_ids_are_version_four_uuids() {
        let id = action_id();
        let parts: Vec<&str> = id.split('-').collect();
        assert_eq!(
            parts.iter().map(|part| part.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
        assert!(parts[2].starts_with('4'));
        assert!("89ab".contains(parts[3].chars().next().unwrap()));
        assert_ne!(id, action_id());
    }
}
