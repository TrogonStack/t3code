use crate::input::{Edited, Submit, TextInput};
use crate::net::{Access, Command, Destination, Owner, Target, Update};
use crate::shell_model::{Project, ThreadRow, relative_time};
use crate::thread::{Entry, Kind};
use crate::{
    compose::Model,
    qr,
    search::{self, Results},
};
use async_channel::Sender;
use gpui::{
    BackGesturePhase, ClickEvent, Context, Entity, Focusable, FontWeight, ListAlignment, ListState,
    Render, SharedString, Window, div, list, prelude::*, px, rgb,
};
use std::time::{SystemTime, UNIX_EPOCH};

mod appearance;
mod artifact;
mod away_voice;
mod clips;
mod context_sheet;
mod controls;
mod conversation;
mod dialog;
mod draft;
mod draft_uploads;
mod draft_voice;
mod environment_settings;
mod favicons;
mod feed;
mod files;
mod gallery;
mod git_branches;
mod git_commit;
mod git_overview;
mod glass;
mod header_actions;
#[cfg(all(test, target_os = "macos", feature = "headless-screenshots"))]
mod headless_screenshots;
mod host_pressure;
mod inbox;
mod link_menu;
mod linked_requests;
mod mcp_apps;
mod media;
mod mentions;
mod message_files;
mod message_footer;
mod messaging;
mod motion;
#[cfg(all(target_os = "ios", not(test)))]
mod native_controls;
mod navigation;
mod notice;
mod open_thread;
mod outgoing;
mod popup;
mod previews;
mod queue;
mod queue_sheet;
mod quotes;
mod read_aloud;
mod requests;
mod review;
mod row_menu;
mod scheduled;
mod servers;
mod settings;
mod swipe;
mod terminal;
mod thread_agents;
mod thread_empty;
mod thread_filters;
mod thread_git;
mod thread_header;
mod thread_panels;
mod thread_repositories;
mod thread_settings;
mod thread_sheet;
mod thread_state;
mod tiles;
mod transcript;
mod usage_cards;
mod usage_limit_cards;
mod usage_screen;
mod user_message;
mod work;
mod working_pill;

const PANEL: u32 = 0x1a2234;
const TEXT: u32 = 0xf5f7ff;
const MUTED: u32 = 0x8b96b0;
const ACCENT: u32 = 0x246bfd;
const ERROR: u32 = 0xff7a7a;
const TAB_BAR_HEIGHT: f32 = 62.;

#[derive(Clone, PartialEq)]
enum Status {
    Idle,
    Connecting,
    Connected,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchStatus {
    Ready,
    Pending,
    Failed,
}

struct Environment {
    id: Owner,
    base: String,
    /// Outlives `info`, so an environment keeps its name while disconnected.
    name: Option<String>,
    session_saved: bool,
    queued_drafts: Option<Vec<crate::outbox::Entry>>,
    draining: Option<crate::outbox::Ticket>,
    status: Status,
    access: Access,
    projects: Vec<Project>,
    icons: favicons::Cache,
    rows: Vec<ThreadRow>,
    info: Option<Box<crate::environment_settings::Info>>,
    models: Vec<Model>,
    pressure: Vec<crate::net::host_pressure::Culprit>,
    results: Results,
    search_status: SearchStatus,
}

impl Environment {
    fn new(id: Owner, base: String) -> Self {
        Self {
            id,
            base,
            name: None,
            session_saved: true,
            queued_drafts: None,
            draining: None,
            status: Status::Connecting,
            access: Access::default(),
            projects: vec![],
            icons: Default::default(),
            rows: vec![],
            info: None,
            models: vec![],
            pressure: vec![],
            results: Results::default(),
            search_status: SearchStatus::Ready,
        }
    }

    fn offers(&self, project: &str, model: &Model) -> bool {
        offers(&self.models, self.info.as_deref(), project, model)
    }
}

/// A model can exist only in one project's folder, so the general list is not the whole answer.
fn offers(
    models: &[Model],
    info: Option<&crate::environment_settings::Info>,
    project: &str,
    model: &Model,
) -> bool {
    models.iter().any(|offered| offered.same(model))
        || info.is_some_and(|info| info.catalog.offers(project, model))
}

#[derive(Clone, PartialEq)]
enum Screen {
    Connect,
    List,
    Projects,
    Settings,
    SettingsPage(settings::Page),
    Usage,
    UsageAccount(std::rc::Rc<usage_screen::Selection>),
    ChooseProject,
    New {
        owner: Owner,
        project: String,
    },
    Thread {
        owner: Owner,
        id: String,
        title: String,
    },
    /// On top of the open thread, which stays the current screen.
    Review,
    /// On top of the open thread, like the review.
    Terminal,
    /// A files page over the screen it was opened from. `App::screen` never holds it.
    Files(usize),
}

struct ScanReview {
    pairing: qr::Pairing,
    reveal_token: bool,
}

impl ScanReview {
    fn token_text(&self) -> &str {
        if self.reveal_token {
            &self.pairing.token
        } else {
            "••••••••••••"
        }
    }
}

pub struct App {
    incoming: draft::shares::Inbox,
    active: bool,
    visit: inbox::VisitTracker,
    transition: Option<motion::Transition>,
    #[cfg(all(target_os = "ios", not(test)))]
    status_light: Option<bool>,
    screen: Screen,
    status: Status,
    url: Entity<TextInput>,
    token: Entity<TextInput>,
    scan_task: Option<gpui::Task<()>>,
    scanned: Option<ScanReview>,
    #[cfg(test)]
    camera: Option<Sender<qr::Scan>>,
    next_owner: Owner,
    connecting: Option<Owner>,
    environments: Vec<Environment>,
    servers: servers::Servers,
    save_warning: Option<String>,
    thread_menu: Option<thread_filters::Menu>,
    swipe: swipe::State,
    filter: Option<Owner>,
    project: Option<String>,
    input: Entity<TextInput>,
    pending: Option<Owner>,
    send_error: Option<String>,
    model: Option<Model>,
    replies: std::collections::HashMap<(Owner, String), draft::Reply>,
    draft: draft::Draft,
    draft_voice: Option<draft_voice::Capture>,
    voice_error: Option<&'static str>,
    away_voice: Option<away_voice::Away>,
    generation: u64,
    search_task: Option<gpui::Task<()>>,
    search: Option<Entity<TextInput>>,
    list_scroll: ListState,
    list_rows: Vec<inbox::Item>,
    inbox: inbox::State,
    list_dirty: bool,
    settings: settings::State,
    scheduled: scheduled::State,
    environment_settings: environment_settings::State,
    usage: usage_screen::State,
    queue: queue::Editor,
    popup: Option<popup::Popup>,
    thread_settings: thread_settings::State,
    links: link_menu::State,
    clips: clips::State,
    aloud: read_aloud::State,
    apps: mcp_apps::State,
    requests: requests::State,
    panels: thread_panels::State,
    conversation: conversation::State,
    open_thread: open_thread::State,
    review: review::State,
    terminal: terminal::State,
    files: files::State,
    previews: previews::State,
    outgoing: outgoing::State,
    follow_up: messaging::FollowUp,
    transcript: Option<Vec<Entry>>,
    work: work::State,
    sign_ins: work::SignIns,
    media: media::State,
    shelf: tiles::Shelf,
    markdown: transcript::Cache,
    thread_error: Option<String>,
    scroll: ListState,
    commands: Sender<(Owner, Command)>,
}

fn now_ms() -> i64 {
    #[cfg(all(test, target_os = "macos", feature = "headless-screenshots"))]
    if let Some(now) = headless_screenshots::fixed_now() {
        return now;
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl App {
    pub fn new(
        commands: Sender<(Owner, Command)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let launch_value = |name: &str| {
            if cfg!(test) {
                None
            } else {
                std::env::var(name).ok()
            }
        };
        let url = launch_value("T3CODE_GPUI_SERVER_URL")
            .unwrap_or_else(|| "http://127.0.0.1:16030".into());
        let token = launch_value("T3CODE_GPUI_PAIRING_TOKEN").unwrap_or_default();
        let url = cx.new(|cx| TextInput::new("Server URL", &url, cx).inline());
        let token = cx.new(|cx| TextInput::new("Pairing token", &token, cx).inline());
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            this.active = window.is_window_active();
            if this.active {
                this.refresh_shares(cx);
                this.record_visit(cx);
                return;
            }
            this.save_draft(cx);
            this.cancel_drag(cx);
            this.close_swipes(cx);
            if let Some(review) = &mut this.scanned
                && review.reveal_token
            {
                review.reveal_token = false;
                cx.notify();
            }
        })
        .detach();
        for field in [&url, &token] {
            cx.subscribe_in(field, window, |this, _, _: &Submit, window, cx| {
                this.submit_connection(window, cx)
            })
            .detach();
        }
        #[cfg(all(target_os = "ios", not(test)))]
        native_controls::register(window, cx);
        appearance::register_fonts(cx);
        let auto = launch_value("T3CODE_GPUI_AUTOCONNECT").is_some();
        let mut app = Self {
            incoming: Default::default(),
            active: window.is_window_active(),
            visit: Default::default(),
            transition: None,
            #[cfg(all(target_os = "ios", not(test)))]
            status_light: None,
            screen: Screen::Connect,
            status: Status::Idle,
            url,
            token,
            scan_task: None,
            scanned: None,
            #[cfg(test)]
            camera: None,
            environments: vec![],
            servers: servers::Servers::load(cx),
            save_warning: None,
            next_owner: 1,
            connecting: None,
            thread_menu: None,
            swipe: Default::default(),
            filter: None,
            project: None,
            input: cx.new(|cx| TextInput::new("Message", "", cx)),
            pending: None,
            send_error: None,
            model: None,
            replies: Default::default(),
            draft: Default::default(),
            draft_voice: None,
            voice_error: None,
            away_voice: None,
            generation: 0,
            search_task: None,
            search: None,
            list_scroll: ListState::new(0, ListAlignment::Top, px(300.)),
            list_rows: Vec::new(),
            inbox: Default::default(),
            list_dirty: true,
            settings: settings::State::load(),
            scheduled: Default::default(),
            environment_settings: Default::default(),
            usage: usage_screen::State::default(),
            queue: Default::default(),
            popup: None,
            thread_settings: Default::default(),
            links: Default::default(),
            clips: Default::default(),
            aloud: Default::default(),
            apps: Default::default(),
            requests: Default::default(),
            panels: Default::default(),
            conversation: Default::default(),
            open_thread: Default::default(),
            review: Default::default(),
            terminal: Default::default(),
            files: Default::default(),
            previews: Default::default(),
            outgoing: Default::default(),
            follow_up: Default::default(),
            transcript: None,
            work: Default::default(),
            sign_ins: Default::default(),
            media: Default::default(),
            shelf: Default::default(),
            markdown: Default::default(),
            thread_error: None,
            scroll: ListState::new(1, ListAlignment::Bottom, px(300.)),
            commands,
        };
        app.refresh_shares(cx);
        if auto {
            app.submit_connection(window, cx);
        } else {
            app.restore_servers(cx);
        }
        app
    }

    pub fn apply(&mut self, owner: Owner, update: Update, cx: &mut Context<Self>) {
        if matches!(self.screen,Screen::New{owner:id,..} if id==owner) {
            match update {
                Update::Failed(_) => self.suspend_draft(cx),
                Update::Threads(..) if self.draft_is_offline() => self.save_draft(cx),
                _ => {}
            }
        }
        if self.settles_linked(owner, &update, cx) {
            return;
        }
        let Some(env) = self.environments.iter_mut().find(|e| e.id == owner) else {
            return;
        };
        let mut waits = false;
        let mut lost = false;
        match update {
            Update::Connecting => {
                env.status = Status::Connecting;
                self.usage_connection_changed(owner);
            }
            Update::Connected(access) => {
                env.icons = Default::default();
                if env.session_saved && !self.servers.remember(&env.base, true) {
                    self.save_warning =
                        Some("Could not save the server for automatic reconnect.".into());
                }
                env.status = Status::Connected;
                env.access = access;
                if self.screen == Screen::SettingsPage(settings::Page::Scheduled) {
                    self.subscribe_scheduled(owner);
                }
                self.usage_connection_changed(owner);
                if self.connecting == Some(owner) {
                    self.connecting = None;
                    self.status = Status::Idle;
                    self.screen = Screen::List;
                    self.filter = (self.environments.len() > 1).then_some(owner);
                    self.project = None;
                    self.list_dirty = true;
                    self.list_scroll.scroll_to(Default::default());
                }
                if self.search.is_some() {
                    self.refresh_search(cx);
                }
                self.remember_open(owner);
                self.refresh_stale_review(true, cx);
                self.sync_terminal(cx);
            }
            #[cfg(any(target_os = "ios", test))]
            Update::SessionNotSaved => {
                env.session_saved = false;
                if matches!(self.screen, Screen::Thread { owner: id, .. } if id == owner) {
                    self.draft.forget_reply_slot();
                }
                self.servers.forget(&env.base);
                self.save_warning = Some(
                    "iPhone Keychain could not save this pairing. You may need to pair again."
                        .into(),
                );
            }
            Update::PairingRequired(message) => {
                let base = env.base.clone();
                self.servers.forget(&base);
                self.remove_environment(owner, cx);
                if self.connecting == Some(owner) || self.environments.is_empty() {
                    if self.screen != Screen::Connect {
                        self.url.update(cx, |input, cx| input.reset(&base, cx));
                        self.token.update(cx, |input, cx| input.reset("", cx));
                    }
                    self.connecting = None;
                    self.screen = Screen::Connect;
                    self.status = Status::Failed(message);
                } else {
                    self.save_warning = Some(format!("{base}: {message}"));
                }
            }
            Update::Queue(id, state) => {
                if matches!(&self.screen, Screen::Thread {owner:current,id:open,..} if *current==owner && *open==id)
                {
                    if let Some(pick) = self.queue.receive(state) {
                        self.stage_model(owner, id, pick, cx);
                    }
                    self.save_staged_model(cx);
                    self.check_thread_settings();
                    self.sync_requests(cx);
                    self.follow_turn();
                }
            }
            Update::Failed(message) => {
                self.outgoing.disconnected(owner);
                self.thread_settings.disconnected(owner);
                if matches!(self.screen, Screen::Thread {owner:current,..} if current==owner) {
                    self.queue.disconnected();
                    self.requests.disconnected();
                    self.panels.disconnected();
                }
                env.queued_drafts = None;
                env.draining = None;
                if let Screen::Thread {
                    owner: current, id, ..
                } = &self.screen
                    && *current == owner
                {
                    self.draft.uploads.clear();
                    self.visit
                        .disconnected(env.rows.iter().find(|row| row.id == *id));
                }
                env.icons = Default::default();
                if matches!(self.screen,Screen::New{owner:id,..} | Screen::Thread{owner:id,..} if id==owner)
                {
                    self.draft_voice = None;
                }
                env.status = Status::Failed(message.clone());
                env.access = Access::default();
                env.models.clear();
                env.pressure.clear();
                env.info = None;
                self.environment_settings.reset(owner);
                self.scheduled.offline(owner);
                self.settings.offline(owner);
                env.results = Results::default();
                env.search_status = SearchStatus::Ready;
                env.rows.clear();
                self.list_dirty = true;
                env.projects.clear();
                self.archive_disconnected(owner);
                self.swipe.disconnected(owner);
                self.usage_connection_changed(owner);
                self.open_thread.disconnected(owner);
                self.files_disconnected(owner);
                lost = true;
                if matches!(self.screen, Screen::Thread {owner: id,..} if id == owner) {
                    self.conversation.missing = false;
                    self.thread_error = Some(message.clone());
                    waits = true;
                }
                if self.pending == Some(owner) {
                    self.pending = None;
                    self.send_error =
                        Some("Connection lost. Check the thread before retrying.".into());
                }
                if self.connecting == Some(owner) {
                    self.status = Status::Failed(message);
                }
            }
            Update::Favicon(reply) => env.icons.receive(env.access, reply),
            Update::Visited(visit) => {
                // A later mark-unread or a new connection supersedes this acknowledgement.
                if visit.epoch == env.access.epoch
                    && let Some(row) = env.rows.iter_mut().find(|row| row.id == visit.id)
                    && row.last_visited_ms == visit.previous
                {
                    row.mark_visited(visit.at);
                    self.list_dirty = true;
                } else {
                    return;
                }
            }
            Update::Models(models, info) => {
                self.list_dirty = true;
                env.models = models;
                env.info = info;
                if let Some(name) = env.info.as_ref().and_then(|info| info.name.clone())
                    && !name.is_empty()
                    && env.name.as_ref() != Some(&name)
                {
                    self.servers.rename(&env.base, &name);
                    env.name = Some(name);
                }
                self.environment_settings
                    .refreshed(owner, env.info.is_some());
                self.settings.refreshed(owner, env.info.is_some());
                if matches!(self.screen, Screen::Thread { owner: id, .. } if id == owner) {
                    self.restore_reply(cx);
                    self.remember_open(owner);
                    self.refresh_feed();
                }
                self.follow_moved(cx);
                self.recover_draft(cx);
                self.resume_outbox(owner, cx);
                self.remember_focused_project(cx);
                self.refresh_command_menu(owner, cx);
                self.models_changed(owner, cx);
            }
            Update::ModelSettings(reply) => self.receive_model_settings(owner, reply, cx),
            Update::Upload(change) => {
                if env.access.epoch != change.epoch
                    || !matches!(self.screen, Screen::New{owner:id,..} | Screen::Thread{owner:id,..} if id==owner)
                {
                    return;
                }
                self.upload_changed(change);
            }
            Update::Branches(reply) => self.draft_branches(owner, reply),
            Update::DraftDefaults(reply) => self.draft_defaults(owner, reply),
            Update::DraftFolders(reply) => self.draft_folders(owner, reply),
            Update::DraftFiles(reply) => self.draft_files(owner, reply),
            Update::ComposerSearch(reply) => self.command_menu_reply(owner, reply, cx),
            Update::Inspect(reply) => self.receive_inspect(owner, *reply, cx),
            Update::Archive(reply) => self.receive_archive(owner, reply, cx),
            Update::Lifecycle(reply)
                if matches!(
                    reply.request.action,
                    crate::net::lifecycle::Action::Fork { .. }
                ) =>
            {
                self.forked(owner, reply, cx)
            }
            Update::Lifecycle(reply) => self.receive_lifecycle(owner, reply, cx),
            Update::SettingSaved(success) => self.setting_saved(owner, success),
            Update::Scheduled(reply) => self.receive_scheduled(owner, reply, cx),
            Update::Usage(generation, result) => {
                self.receive_usage(owner, generation, result);
            }
            Update::Limits(generation, result) => {
                self.receive_limits(owner, generation, result);
            }
            Update::UsageAccessSaved(result) => self.usage_access_saved(owner, result, cx),
            Update::ResetCredit { request, result } => self.reset_reply(owner, request, result),
            Update::Sent(result) if env.draining.is_some() => {
                self.finish_queued(owner, result, cx);
                self.resume_outbox(owner, cx);
            }
            Update::Sent(result) if self.outgoing.sending(owner) => {
                self.finish_reply(owner, result, cx);
                self.resume_outbox(owner, cx);
            }
            Update::Sent(result) if self.pending == Some(owner) => {
                self.pending = None;
                self.resolve_draft(&result);
                match result {
                    Ok(launched) => {
                        if let Some(id) = launched {
                            self.open(owner, id, "New thread".into(), cx);
                            self.start_at_top();
                        } else {
                            self.keep_session();
                            self.keep_history(false);
                            self.reset_input(cx);
                            self.prepare_next_reply();
                        }
                    }
                    Err(message) => self.send_error = Some(message),
                }
                self.resume_outbox(owner, cx);
            }
            Update::Sent(_) => return,
            Update::Matches(generation, matches) => {
                if self.generation != generation || env.search_status != SearchStatus::Pending {
                    return;
                }
                env.search_status = if matches.is_ok() {
                    SearchStatus::Ready
                } else {
                    SearchStatus::Failed
                };
                let query = self.search.as_ref().map(|input| input.read(cx).text());
                env.results = matches
                    .unwrap_or_default()
                    .answering(&query.unwrap_or_default());
                self.inbox.answered(now_ms());
                self.list_dirty = true;
            }
            Update::Threads(projects, mut rows) => {
                if self.settings.prefs.working() {
                    inbox::observe(&env.rows, &mut rows, now_ms());
                }
                if self.settings.prefs.notifications {
                    let working: std::collections::HashSet<_> = env
                        .rows
                        .iter()
                        .filter(|row| matches!(row.state, Some("Working" | "Setting up" | "Goal")))
                        .map(|row| &row.id)
                        .collect();
                    if rows.iter().any(|row| {
                        (matches!(
                            row.state,
                            Some(
                                "Done"
                                    | "Waiting"
                                    | "Failed"
                                    | "Limited"
                                    | "Approval"
                                    | "Input"
                                    | "Request"
                            )
                        ) || row.state.is_none() && row.status == "completed")
                            && working.contains(&row.id)
                    }) {
                        crate::phone::notify();
                    }
                }
                let reload_workspace = if let Screen::New {
                    owner: current,
                    project,
                } = &self.screen
                    && *current == owner
                {
                    let before = env.projects.iter().find(|p| p.id == *project);
                    let after = projects.iter().find(|p| p.id == *project);
                    before.map(|p| (&p.root, p.tracks_folders))
                        != after.map(|p| (&p.root, p.tracks_folders))
                } else {
                    false
                };
                self.thread_settings.settle(owner, &rows);
                env.projects = projects;
                env.rows = rows;
                self.list_dirty = true;
                if let Screen::Thread {
                    owner: current,
                    id,
                    title,
                } = &mut self.screen
                    && *current == owner
                    && let Some(row) = env.rows.iter().find(|row| row.id == *id)
                {
                    if !row.writable {
                        self.draft_voice = None;
                    }
                    title.clone_from(&row.title);
                    self.follow_turn();
                    self.restore_reply(cx);
                    self.record_visit(cx);
                }
                if reload_workspace {
                    let previous = self.active_slot();
                    if self.draft_is_offline() {
                        self.input.update(cx, |input, cx| input.reset("", cx));
                    }
                    self.discard_draft_uploads();
                    self.draft.clear();
                    self.load_draft(cx);
                    self.select_slot(previous);
                    self.recover_draft(cx);
                }
                self.sync_files();
                self.remember_open(owner);
                self.resume_outbox(owner, cx);
                self.remember_focused_project(cx);
            }
            Update::Notices(id, state) => {
                if !matches!(&self.screen, Screen::Thread { owner: current, id: open, .. } if *current == owner && *open == id)
                {
                    return;
                }
                self.receive_notices(state, cx);
            }
            Update::Media(thread, media) => {
                if env.access.read
                    && matches!(&self.screen,Screen::Thread{owner:current,id,..} if *current==owner && id==&thread)
                {
                    let no_rows = media.changes.is_empty()
                        && !(media.runs.is_empty() && media.agents.is_empty());
                    self.media.receive(media);
                    if no_rows {
                        self.refresh_feed();
                        self.follow_setup(cx);
                        self.follow_outputs(cx);
                        self.fetch_thoughts(None, cx);
                        cx.notify();
                    }
                }
                return;
            }
            Update::Transcript(id, entries) => {
                if matches!(&self.screen, Screen::Thread { owner: current, id: open, .. } if *current == owner && *open == id)
                {
                    let just_opened = self.transcript.is_none() || self.thread_error.is_some();
                    self.observe_stream(&entries, just_opened);
                    self.settle_replies();
                    self.present_entries(entries);
                    self.sync_asks(cx);
                    self.thread_error = None;
                    self.conversation.missing = false;
                    if just_opened {
                        if !self.draft.attachments.is_empty() && self.draft.uploads.is_empty() {
                            self.sync_draft_uploads();
                        }
                        self.record_visit(cx);
                    }
                }
            }
            Update::Detail(id, detail) => self.receive_detail(owner, id, detail, cx),
            Update::Pressure(culprits) => {
                env.pressure = culprits;
                self.list_dirty = true;
            }
            Update::ThreadAction(reply) => self.receive_thread_action(owner, reply, cx),
            Update::ThreadGit(news) => self.receive_thread_git(owner, news, cx),
            Update::GitRead(reply) => self.receive_git_read(owner, reply, cx),
            Update::Terminals(news) => self.receive_terminals(owner, news, cx),
            Update::ThreadDeleted(id) => self.thread_deleted(owner, &id, cx),
            Update::ThreadFailed(id, message) => {
                if matches!(&self.screen, Screen::Thread { owner: current, id: open, .. } if *current == owner && *open == id)
                {
                    self.thread_error = Some(message);
                    self.conversation.missing = true;
                }
            }
        }
        if lost {
            self.lose_git(owner, cx);
        }
        if waits {
            self.wait_for_connection(cx);
        }
        self.follow_setup(cx);
        self.follow_outputs(cx);
        self.fetch_thoughts(None, cx);
        self.follow_git();
        cx.notify();
    }

    fn scan_qr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scan_task.is_some() || self.status == Status::Connecting {
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.cancel_connect();
        self.status = Status::Idle;
        self.scanned = None;
        let (sender, receiver) = async_channel::bounded(1);
        #[cfg(test)]
        {
            self.camera = Some(sender);
        }
        #[cfg(not(test))]
        qr::scan(sender);
        self.scan_task = Some(cx.spawn(async move |this, cx| {
            let result = receiver.recv().await.unwrap_or(Err("Camera unavailable."));
            let _ = this.update(cx, |app, cx| {
                app.scan_task = None;
                match result {
                    Ok(pairing) => {
                        app.scanned = pairing.map(|pairing| ScanReview {
                            pairing,
                            reveal_token: false,
                        });
                    }
                    Err(message) => app.status = Status::Failed(message.into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn submit_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scan_task.is_some() || self.status == Status::Connecting {
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        if let Some(ScanReview { pairing, .. }) = self.scanned.take() {
            self.url
                .update(cx, |field, cx| field.set_text(&pairing.base, window, cx));
            self.token.update(cx, |field, cx| field.clear(window, cx));
            self.connect(pairing.token, cx);
            return;
        }
        let token = self.token.read(cx).text().trim().to_owned();
        self.connect(token, cx);
        if self.status == Status::Connecting {
            self.token.update(cx, |field, cx| field.clear(window, cx));
        }
    }

    fn connect(&mut self, token: String, cx: &mut Context<Self>) {
        let base = match servers::address(&self.url.read(cx).text()) {
            Ok(base) => base,
            Err(message) => {
                self.status = Status::Failed(message.into());
                cx.notify();
                return;
            }
        };
        self.cancel_connect();
        if let Some(env) = self.environments.iter().find(|e| e.base == base) {
            self.status = Status::Failed(format!(
                "Already added. Select it in Environments or disconnect it first ({}).",
                env.base
            ));
            cx.notify();
            return;
        }
        self.save_warning = None;
        let token = (!token.is_empty()).then_some(token);
        self.connecting = Some(self.start_connection(base, token));
        self.status = Status::Connecting;
        cx.notify();
    }

    fn start_connection(&mut self, base: String, token: Option<String>) -> Owner {
        let owner = self.next_owner;
        self.next_owner += 1;
        let mut env = Environment::new(owner, base.clone());
        env.name = self.servers.name(&base);
        self.environments.push(env);
        let _ = self
            .commands
            .try_send((owner, Command::Connect(Target { base, token })));
        owner
    }

    fn cancel_connect(&mut self) {
        if let Some(owner) = self.connecting.take() {
            self.environments.retain(|e| e.id != owner);
            let _ = self.commands.try_send((owner, Command::Disconnect));
        }
    }

    fn remove_environment(&mut self, owner: Owner, cx: &mut Context<Self>) {
        self.thread_menu = None;
        self.swipe.disconnected(owner);
        self.environment_settings.reset(owner);
        self.scheduled.offline(owner);
        self.settings.offline(owner);
        self.forget_away_voice(owner);
        self.archive_disconnected(owner);
        if self.settings.owner == Some(owner) {
            self.settings.owner = None;
            self.settings.project = None;
        }
        if self.screen == Screen::SettingsPage(settings::Page::Environment(owner)) {
            self.screen = Screen::SettingsPage(settings::Page::Environments);
        }
        self.list_dirty = true;
        let _ = self.commands.try_send((owner, Command::Disconnect));
        self.environments.retain(|e| e.id != owner);
        if self.filter == Some(owner) {
            self.project = None;
            self.filter = None;
            if self.search.is_some() {
                self.refresh_search(cx);
            }
        }
        if self.pending == Some(owner) {
            self.pending = None;
        }
        self.replies.retain(|(machine, _), _| *machine != owner);
        self.requests.forget(owner);
        self.outgoing.forget(owner);
        self.thread_settings.forget(owner);
        self.forget_usage_environment(owner);
        if matches!(self.screen, Screen::Thread {owner: id,..} | Screen::New {owner: id,..} if id == owner)
        {
            self.reset_transcript();
            self.reset_input(cx);
            if matches!(self.screen, Screen::New { .. }) {
                self.screen = Screen::List;
            }
        }
    }

    fn open(&mut self, owner: Owner, id: String, title: String, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.queue = Default::default();
        self.requests.reopened();
        self.panels.reopened();
        self.stash_reply(cx);
        self.visit = Default::default();
        self.show_screen(
            Screen::Thread {
                owner,
                id: id.clone(),
                title,
            },
            cx,
        );
        self.remember_focused_project(cx);
        self.reset_input(cx);
        self.reset_transcript();
        self.thread_error = None;
        self.conversation.missing = false;
        self.conversation.opened = None;
        self.open_thread.reopened();
        self.review.closed();
        self.terminal.close();
        self.remember_open(owner);
        self.restore_reply(cx);
        self.return_voice();
        let _ = self.commands.try_send((owner, Command::Open(id)));
        cx.notify();
    }

    fn finish_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        if matches!(self.screen, Screen::New { .. }) {
            self.save_draft(cx);
        } else {
            self.stash_reply(cx);
        }
        if matches!(self.screen, Screen::New { .. } | Screen::Thread { .. }) {
            self.leave_voice(cx);
            self.discard_draft_uploads();
            self.draft.clear();
        }
        if self.settings_back(cx) {
            return;
        }
        if matches!(self.screen, Screen::UsageAccount(_)) {
            self.leave_usage_account();
            cx.notify();
            return;
        }
        if self.screen == Screen::Usage {
            self.close_usage();
        }
        if let Screen::Thread { owner, .. } = self.screen {
            self.visit = Default::default();
            self.reset_transcript();
            let _ = self.commands.try_send((owner, Command::Close));
        }
        if self.screen == Screen::Connect {
            self.scan_task = None;
            self.scanned = None;
            self.status = Status::Idle;
            self.cancel_connect();
        }
        self.screen = if self.environments.is_empty() {
            Screen::Connect
        } else {
            Screen::List
        };
        cx.notify();
    }

    fn scan_review(&self, review: &ScanReview, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.settings.prefs.appearance.palette();
        let field = || {
            div()
                .min_h(px(46.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded_lg()
                .bg(rgb(p.panel))
                .border_1()
                .border_color(rgb(p.input_border))
                .text_size(px(16.))
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(appearance::caption(p, "Server URL"))
            .child(
                field()
                    .debug_selector(|| "scanned-server".into())
                    .child(div().min_w_0().child(review.pairing.base.clone())),
            )
            .child(appearance::caption(p, "Pairing token"))
            .child(
                field()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(review.token_text().to_owned()),
                    )
                    .child(
                        div()
                            .id("toggle-scanned-token")
                            .debug_selector(|| "toggle-scanned-token".into())
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .min_w(px(54.))
                            .h(px(44.))
                            .text_color(rgb(p.link))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if review.reveal_token { "Hide" } else { "Show" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(review) = &mut this.scanned {
                                    review.reveal_token = !review.reveal_token;
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .id("manual-entry")
                    .debug_selector(|| "manual-entry".into())
                    .py_3()
                    .child("Enter manually")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.scanned = None;
                        cx.notify();
                    })),
            )
    }

    fn connect_screen(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.settings.prefs.appearance.palette();
        let (text, color) = match &self.status {
            Status::Idle if self.scanned.is_some() => (
                "Check the server address before connecting.".to_owned(),
                p.muted,
            ),
            Status::Idle => ("Not connected".to_owned(), p.muted),
            Status::Connecting => ("Connecting...".to_owned(), p.muted),
            Status::Connected => ("Connected".to_owned(), p.muted),
            Status::Failed(message) => (message.clone(), p.danger),
        };
        div()
            .id("connection-form")
            .flex_1().min_h_0().overflow_y_scroll().restrict_scroll_to_axis()
            .flex().flex_col().gap_3().px_4().pt_2().pb_6()
            .text_color(rgb(p.text)).text_size(px(16.))
            .child(div().flex().items_center().flex_none()
               .map(|d|if self.environments.is_empty(){d.child(div().w(px(44.)))}else{
                    d.child(self.back_button("cancel-connect", "Cancel", cx))})
               .child(div().flex_1().text_center().font_weight(FontWeight::BOLD).child("Add environment"))
               .child(controls::header_button("connect", crate::icons::Icon::Check.render().text_color(rgb(p.on_accent())), self.local("Connect"))
                  .bg(rgb(p.accent))
                  .on_click(cx.listener(|this,_,window,cx|this.submit_connection(window,cx)))))
            .when(
                cfg!(any(target_os = "ios", test)) && self.status != Status::Connecting,
                |d| {
                    d.when(self.scanned.is_none() && self.scan_task.is_none(), |d| {
                        d.children(self.saved_servers(cx))
                    })
                    .child(
                        div()
                            .id("scan-qr")
                            .debug_selector(|| "scan-qr".into())
                            .flex_none().flex().flex_col().gap_3().items_center().justify_center()
                            .rounded(px(22.)).bg(rgb(p.panel)).py_5().px_3()
                            .aria_label("Scan QR code")
                            .on_click(cx.listener(|this,_,window,cx|this.scan_qr(window,cx)))
                            .child(div().size(px(if self.scanned.is_some(){58.}else{132.})).border_2().border_color(rgb(p.muted)).bg(rgb(p.card)).rounded(px(22.)).flex().items_center().justify_center().child(crate::icons::Icon::Qr.render().size(px(37.)).text_color(rgb(p.text))))
                            .child(div().text_center().text_size(px(14.)).text_color(rgb(p.muted))
                              .child(if self.scanned.is_some(){"Scan again"}else{"Scan the code from t3 pair or desktop Connections settings"})),
                    )
                },
            )
            .map(|d|match &self.scanned{
                Some(review)=>d.child(self.scan_review(review,cx)),
                None=>d.child(appearance::caption(p, "Or enter it"))
                 .child(div().flex_none().rounded(px(20.)).bg(rgb(p.panel)).px_3().py_1()
                     .children([("Address",self.url.clone()),("Code",self.token.clone())].into_iter().map(|(name,input)|{
                         let edge = if input.focus_handle(cx).is_focused(window) { p.accent } else { p.panel };
                         div().flex().items_center().min_h(px(48.)).child(div().w(px(72.)).child(name))
                             .child(div().flex_1().min_w_0().px_3().rounded_lg().border_1().border_color(rgb(edge)).child(input))
                     })))
                 .child(appearance::caption(p, "For machines on your local network or tailnet. The server keeps its own provider credentials."))
            })
            .child(div().text_color(rgb(color)).child(text))
    }

    fn start_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_search(window, cx);
        if let Some(input) = &self.search {
            window.focus(&input.focus_handle(cx), cx);
            window.request_virtual_keyboard();
        }
    }

    fn begin_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = self.local("Search threads");
        let input = cx.new(|cx| TextInput::new(&placeholder, "", cx).search());
        cx.subscribe(&input, |this, _, _: &Edited, cx| {
            this.list_scroll.scroll_to(Default::default());
            this.refresh_search(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&input, window, |this, _, _: &Submit, window, cx| {
            this.remember_query(cx);
            window.dismiss_virtual_keyboard();
            window.blur(cx);
        })
        .detach();
        self.search = Some(input);
        cx.notify();
    }

    #[cfg(any(target_os = "ios", test))]
    fn native_search_changed(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            self.begin_search(window, cx);
        }
        if let Some(input) = &self.search
            && input.read(cx).text() != text
        {
            input.update(cx, |field, cx| field.set_text(text, window, cx));
        }
    }

    fn cancel_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(all(target_os = "ios", not(test)))]
        native_controls::cancel_search(window);
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.search = None;
        self.refresh_search(cx);
        self.list_scroll.scroll_to(Default::default());
        cx.notify();
    }

    fn list_screen(&mut self, content: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        let now = now_ms();
        let query = self
            .search
            .as_ref()
            .map(|input| input.read(cx).text())
            .unwrap_or_default();
        self.refresh_list_rows(&query, now, cx);
        self.reconcile_swipes(now);
        let no_results = self.list_rows.is_empty();
        let status = self
            .scoped()
            .find_map(|env| match &env.status {
                Status::Connecting => Some(format!("Reconnecting to {}", env.base)),
                Status::Failed(message) => Some(message.clone()),
                _ if !no_results && env.search_status == SearchStatus::Failed => {
                    Some("Message search unavailable. Showing local matches.".into())
                }
                _ => None,
            })
            .or_else(|| self.save_warning.clone());
        // UIKit positions the title in the window and the filters at GPUI bounds.
        // Keep both stationary while the results animate into the selected tab.
        let results = content
            .flex_1()
            .min_h_0()
            .children(self.share_banner(cx))
            .when(self.search.is_some() && query.is_empty(), |d| {
                d.child(self.recent(cx))
            })
            .children(status.map(|text| div().px_4().py_2().text_color(rgb(ERROR)).child(text)))
            .map(|d| {
                if no_results {
                    d.child(self.thread_empty(&query))
                } else {
                    d.child(
                        list(
                            self.list_scroll.clone(),
                            cx.processor(move |this, index, _, cx| this.thread_row(index, now, cx)),
                        )
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .pb(px(TAB_BAR_HEIGHT + 24.)),
                    )
                }
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.thread_header(&query, cx))
            .child(self.thread_filters(cx))
            .child(results)
    }
}

fn label(text: &'static str) -> impl IntoElement {
    div().text_size(px(13.)).text_color(rgb(MUTED)).child(text)
}

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let insets = window.insets();
        self.settings.prefs.appearance.set_system_light(matches!(
            window.appearance(),
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
        ));
        #[cfg(all(target_os = "ios", not(test)))]
        {
            let light = self.settings.prefs.appearance.is_light();
            if self.status_light.replace(light) != Some(light) {
                window.defer(cx, move |_, _| {
                    gpui_platform_ios::ios::set_status_bar_style(if light {
                        gpui_platform_ios::StatusBarContentStyle::Dark
                    } else {
                        gpui_platform_ios::StatusBarContentStyle::Light
                    });
                });
            }
        }
        let palette = self.settings.prefs.appearance.palette();
        let hint = crate::input::Hint(palette.placeholder);
        if cx.try_global() != Some(&hint) {
            cx.set_global(hint);
        }
        let size = self.settings.prefs.appearance.text_size();
        let font = self.settings.prefs.appearance.font();
        self.previews_frame(cx);
        let screen = self.navigation_view(window, cx);
        let bottom = insets.safe_area.bottom.max(insets.ime.bottom);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.text))
            .font_family(font)
            .text_size(px(size))
            .pt(insets.safe_area.top)
            .pb(bottom)
            .child(screen)
            .children(self.away_voice_pill(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell_model::Shell;

    pub(super) struct TestServerFile(pub std::path::PathBuf);
    impl gpui::Global for TestServerFile {}

    #[gpui::test]
    fn relaunch_reconnects_a_paired_server_without_the_one_time_code(
        cx: &mut gpui::TestAppContext,
    ) {
        let file = std::env::temp_dir().join(format!("t3-mobile-{}.json", std::process::id()));
        assert!(!file.exists());
        cx.set_global(TestServerFile(file.clone()));
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            App::new(commands.clone(), window, cx)
        });
        cx.update(|window, cx| {
            view.read(cx).url.clone().update(cx, |input, cx| {
                input.set_text("https://phone.test:8443/", window, cx)
            });
            view.read(cx)
                .token
                .clone()
                .update(cx, |input, cx| input.set_text("fixture-only", window, cx));
        });
        draw(cx);
        tap(cx, "connect");
        assert!(
            matches!(calls.try_recv(), Ok((1, Command::Connect(target))) if target.token.is_some())
        );
        assert!(!file.exists());
        view.update(cx, |app, cx| {
            app.apply(1, Update::Connected(Access::default()), cx);
            app.apply(1, Update::Failed("Offline. Retrying.".into()), cx);
        });
        cx.update(|window, cx| {
            let _relaunched = cx.new(|cx| App::new(commands.clone(), window, cx));
        });
        assert!(
            matches!(calls.try_recv(), Ok((_, Command::Connect(target)))
            if target.base == "https://phone.test:8443" && target.token.is_none()),
            "relaunch must reconnect to the original server without a new pairing code"
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            r#"["https://phone.test:8443"]"#
        );
        draw(cx);
        tap(cx, "settings");
        tap(cx, "settings-environments");
        tap(cx, "disconnect-1");
        assert!(matches!(calls.try_recv(), Ok((1, Command::Disconnect))));
        cx.update(|window, cx| {
            let _relaunched = cx.new(|cx| App::new(commands.clone(), window, cx));
        });
        assert!(calls.is_empty());
        tap(cx, "reconnect-0");
        assert!(matches!(calls.try_recv(), Ok((2, Command::Connect(target)))
            if target.base == "https://phone.test:8443" && target.token.is_none()));
        view.update(cx, |app, cx| {
            app.apply(2, Update::Connected(Access::default()), cx);
            app.apply(2, Update::PairingRequired("Expired".into()), cx);
            assert!(app.screen == Screen::Connect);
            assert_eq!(app.url.read(cx).text(), "https://phone.test:8443");
        });
        draw(cx);
        assert!(cx.debug_bounds("reconnect-0").is_none());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[]");
        std::fs::remove_file(file).unwrap();
    }

    #[gpui::test]
    fn restoring_servers_keeps_other_connections_when_one_expires(cx: &mut gpui::TestAppContext) {
        let file = std::env::temp_dir().join(format!("t3-servers-{}.json", std::process::id()));
        assert!(!file.exists());
        std::fs::write(&file, r#"["https://one.test","https://two.test","https://two.test","file:///invalid","https://bad.test/?pair","https://bad.test/#fragment"]"#).unwrap();
        cx.set_global(TestServerFile(file.clone()));
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| App::new(commands, window, cx));
        for (owner, expected) in [(1, "https://one.test"), (2, "https://two.test")] {
            assert!(
                matches!(calls.try_recv(), Ok((id, Command::Connect(target)))
                if id == owner && target.base == expected && target.token.is_none())
            );
        }
        assert!(calls.is_empty());
        view.update(cx, |app, cx| {
            app.apply(2, Update::Connected(Access::default()), cx);
            app.apply(1, Update::PairingRequired("Revoked".into()), cx);
            assert!(app.screen == Screen::List);
            assert_eq!(app.environments.len(), 1);
            assert!(app.environments[0].status == Status::Connected);
            app.apply(2, Update::PairingRequired("Expired".into()), cx);
            assert_eq!(app.url.read(cx).text(), "https://two.test");
        });
        assert!(matches!(calls.try_recv(), Ok((1, Command::Disconnect))));
        assert!(matches!(calls.try_recv(), Ok((2, Command::Disconnect))));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[]");
        std::fs::remove_file(file).unwrap();
    }

    #[gpui::test]
    fn unsaved_session_is_not_offered_for_reconnect(cx: &mut gpui::TestAppContext) {
        let (commands, _) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| App::new(commands, window, cx));
        draw(cx);
        tap(cx, "connect");
        view.update(cx, |app, cx| {
            app.apply(1, Update::SessionNotSaved, cx);
            app.apply(1, Update::Connected(Access::default()), cx);
            assert!(app.save_warning.is_some());
        });
        draw(cx);
        tap(cx, "settings");
        tap(cx, "settings-environments");
        tap(cx, "disconnect-1");
        assert!(cx.debug_bounds("reconnect-0").is_none());
    }

    pub(super) fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        // Apply queued platform changes such as the phone-sized window resize before hit testing.
        cx.run_until_parked_with_frame();
    }

    pub(super) fn tap(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        draw(cx);
        if cx.debug_bounds("moving-page").is_some() {
            advance_motion(cx, 300);
        }
    }

    pub(super) fn advance_motion(cx: &mut gpui::VisualTestContext, millis: u64) {
        cx.advance_clock(std::time::Duration::from_millis(millis));
        cx.update(|window, cx| {
            window.run_next_frame_callbacks(cx);
        });
        draw(cx);
    }

    #[gpui::test]
    fn swipe_back_keeps_the_thread_open_until_the_pop_finishes(cx: &mut gpui::TestAppContext) {
        use BackGesturePhase::*;
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(640.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.screen = Screen::List;
            app
        });
        draw(cx);
        view.update(cx, |app, cx| app.open(1, "a".into(), "Thread".into(), cx));
        draw(cx);
        assert!(matches!(calls.try_recv(), Ok((1, Command::Open(_)))));
        advance_motion(cx, 100);
        let pushing = cx.debug_bounds("back").unwrap().left();
        advance_motion(cx, 200);
        let origin = cx.debug_bounds("back").unwrap().left();
        assert!(pushing > origin && pushing < origin + px(390.));
        let gesture = |cx: &mut gpui::VisualTestContext, phase, progress| {
            cx.simulate_event(gpui::BackGestureEvent {
                phase,
                start_position: gpui::point(px(2.), px(90.)),
                progress,
            });
            draw(cx);
        };
        gesture(cx, Started, 0.);
        gesture(cx, Progressed, 0.4);
        assert_eq!(cx.debug_bounds("back").unwrap().left(), origin + px(156.));
        assert!(cx.debug_bounds("threads-tab").is_some());
        gesture(cx, Progressed, 0.2);
        assert_eq!(cx.debug_bounds("back").unwrap().left(), origin + px(78.));
        gesture(cx, Cancelled, 0.2);
        advance_motion(cx, 50);
        let returning = cx.debug_bounds("back").unwrap().left();
        assert!(returning > origin && returning < origin + px(78.));
        advance_motion(cx, 300);
        assert_eq!(cx.debug_bounds("back").unwrap().left(), origin);
        assert!(cx.debug_bounds("threads-tab").is_none());
        gesture(cx, Started, 0.);
        gesture(cx, Progressed, 0.6);
        gesture(cx, Committed, 0.6);
        advance_motion(cx, 50);
        assert!(cx.debug_bounds("back").unwrap().left() > origin + px(234.));
        assert!(calls.is_empty());
        advance_motion(cx, 300);
        assert!(matches!(calls.try_recv(), Ok((1, Command::Close))));
        assert!(calls.is_empty());
        assert!(cx.debug_bounds("back").is_none());
        assert!(cx.debug_bounds("moving-page").is_none());
        assert!(cx.debug_bounds("threads-tab").is_some());
    }

    #[gpui::test]
    fn native_dock_keeps_stable_tags_and_yields_to_overlays_and_back(
        cx: &mut gpui::TestAppContext,
    ) {
        use glass::{Layer, NativeTabs, Trace};
        cx.set_global(Trace::default());
        cx.set_global(NativeTabs);
        let (tx, _rx) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(tx, window, cx);
            let mut env = Environment::new(1, "https://one.test".into());
            env.access = Access {
                read: true,
                operate: true,
                ..Default::default()
            };
            env.status = Status::Connected;
            app.environments.push(env);
            app.settings.prefs.hide_projects = true;
            app.screen = Screen::List;
            app
        });
        let dock = |cx: &gpui::VisualTestContext| {
            cx.read(|app| {
                let trace = app.global::<Trace>().0.borrow();
                let mut bars = trace.iter().filter_map(|(layer, bounds)| match layer {
                    Layer::NativeTabs {
                        visible,
                        selected,
                        compose,
                        ..
                    } => {
                        assert_eq!(bounds.bottom(), px(844.));
                        Some((*visible, *selected, !compose.is_empty()))
                    }
                    _ => None,
                });
                let first = bars.next();
                assert!(bars.next().is_none());
                first
            })
        };
        let press = |cx: &mut gpui::VisualTestContext, tag| {
            view.update_in(cx, |app, window, cx| app.tab_pressed(tag, window, cx));
            draw(cx);
        };
        draw(cx);
        assert_eq!(dock(cx), Some((0b1101, 0, true)));
        assert!(cx.debug_bounds("threads-tab").is_none());
        assert!(cx.debug_bounds("new-thread").is_none());
        press(cx, 1);
        assert_eq!(dock(cx), Some((0b1101, 0, true)));
        press(cx, 3);
        assert_eq!(dock(cx), Some((0b1101, 3, true)));
        view.update(cx, |app, _| assert!(!app.shows_native_thread_controls()));
        press(cx, 2);
        advance_motion(cx, 300);
        assert_eq!(dock(cx), Some((0b1101, 2, true)));
        tap(cx, "usage-server");
        assert!(dock(cx).is_none());
        press(cx, 0);
        view.update(cx, |app, _| {
            assert!(app.screen == Screen::Usage && app.usage.picker)
        });
        let swipe = |cx: &mut gpui::VisualTestContext, phase, progress| {
            cx.simulate_event(gpui::BackGestureEvent {
                phase,
                progress,
                start_position: gpui::point(px(2.), px(90.)),
            });
            draw(cx);
        };
        swipe(cx, BackGesturePhase::Started, 0.);
        swipe(cx, BackGesturePhase::Committed, 0.8);
        assert_eq!(dock(cx), Some((0b1101, 2, true)));
        swipe(cx, BackGesturePhase::Started, 0.);
        swipe(cx, BackGesturePhase::Progressed, 0.4);
        assert!(dock(cx).is_none());
        press(cx, 3);
        swipe(cx, BackGesturePhase::Cancelled, 0.4);
        advance_motion(cx, 300);
        assert_eq!(dock(cx), Some((0b1101, 2, true)));
        press(cx, 0);
        view.update(cx, |app, _| {
            assert!(app.transition.is_some() && app.shows_native_thread_controls())
        });
        press(cx, 4);
        view.update(cx, |app, _| assert!(!app.shows_native_thread_controls()));
        advance_motion(cx, 300);
        view.update(cx, |app, _| assert!(app.screen == Screen::ChooseProject));
    }

    #[gpui::test]
    fn settings_swipe_returns_one_level_and_respects_reduce_motion(cx: &mut gpui::TestAppContext) {
        use BackGesturePhase::*;
        let (commands, _) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(720.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.screen = Screen::List;
            app
        });
        draw(cx);
        let tab = cx.debug_bounds("settings").unwrap();
        cx.simulate_click(tab.center(), gpui::Modifiers::default());
        draw(cx);
        let start = cx.debug_bounds("settings-general").unwrap().left();
        advance_motion(cx, 75);
        let middle = cx.debug_bounds("settings-general").unwrap().left();
        advance_motion(cx, 150);
        let end = cx.debug_bounds("settings-general").unwrap().left();
        assert!(start > middle && middle > end);
        tap(cx, "settings-general");
        tap(cx, "settings-language");
        let swipe = |cx: &mut gpui::VisualTestContext, phase, progress| {
            cx.simulate_event(gpui::BackGestureEvent {
                phase,
                start_position: gpui::point(px(1.), px(120.)),
                progress,
            });
            draw(cx);
        };
        swipe(cx, Started, 0.);
        swipe(cx, Progressed, 0.5);
        assert!(cx.debug_bounds("settings-language").is_some());
        swipe(cx, Committed, 0.6);
        advance_motion(cx, 300);
        view.update(cx, |app, cx| {
            assert!(app.screen == Screen::SettingsPage(settings::Page::General));
            cx.set_reduce_motion(true);
        });
        swipe(cx, Started, 0.);
        swipe(cx, Progressed, 0.4);
        assert!(cx.debug_bounds("moving-page").is_none());
        swipe(cx, Committed, 0.6);
        assert!(cx.debug_bounds("settings-general").is_some());
        assert!(cx.debug_bounds("moving-page").is_none());
        tap(cx, "usage");
        tap(cx, "usage-server");
        swipe(cx, Started, 0.);
        swipe(cx, Committed, 0.8);
        view.update(cx, |app, _| {
            assert!(app.screen == Screen::Usage && !app.usage.picker)
        });
    }

    #[gpui::test]
    fn scan_requires_confirming_the_shown_server_and_keeps_the_code_out_of_inputs(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            App::new(commands, window, cx)
        });
        draw(cx);
        let scan = |cx: &mut gpui::VisualTestContext, reply| {
            tap(cx, "scan-qr");
            view.update(cx, |app, _| {
                app.camera.take().unwrap().try_send(reply).unwrap()
            });
            cx.run_until_parked();
            draw(cx);
        };
        for status in [1, 2, 3, 0] {
            scan(cx, qr::result(status, Some("unrelated")));
            view.update(cx, |app, cx| {
                assert!(app.scanned.is_none());
                assert_eq!(app.url.read(cx).text(), "http://127.0.0.1:16030");
                assert_eq!(app.status == Status::Idle, status == 1);
            });
        }
        let valid = || {
            qr::result(
                0,
                Some("https://app.t3.codes/pair?host=https%3A%2F%2Fremote.test#token=fixture"),
            )
        };
        scan(cx, valid());
        assert!(cx.debug_bounds("scanned-server").is_some());
        let check_token = |cx: &mut gpui::VisualTestContext, visible| {
            view.update(cx, |app, _| {
                let review = app.scanned.as_ref().unwrap();
                assert_eq!(review.token_text() == "fixture", visible);
            });
        };
        check_token(cx, false);
        tap(cx, "toggle-scanned-token");
        check_token(cx, true);
        tap(cx, "toggle-scanned-token");
        check_token(cx, false);
        tap(cx, "toggle-scanned-token");
        cx.deactivate_window();
        draw(cx);
        check_token(cx, false);
        tap(cx, "toggle-scanned-token");
        scan(cx, valid());
        check_token(cx, false);
        tap(cx, "manual-entry");
        assert!(cx.debug_bounds("scanned-server").is_none());
        assert!(cx.debug_bounds("toggle-scanned-token").is_none());
        scan(cx, valid());
        view.update(cx, |app, cx| {
            assert_eq!(
                app.scanned.as_ref().unwrap().pairing.base,
                "https://remote.test"
            );
            assert!(app.token.read(cx).text().is_empty());
        });
        assert!(calls.is_empty());
        tap(cx, "connect");
        assert!(matches!(calls.try_recv(), Ok((1, Command::Connect(target)))
            if target.base == "https://remote.test" && target.token.as_deref() == Some("fixture")));
        view.update(cx, |app, cx| {
            assert!(app.scanned.is_none());
            assert!(app.token.read(cx).text().is_empty());
        });
        tap(cx, "cancel-connect");
        assert!(matches!(calls.try_recv(), Ok((1, Command::Disconnect))));
        assert!(cx.debug_bounds("scan-qr").is_some());
    }

    #[gpui::test]
    fn vertical_scroll_ignores_sideways_swipes(cx: &mut gpui::TestAppContext) {
        let (commands, _) = async_channel::unbounded();
        let (_, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(500.)));
            let mut app = App::new(commands, window, cx);
            for id in 1..20 {
                app.environments
                    .push(Environment::new(id, format!("https://server-{id}.test")));
            }
            app.screen = Screen::SettingsPage(settings::Page::Environments);
            app
        });
        draw(cx);
        let start = cx.debug_bounds("environment-1").unwrap();
        for (phase, dx) in [
            (gpui::TouchPhase::Started, 0.),
            (gpui::TouchPhase::Moved, -60.),
        ] {
            cx.simulate_event(gpui::TouchEvent {
                phase,
                position: start.center() + gpui::point(px(dx), px(0.)),
                ..Default::default()
            });
            draw(cx);
        }
        assert_eq!(cx.debug_bounds("environment-1").unwrap().top(), start.top());
    }

    #[gpui::test]
    fn reading_above_the_end_stays_in_place_as_messages_arrive(cx: &mut gpui::TestAppContext) {
        let (commands, _) = async_channel::unbounded();
        let messages = |count: usize| {
            Update::Transcript(
                "a".into(),
                (0..count)
                    .map(|i| Entry {
                        id: i.to_string(),
                        kind: Kind::Assistant,
                        text: format!("Message {i}").into(),
                    })
                    .collect(),
            )
        };
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(640.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.open(1, "a".into(), "Thread".into(), cx);
            app.apply(1, messages(100), cx);
            app
        });
        draw(cx);
        let y = |cx: &mut gpui::VisualTestContext| cx.debug_bounds("message-95").unwrap().top();
        let bottom = y(cx);
        assert!(bottom > px(0.) && bottom < px(640.));
        for step in 1..=16 {
            cx.simulate_event(gpui::ScrollEvent {
                position: gpui::point(px(190.), px(300.)),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(2.))),
                source: gpui::ScrollSource::Touch,
                ..Default::default()
            });
            draw(cx);
            assert_eq!(y(cx), bottom + px(2. * step as f32));
        }
        view.update(cx, |app, cx| app.apply(1, messages(101), cx));
        draw(cx);
        assert_eq!(
            y(cx),
            bottom + px(32.),
            "incoming text moved the reading position"
        );
        assert!(cx.debug_bounds("message-0").is_none());
        let mut streaming = messages(101);
        if let Update::Transcript(_, entries) = &mut streaming {
            entries[100].text = "Streaming a long response. ".repeat(6).into();
        }
        view.update(cx, |app, cx| app.apply(1, streaming, cx));
        draw(cx);
        assert_eq!(y(cx), bottom + px(32.));
        cx.simulate_event(gpui::ScrollEvent {
            position: gpui::point(px(190.), px(300.)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-500.))),
            source: gpui::ScrollSource::Touch,
            ..Default::default()
        });
        draw(cx);
        let end = cx.debug_bounds("message-100").unwrap().bottom();
        view.update(cx, |app, cx| app.apply(1, messages(102), cx));
        draw(cx);
        assert_eq!(cx.debug_bounds("message-101").unwrap().bottom(), end);
    }

    #[gpui::test]
    fn usage_tabs_follow_their_own_filter_and_ignore_outdated_windows(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::net::{UsageRead, UsageReport};
        use serde_json::json;
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(320.), px(640.)));
            let mut app = App::new(commands, window, cx);
            for id in [1, 2] {
                app.environments
                    .push(Environment::new(id, format!("https://{id}.test")));
                app.apply(
                    id,
                    Update::Connected(Access {
                        settings_write: false,
                        providers_manage: false,
                        access_write: false,
                        terminal_read: false,
                        terminal_operate: false,
                        preview_operate: false,
                        epoch: id,
                        files_read: false,
                        files_write: false,
                        git_write: false,
                        diagnostics: id == 1,
                        read: true,
                        operate: true,
                    }),
                    cx,
                );
            }
            app.filter = Some(1);
            app.screen = Screen::List;
            app
        });
        draw(cx);
        tap(cx, "usage");
        assert!(matches!(calls.try_recv(), Ok((1, Command::Limits { .. }))));
        let summary = |read, wait| {
            let Ok((
                1,
                Command::Usage {
                    generation,
                    span: Some(span),
                    epoch: 1,
                    read: asked,
                    await_refresh,
                },
            )) = calls.try_recv()
            else {
                panic!("expected a usage query")
            };
            assert_eq!((asked, await_refresh), (read, wait));
            (generation, span)
        };
        let (generation, span) = summary(UsageRead::Provisional, false);
        assert!(matches!(calls.try_recv(), Ok((2, Command::Limits { .. }))));
        tap(cx, "usage-tokens-tab");
        tap(cx, "usage-cost-tab");
        assert!(calls.is_empty());
        for target in ["usage", "usage-server", "usage-tokens-tab", "usage-days-30"] {
            let bounds = cx.debug_bounds(target).unwrap();
            assert!(
                bounds.size.height >= px(44.) && bounds.size.width >= px(44.),
                "{target} {bounds:?}"
            );
        }
        assert_eq!(
            crate::usage_data::enumerate_days(&span.since_day, &span.until_day).len(),
            30
        );
        let report = || {
            UsageReport::decode(&json!({
                "contractVersion":6, "readAt":"2026-01-12T00:00:00Z", "timeZone":span.time_zone,
                "sinceDay":span.since_day, "untilDay":span.until_day, "scanDurationMs":10,
                "pricing":{"status":"fresh","source":"fixture","fetchedAt":null,"knownModels":1},
                "sources":[{"fingerprint":{"hostId":"phone","provider":"codex","resolvedHomePath":"fixture","volumeId":"a"},
                    "status":"ok","scannedFiles":1,"skippedFiles":0,"malformedRecords":0,
                    "distinctSessions":1,"message":null,"refreshing":true}],
                "buckets":[{"day":span.until_day,"provider":"codex","model":"test-model",
                    "totals":{"uncachedInputTokens":100,"cachedInputTokens":800,"cacheCreationTokens":30,
                        "outputTokens":20,"reasoningTokens":5},
                    "costUsd":10,"cacheSavingsUsd":30,"categoryCostUsd":{"input":1,"cacheRead":5,"cacheWrite":1,"output":3},
                    "fastCostUsd":2,"speedPremiumUsd":1,"costSource":"modelPriced","records":2,"unpricedRecords":0,"sessions":1}]
            }))
        };
        view.update(cx, |app, cx| {
            app.apply(1, Update::Usage(generation, report()), cx)
        });
        draw(cx);
        let (next, same) = summary(UsageRead::Recent, false);
        assert_eq!(span, same);
        view.update(cx, |app, cx| {
            app.apply(1, Update::Usage(next, report()), cx)
        });
        let (next, same) = summary(UsageRead::Recent, true);
        assert_eq!(span, same);
        draw(cx);
        for section in [
            "usage-chart",
            "usage-providers",
            "usage-totals",
            "usage-cost",
        ] {
            let bounds = cx
                .debug_bounds(section)
                .unwrap_or_else(|| panic!("missing {section}"));
            assert!(
                bounds.size.height > px(50.) && bounds.right() <= px(320.),
                "{section} {bounds:?}"
            );
        }
        view.update(cx, |app, cx| {
            app.usage.scroll.scroll_to_end();
            cx.notify();
        });
        draw(cx);
        let models = cx.debug_bounds("usage-models").unwrap();
        assert!(models.size.height > px(50.) && models.right() <= px(320.));
        let tabs = cx.debug_bounds("usage").unwrap();
        assert!(models.bottom() <= tabs.top(), "{models:?} {tabs:?}");
        view.update(cx, |app, cx| {
            app.usage.scroll.scroll_to(Default::default());
            cx.notify();
        });
        draw(cx);
        tap(cx, "usage-tokens-tab");
        assert!(calls.is_empty());
        let mut refreshed = report().unwrap();
        refreshed
            .merged
            .models
            .resize(150, refreshed.merged.models[0].clone());
        view.update(cx, |app, cx| {
            app.apply(1, Update::Usage(next, Ok(refreshed)), cx)
        });
        draw(cx);
        assert!(cx.debug_bounds("usage-model-149").is_none());
        view.update(cx, |app, cx| {
            app.usage.scroll.scroll_to_end();
            cx.notify();
        });
        draw(cx);
        assert!(cx.debug_bounds("usage-chart").is_none());
        assert!(cx.debug_bounds("usage-model-149").unwrap().bottom() <= tabs.top());
        view.update(cx, |app, cx| {
            app.usage.scroll.scroll_to(Default::default());
            cx.notify();
        });
        draw(cx);
        tap(cx, "usage-limits-tab");
        tap(cx, "usage-tokens-tab");
        while calls.try_recv().is_ok() {}
        tap(cx, "usage-days-1");
        assert!(
            matches!(calls.try_recv(),Ok((1,Command::Usage{span:Some(hours),..})) if hours.hourly)
        );
        view.update(cx, |app, cx| {
            app.apply(1, Update::Usage(next, report()), cx)
        });
        draw(cx);
        assert!(cx.debug_bounds("usage-chart").is_none());
        tap(cx, "usage-server");
        assert!(
            cx.debug_bounds("usage-all").is_some(),
            "missing all environments"
        );
        view.update(cx, |app, _| {
            let rows: Vec<serde_json::Value> =
                serde_json::from_str(&app.native_usage_options()).unwrap();
            assert!(rows.iter().all(|row| row["selected"] == true));
            assert_eq!(rows[0]["label"], "All environments");
            assert_eq!(rows[1]["label"], "1.test");
            assert_eq!(rows[1]["subtitle"], "Loading usage…");
        });
        tap(cx, "usage-server-1");
        assert!(matches!(
            calls.try_recv(),
            Ok((1, Command::Usage { span: None, .. }))
        ));
        assert!(calls.is_empty());
        assert!(cx.debug_bounds("usage-message").is_some());
        tap(cx, "usage-limits-tab");
        let (
            2,
            Command::Limits {
                epoch: 2,
                generation,
                fresh: false,
            },
        ) = calls.try_recv().unwrap()
        else {
            panic!("expected a limits query")
        };
        let limits = crate::provider_limits::decode_change(2, &json!({"type":"snapshot","config":{"providers":[{
            "driver":"codex","instanceId":"second","enabled":true,"installed":true,"status":"ready",
            "usageLimits":{"windows":[{"id":"session","kind":"session","label":"Session","usedPercent":25}]}
        }]}})).unwrap();
        view.update(cx, |app, cx| {
            app.apply(2, Update::Limits(generation, Ok(limits)), cx);
            app.apply(
                2,
                Update::Limits(generation, Ok(crate::provider_limits::Change::Refreshed)),
                cx,
            )
        });
        draw(cx);
        assert!(cx.debug_bounds("usage-limit-card").is_some());
        assert!(cx.debug_bounds("usage-days-1").is_none());
        view.update(cx, |app, _| {
            let rows: Vec<serde_json::Value> =
                serde_json::from_str(&app.native_usage_options()).unwrap();
            assert_eq!(rows[0]["selected"], false);
            assert_eq!(rows[1]["selected"], false);
            assert_eq!(rows[2]["selected"], true);
            assert_eq!(
                rows[2]["subtitle"],
                "This connection does not have access to diagnostics and usage."
            );
        });
        for (phase, distance) in [
            (gpui::TouchPhase::Started, 0.),
            (gpui::TouchPhase::Moved, 85.),
            (gpui::TouchPhase::Ended, 85.),
        ] {
            cx.simulate_event(gpui::TouchEvent {
                phase,
                position: gpui::point(px(150.), px(170. + distance)),
                ..Default::default()
            });
            draw(cx);
        }
        let (
            2,
            Command::Limits {
                epoch: 2,
                generation: stale,
                fresh: true,
            },
        ) = calls.try_recv().unwrap()
        else {
            panic!("expected pull to refresh the included server")
        };
        tap(cx, "usage-server");
        tap(cx, "usage-server-2");
        assert!(matches!(
            calls.try_recv(),
            Ok((2, Command::Usage { span: None, .. }))
        ));
        assert!(cx.debug_bounds("usage-limit-card").is_none());
        tap(cx, "usage-server");
        tap(cx, "usage-all");
        assert!(matches!(
            calls.try_recv(),
            Ok((1, Command::Limits { epoch: 1, .. }))
        ));
        summary(UsageRead::Provisional, false);
        assert!(matches!(
            calls.try_recv(),
            Ok((2, Command::Limits { epoch: 2, .. }))
        ));
        view.update(cx, |app, cx| {
            app.apply(2, Update::Limits(stale, Err("stale".into())), cx);
            let rows: Vec<serde_json::Value> =
                serde_json::from_str(&app.native_usage_options()).unwrap();
            assert!(rows.iter().all(|row| row["selected"] == true));
        });
        draw(cx);
        assert!(cx.debug_bounds("limits-notices").is_none());
        tap(cx, "threads-tab");
        view.update(cx, |app, _| assert_eq!(app.filter, Some(1)));
    }

    #[gpui::test]
    fn cancelling_a_second_connection_drops_late_replies(cx: &mut gpui::TestAppContext) {
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            App::new(commands, window, cx)
        });
        draw(cx);
        tap(cx, "connect");
        assert!(matches!(calls.try_recv(), Ok((1, Command::Connect(_)))));
        view.update(cx, |app, cx| {
            app.apply(1, Update::Connected(Access::default()), cx)
        });
        draw(cx);
        tap(cx, "filter-environment");
        tap(cx, "environment-1");
        tap(cx, "settings");
        tap(cx, "settings-environments");
        tap(cx, "add-environment");
        cx.update(|window, cx| {
            view.read(cx).url.clone().update(cx, |input, cx| {
                input.set_text("https://second.test", window, cx)
            });
        });
        draw(cx);
        tap(cx, "connect");
        assert!(
            matches!(calls.try_recv(),Ok((2,Command::Connect(target))) if target.base=="https://second.test" && target.token.is_none())
        );
        tap(cx, "cancel-connect");
        assert!(matches!(calls.try_recv(), Ok((2, Command::Disconnect))));
        view.update(cx, |app, cx| {
            app.apply(2, Update::Connected(Access::default()), cx);
            assert_eq!(app.filter, Some(1));
            assert_eq!(app.environments.len(), 1);
        });
    }

    #[gpui::test]
    fn thread_list_scroll_only_paints_nearby_rows_and_opens_the_last_thread(
        cx: &mut gpui::TestAppContext,
    ) {
        use glass::{Layer, Trace};
        cx.set_global(Trace::default());
        let (commands, calls) = async_channel::unbounded();
        let threads: Vec<_> = (0..100)
            .map(|i| {
                let title = if i % 2 == 0 {
                    "A longer title that wraps to a second line on the phone"
                } else {
                    "Short"
                };
                serde_json::json!({"id":format!("{i:02}"), "projectId": format!("p{i:02}"), "title":title})
            })
            .collect();
        let projects: Vec<_> = (0..100)
            .map(
                |i| serde_json::json!({"id":format!("p{i:02}"), "title":format!("Project {i:02}")}),
            )
            .collect();
        let mut shell = Shell::default();
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{
            "projects":projects, "threads":threads
        }}));
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.connecting = Some(1);
            app.apply(
                1,
                Update::Connected(Access {
                    read: true,
                    operate: true,
                    ..Default::default()
                }),
                cx,
            );
            app.apply(1, Update::Threads(shell.projects(), shell.rows()), cx);
            app
        });
        draw(cx);
        assert!(cx.debug_bounds("thread-1-00").is_some());
        assert!(
            cx.debug_bounds("thread-1-99").is_none(),
            "the first frame laid out a thread many screens below the viewport"
        );
        tap(cx, "filter-project");
        let menu = cx.debug_bounds("thread-filter-menu").unwrap();
        let painted = |cx: &gpui::VisualTestContext, matches: &dyn Fn(&Layer) -> bool| {
            cx.read(|app| {
                let frame = app.global::<Trace>().0.borrow();
                assert!(matches!(frame.first(), Some((Layer::Begin, _))));
                assert!(matches!(frame.last(), Some((Layer::End, _))));
                frame
                    .iter()
                    .find_map(|(layer, b)| matches(layer).then_some(*b))
            })
        };
        let accent = view.update(cx, |app, _| app.settings.prefs.appearance.palette().accent);
        let selected_tab = painted(cx, &|l| {
            matches!(
                l,
                Layer::Tab {
                    index: 0,
                    selected: true,
                    tint,
                    ..
                } if *tint == accent
            )
        });
        assert_eq!(selected_tab, cx.debug_bounds("threads-tab"));
        assert_eq!(
            painted(cx, &|l| matches!(l, Layer::Dock { .. })),
            cx.debug_bounds("workspace-tabs")
        );
        assert_eq!(
            painted(cx, &|l| matches!(l, Layer::Compose { .. })),
            cx.debug_bounds("new-thread")
        );
        assert_eq!(
            painted(cx, &|l| matches!(l, Layer::Menu { .. })),
            Some(menu)
        );
        let clip = painted(cx, &|l| matches!(l, Layer::Viewport)).unwrap();
        let first = painted(cx, &|l| matches!(l, Layer::Row { selected: true, .. })).unwrap();
        assert_eq!(clip.top(), first.top());
        assert!(clip.bottom() <= menu.bottom());
        assert!(cx.debug_bounds("project-1-p99").is_none());
        cx.simulate_event(gpui::ScrollEvent {
            position: menu.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-5000.))),
            source: gpui::ScrollSource::Touch,
            ..Default::default()
        });
        draw(cx);
        assert!(cx.debug_bounds("thread-1-00").is_some());
        let last = painted(
            cx,
            &|l| matches!(l, Layer::Row {label, ..} if label == "Project 99"),
        );
        assert_eq!(last, cx.debug_bounds("project-1-p99"));
        tap(cx, "project-1-p99");
        assert!(painted(cx, &|l| matches!(l, Layer::Menu { .. })).is_none());
        assert!(cx.debug_bounds("thread-1-99").is_some());
        assert!(cx.debug_bounds("thread-1-00").is_none());
        tap(cx, "filter-project");
        assert!(menu.contains(&cx.debug_bounds("project-1-p99").unwrap().center()));
        tap(cx, "project-1-p99");
        tap(cx, "reset-thread-filters");
        for (tab, expected) in [
            ("threads-tab", Screen::List),
            ("settings", Screen::Settings),
            ("new-thread", Screen::ChooseProject),
        ] {
            let position = cx.debug_bounds(tab).unwrap().center();
            view.update(cx, |app, _| {
                assert!(
                    (0..app.list_rows.len()).any(|index| {
                        app.list_scroll
                            .bounds_for_item(index)
                            .is_some_and(|bounds| bounds.contains(&position))
                    }),
                    "no thread under {tab}"
                );
            });
            for phase in [gpui::TouchPhase::Started, gpui::TouchPhase::Ended] {
                cx.simulate_event(gpui::TouchEvent {
                    phase,
                    position,
                    ..Default::default()
                });
                draw(cx);
            }
            assert!(
                calls.is_empty(),
                "touching {tab} opened a thread underneath"
            );
            view.update(cx, |app, _| assert!(app.screen == expected));
            if expected != Screen::List {
                advance_motion(cx, 300);
                tap(cx, "threads-tab");
            }
        }
        for step in 0..30 {
            cx.simulate_event(gpui::ScrollEvent {
                position: gpui::point(px(195.), px(450.)),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-420.))),
                source: gpui::ScrollSource::Touch,
                ..Default::default()
            });
            draw(cx);
            if step == 3 {
                let anchor = view.update(cx, |app, cx| {
                    let top = app.list_scroll.logical_scroll_top();
                    assert!(top.item_ix > 0);
                    let id = app.list_rows[top.item_ix].thread_id().unwrap().to_owned();
                    let mut rows = shell.rows();
                    let mut new = rows[0].clone();
                    new.id = "new".into();
                    new.updated_ms = Some(now_ms());
                    rows.insert(0, new);
                    app.apply(1, Update::Threads(shell.projects(), rows), cx);
                    (id, top.offset_in_item)
                });
                draw(cx);
                view.update(cx, |app, _| {
                    let top = app.list_scroll.logical_scroll_top();
                    assert_eq!(
                        app.list_rows[top.item_ix].thread_id(),
                        Some(anchor.0.as_str())
                    );
                    assert_eq!(top.offset_in_item, anchor.1);
                });
            }
        }
        assert!(cx.debug_bounds("thread-1-00").is_none());
        let last = cx.debug_bounds("thread-1-99").unwrap();
        assert!(last.bottom() <= cx.debug_bounds("threads-tab").unwrap().top());
        tap(cx, "thread-1-99");
        assert!(
            painted(cx, &|l| matches!(
                l,
                Layer::Dock { .. } | Layer::Compose { .. }
            ))
            .is_none()
        );
        assert!(matches!(calls.try_recv(), Ok((1, Command::Open(id))) if id == "99"));
        tap(cx, "back");
        assert_eq!(cx.debug_bounds("thread-1-99"), Some(last));
    }

    #[gpui::test]
    fn colliding_ids_search_and_send_on_the_selected_environment(cx: &mut gpui::TestAppContext) {
        let (commands, calls) = async_channel::unbounded();
        let mut shell = Shell::default();
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{
            "projects":[{"id":"p","title":"Project"}],
            "threads":[{"id":"a","projectId":"p","title":"First"}]
        }}));
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            for owner in [1, 2] {
                app.environments.push(Environment::new(
                    owner,
                    format!("https://server-{owner}.test"),
                ));
                app.connecting = Some(owner);
                app.apply(
                    owner,
                    Update::Connected(Access {
                        settings_write: false,
                        providers_manage: false,
                        access_write: false,
                        terminal_read: false,
                        terminal_operate: false,
                        preview_operate: false,
                        epoch: 5,
                        files_read: false,
                        files_write: false,
                        git_write: false,
                        diagnostics: false,
                        read: true,
                        operate: owner == 2,
                    }),
                    cx,
                );
                app.apply(owner, Update::Threads(shell.projects(), shell.rows()), cx);
            }
            app
        });
        draw(cx);
        tap(cx, "filter-environment");
        tap(cx, "all-environments");
        assert!(cx.debug_bounds("thread-1-a").is_some());
        assert!(cx.debug_bounds("thread-2-a").is_some());
        view.update(cx, |app, cx| {
            use thread_filters::Filter;
            let rows: Vec<serde_json::Value> =
                serde_json::from_str(&app.native_options(Filter::Project)).unwrap();
            let second = rows.iter().find(|row| row["id"] == "project-2-p").unwrap();
            assert_eq!(second["selected"], false);
            app.environments.reverse();
            app.choose_option(Filter::Project, second["id"].as_str().unwrap(), cx);
            assert_eq!((app.filter, app.project.as_deref()), (Some(2), Some("p")));
            app.choose_option(Filter::Project, "project-1-p", cx);
            assert_eq!(
                app.filter,
                Some(2),
                "ignore an option outside the current scope"
            );
            app.choose_option(Filter::Project, "all-projects", cx);
            assert_eq!((app.filter, app.project.as_deref()), (Some(2), None));
            app.choose_option(Filter::Environment, "all-environments", cx);
            app.environments.reverse();
        });
        draw(cx);
        tap(cx, "filter-environment");
        tap(cx, "environment-2");
        tap(cx, "find");
        cx.simulate_input("topic");
        draw(cx);
        view.update(cx, |app, _| {
            assert_eq!(app.environments[0].search_status, SearchStatus::Ready);
            assert_eq!(app.environments[1].search_status, SearchStatus::Pending);
        });
        cx.advance_clock(std::time::Duration::from_millis(121));
        cx.run_until_parked();
        let Ok((
            2,
            Command::Search {
                generation, query, ..
            },
        )) = calls.try_recv()
        else {
            panic!("scoped search")
        };
        assert_eq!(query, "topic");
        assert!(calls.is_empty());
        let hits = || {
            Results::decode(&serde_json::json!({"matches":[{
                "threadId":"a","projectId":"p","source":"user","snippet":"topic"
            }]}))
        };
        view.update(cx, |app, cx| {
            app.apply(2, Update::Matches(generation - 1, hits()), cx);
            assert_eq!(app.environments[1].search_status, SearchStatus::Pending);
        });
        draw(cx);
        assert!(cx.debug_bounds("thread-2-a").is_none());
        view.update(cx, |app, cx| {
            app.apply(2, Update::Matches(generation, hits()), cx);
            assert_eq!(app.environments[1].search_status, SearchStatus::Ready);
        });
        draw(cx);
        tap(cx, "thread-2-a");
        assert!(matches!(calls.try_recv(),Ok((2,Command::Open(id))) if id=="a"));
        view.update(cx, |app, cx| {
            app.apply(1, Update::Transcript("a".into(), vec![]), cx)
        });
        draw(cx);
        tap(cx, "message-input");
        cx.simulate_input("reply");
        draw(cx);
        tap(cx, "send");
        assert!(calls.is_empty());
        view.update(cx, |app, cx| {
            app.apply(2, Update::Transcript("a".into(), vec![]), cx)
        });
        draw(cx);
        tap(cx, "send");
        assert!(
            matches!(calls.try_recv(),Ok((2,Command::Send {epoch:5,destination:Destination::Thread(id),text})) if id=="a" && text=="reply")
        );
        view.update(cx, |app, cx| app.apply(1, Update::Sent(Ok(None)), cx));
        draw(cx);
        tap(cx, "send");
        assert!(calls.is_empty());
        view.update(cx, |app, cx| {
            app.apply(2, Update::Sent(Err("Retry".into())), cx)
        });
        draw(cx);
        tap(cx, "send");
        assert!(matches!(calls.try_recv(),Ok((2,Command::Send {text,..})) if text=="reply"));
        view.update(cx, |app, cx| app.apply(2, Update::Sent(Ok(None)), cx));
        draw(cx);
        tap(cx, "send");
        assert!(calls.is_empty());
        tap(cx, "back");
        assert!(matches!(calls.try_recv(), Ok((2, Command::Close))));
        tap(cx, "clear-search");
        tap(cx, "recent-0");
        tap(cx, "clear-search");
        tap(cx, "clear-search-history");
        assert!(cx.debug_bounds("recent-0").is_none());
        tap(cx, "cancel-search");
        tap(cx, "settings");
        tap(cx, "settings-environments");
        tap(cx, "disconnect-2");
        tap(cx, "settings-back");
        assert!(matches!(calls.try_recv(), Ok((2, Command::Disconnect))));
        view.update(cx, |app, cx| {
            app.apply(2, Update::Threads(shell.projects(), shell.rows()), cx)
        });
        tap(cx, "threads-tab");
        assert!(cx.debug_bounds("thread-2-a").is_none());
        assert!(cx.debug_bounds("thread-1-a").is_some());
    }

    #[gpui::test]
    fn launch_waits_for_confirmation_and_uses_an_empty_project_and_selected_model(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(320.), px(640.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.connecting = Some(1);
            app.apply(
                1,
                Update::Connected(Access {
                    settings_write: false,
                    providers_manage: false,
                    access_write: false,
                    terminal_read: false,
                    terminal_operate: false,
                    preview_operate: false,
                    epoch: 3,
                    files_read: false,
                    files_write: false,
                    git_write: false,
                    diagnostics: false,
                    read: true,
                    operate: true,
                }),
                cx,
            );
            app.apply(
                1,
                Update::Threads(
                    vec![Project {
                        scratch: false,
                        default_worktree: None,
                        tracks_folders: false,
                        tracked_folders: 0,
                        auto_selectable: true,
                        scripts: Vec::new(),
                        id: "p".into(),
                        title: "Empty".into(),
                        root: "/fixture".into(),
                        favicon_path: None,
                        project_icon: None,
                        repository: None,
                        default_model: None,
                    }],
                    vec![],
                ),
                cx,
            );
            app.apply(
                1,
                Update::Models(
                    ["first", "second"]
                        .into_iter()
                        .map(|slug| Model {
                            instance_id: "provider".into(),
                            slug: slug.into(),
                            options: vec![],
                            label: slug.into(),
                        })
                        .collect(),
                    Some(Box::new(crate::environment_settings::Info::decode(
                        &serde_json::json!({"providers":[{
                            "instanceId":"provider","driver":"codex","enabled":true,"status":"ready",
                            "models":[{"slug":"first","name":"first"},{"slug":"second","name":"second"}]
                        }]}),
                    ))),
                ),
                cx,
            );
            app
        });
        draw(cx);
        tap(cx, "new-thread");
        tap(cx, "project-1-p");
        tap(cx, "pick-model");
        advance_motion(cx, 400);
        tap(cx, "settings-model-second");
        tap(cx, "settings-save");
        advance_motion(cx, 400);
        tap(cx, "message-input");
        cx.simulate_input("hello");
        draw(cx);
        assert!(
            std::iter::from_fn(|| calls.try_recv().ok())
                .all(|(_, command)| !matches!(command, Command::Send { .. }))
        );
        tap(cx, "send");
        assert!(
            matches!(calls.try_recv(), Ok((1,Command::Send{epoch:3,destination:Destination::New{project,model,..},text})) if project=="p" && model.slug=="second" && text=="hello")
        );
        assert!(calls.is_empty());
        view.update(cx, |app, cx| {
            app.apply(1, Update::Sent(Ok(Some("launched".into()))), cx)
        });
        draw(cx);
        assert!(matches!(calls.try_recv(), Ok((1, Command::Open(id))) if id=="launched"));
        assert!(cx.debug_bounds("back").is_some());
    }

    #[gpui::test]
    fn project_navigation_scopes_duplicate_titles_and_settings_returns_to_the_list(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, _calls) = async_channel::unbounded();
        let mut shell = Shell::default();
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{
            "projects":[{"id":"p","title":"Shared"},{"id":"q","title":"Shared"}],
            "threads":[{"id":"a","projectId":"p","title":"First"},{"id":"b","projectId":"q","title":"Second"}]
        }}));
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.connecting = Some(1);
            app.next_owner = 2;
            app.apply(
                1,
                Update::Connected(Access {
                    settings_write: false,
                    providers_manage: false,
                    access_write: false,
                    terminal_read: false,
                    terminal_operate: false,
                    preview_operate: false,
                    epoch: 1,
                    files_read: false,
                    files_write: false,
                    git_write: false,
                    diagnostics: false,
                    read: false,
                    operate: false,
                }),
                cx,
            );
            app.apply(1, Update::Threads(shell.projects(), shell.rows()), cx);
            app
        });
        draw(cx);
        tap(cx, "projects");
        tap(cx, "project-1-q");
        assert!(cx.debug_bounds("thread-1-a").is_none());
        assert!(cx.debug_bounds("thread-1-b").is_some());
        tap(cx, "settings");
        tap(cx, "threads-tab");
        assert!(cx.debug_bounds("thread-1-a").is_none());
        tap(cx, "filter-project");
        assert!(cx.debug_bounds("thread-filter-menu").is_some());
        tap(cx, "settings");
        assert!(cx.debug_bounds("thread-filter-menu").is_none());
        assert!(cx.debug_bounds("thread-1-b").is_some());
        tap(cx, "filter-environment");
        tap(cx, "environment-1");
        assert!(cx.debug_bounds("thread-1-a").is_none());
        tap(cx, "filter-project");
        tap(cx, "all-projects");
        assert!(cx.debug_bounds("thread-1-a").is_some());
        tap(cx, "find");
        cx.simulate_input("first");
        draw(cx);
        tap(cx, "filter-project");
        tap(cx, "project-1-q");
        assert!(cx.debug_bounds("clear-search").is_some());
        assert!(cx.debug_bounds("thread-1-a").is_none());
        assert!(cx.debug_bounds("thread-1-b").is_none());
        tap(cx, "reset-thread-filters");
        assert!(cx.debug_bounds("thread-1-a").is_some());
        assert!(cx.debug_bounds("thread-1-b").is_none());
        tap(cx, "filter-project");
        tap(cx, "project-1-q");
        view.update(cx, |app, cx| {
            let mut projects = shell.projects();
            projects.retain(|p| p.id != "q");
            app.apply(1, Update::Threads(projects, shell.rows()), cx);
        });
        draw(cx);
        tap(cx, "filter-project");
        tap(cx, "all-projects");
        assert!(cx.debug_bounds("thread-1-a").is_some());
    }

    #[gpui::test]
    fn find_opens_the_matching_thread_and_survives_back_until_cleared(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, calls) = async_channel::unbounded();
        let mut shell = Shell::default();
        shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{
            "threads":[{"id":"a","title":"First"},{"id":"b","title":"Second"}]
        }}));
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            app.environments
                .push(Environment::new(1, "https://one.test".into()));
            app.connecting = Some(1);
            app.next_owner = 2;
            app.apply(
                1,
                Update::Connected(Access {
                    settings_write: false,
                    providers_manage: false,
                    access_write: false,
                    terminal_read: false,
                    terminal_operate: false,
                    preview_operate: false,
                    epoch: 1,
                    files_read: false,
                    files_write: false,
                    git_write: false,
                    diagnostics: false,
                    read: false,
                    operate: false,
                }),
                cx,
            );
            app.apply(1, Update::Threads(shell.projects(), shell.rows()), cx);
            app
        });
        draw(cx);
        view.update_in(cx, |app, window, cx| {
            app.native_search_changed("", window, cx);
            let input = app.search.as_ref().unwrap();
            assert!(!input.focus_handle(cx).is_focused(window));
            app.native_search_changed("sec", window, cx);
        });
        draw(cx);
        assert!(cx.debug_bounds("thread-1-a").is_none());
        tap(cx, "thread-1-b");
        assert!(matches!(calls.try_recv(), Ok((1, Command::Open(id))) if id == "b"));
        tap(cx, "back");
        assert!(matches!(calls.try_recv(), Ok((1, Command::Close))));
        assert!(cx.debug_bounds("thread-1-a").is_none());
        tap(cx, "clear-search");
        assert!(cx.debug_bounds("thread-1-a").is_some());
        cx.simulate_input("missing");
        draw(cx);
        assert!(cx.debug_bounds("thread-1-b").is_none());
        tap(cx, "cancel-search");
        assert!(cx.debug_bounds("thread-1-b").is_some());
        assert!(cx.debug_bounds("find").is_some());
        assert!(calls.is_empty());
    }
}
