use super::*;
use crate::localization::key_or_text;
use crate::settings_source_control::{Discovery, Item, ProviderOffers, SourceControlConfig};
use crate::status::CallEvent;
use crate::{clone_flow, environments};
use gpui::{EventEmitter, FocusHandle, KeyBinding, WeakEntity};
use gpui_component::{
    Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
};
use serde_json::{Value, json};

pub const TOKEN_BASE: u64 = 1 << 63;
const CONTEXT: &str = "ProjectSource";

actions!(project_source, [CloseProjectSource]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("escape", CloseProjectSource, Some(CONTEXT))]
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Target {
    pub id: String,
    pub label: String,
    pub primary: bool,
    pub read: bool,
    pub operate: bool,
    pub source_write: bool,
}

pub(super) enum Outcome {
    AddFolder(String),
    Added {
        primary: bool,
        project: String,
        label: String,
    },
    Published,
}

#[derive(Clone, PartialEq, Eq)]
enum Source {
    Folder,
    Url,
    Host(String),
}

enum Mode {
    Add(Source),
    Publish {
        cwd: String,
        provider: Option<String>,
        public: bool,
        protocol: clone_flow::Protocol,
    },
}

enum Pending {
    Settings,
    Discovery,
    Add { project: String },
    StartClone { project: String },
    WatchClone { project: String },
    RetryClone { project: String },
    Publish,
}

struct Form {
    mode: Mode,
    target: Target,
    offers: Option<ProviderOffers>,
    clone_settings: clone_flow::ServerSettings,
    discovery: Option<Discovery>,
    error: Option<String>,
    progress: Option<String>,
    busy: bool,
    retry_clone: Option<String>,
    finished: bool,
}

impl Form {
    fn options(&self) -> Vec<&Item> {
        let Some(offers) = &self.offers else {
            return Vec::new();
        };
        let mut providers: Vec<_> = self
            .discovery
            .iter()
            .flat_map(|data| &data.providers)
            .filter(|provider| offers.includes(&provider.kind))
            .collect();
        providers.sort_by(|left, right| {
            left.repository_unavailable()
                .is_some()
                .cmp(&right.repository_unavailable().is_some())
                .then_with(|| left.label.cmp(&right.label))
        });
        providers
    }

    fn provider(&self, kind: &str) -> Option<&Item> {
        self.options()
            .into_iter()
            .find(|item| item.kind == kind && item.repository_unavailable().is_none())
    }

    fn repository_prefill(&self) -> String {
        let Mode::Publish {
            provider: Some(kind),
            ..
        } = &self.mode
        else {
            return String::new();
        };
        self.provider(kind)
            .and_then(|item| item.auth.as_ref()?.account.as_ref())
            .map(|account| format!("{account}/"))
            .unwrap_or_default()
    }

    fn permission_error(&self) -> Option<String> {
        match &self.mode {
            Mode::Add(Source::Folder) if !self.target.operate => Some(key_or_text(
                "5082405bb2a3d920",
                "This connection cannot add projects.",
            )),
            Mode::Add(Source::Folder) => None,
            Mode::Add(_) if !self.target.operate || !self.target.source_write => Some(
                "Cloning requires permission to change source control and add projects.".to_owned(),
            ),
            Mode::Publish { .. } if !self.target.source_write => {
                Some("This connection cannot publish repositories.".to_owned())
            }
            Mode::Publish { .. } if !self.target.read => {
                Some("This connection cannot read source control settings.".to_owned())
            }
            _ => None,
        }
    }

    fn can_retry_clone(&self) -> bool {
        !self.busy && self.target.operate && self.target.source_write
    }
}

pub(super) struct ProjectSource {
    actions: ActionSender,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    window: gpui::AnyWindowHandle,
    targets: Vec<Target>,
    form: Option<Form>,
    repository: Entity<InputState>,
    path: Entity<InputState>,
    reset_inputs: bool,
    session: u64,
    pending: HashMap<u64, Pending>,
}

impl EventEmitter<Outcome> for ProjectSource {}

impl ProjectSource {
    pub(super) fn new(actions: ActionSender, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let repository = cx.new(|cx| InputState::new(window, cx));
        let path = cx.new(|cx| InputState::new(window, cx));
        for input in [&repository, &path] {
            cx.subscribe_in(
                input,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.submit(cx),
                    _ => {}
                },
            )
            .detach();
        }
        Self {
            actions,
            focus: cx.focus_handle(),
            previous_focus: None,
            window: window.window_handle(),
            targets: Vec::new(),
            form: None,
            repository,
            path,
            reset_inputs: false,
            session: 0,
            pending: HashMap::new(),
        }
    }

    pub(super) fn set_targets(&mut self, targets: Vec<Target>, cx: &mut Context<Self>) {
        if self.targets == targets {
            return;
        }
        self.targets = targets;
        let Some(form) = &mut self.form else { return };
        let Some(target) = self
            .targets
            .iter()
            .find(|target| target.id == form.target.id && target.primary == form.target.primary)
        else {
            self.end_calls();
            let form = self.form.as_mut().expect("open form");
            form.target.read = false;
            form.target.operate = false;
            form.target.source_write = false;
            form.offers = None;
            form.discovery = None;
            form.busy = false;
            form.error = Some("The selected environment disconnected.".into());
            self.reconcile();
            cx.notify();
            return;
        };
        let read_gained = !form.target.read && target.read;
        form.target = target.clone();
        if read_gained && !form.busy {
            form.error = None;
        }
        if !target.read {
            form.offers = None;
            form.discovery = None;
            self.pending
                .retain(|_, pending| !matches!(pending, Pending::Settings | Pending::Discovery));
            self.reconcile();
        } else if read_gained {
            self.load(cx);
        }
        cx.notify();
    }

    pub(super) fn set_config(
        &mut self,
        environment: &str,
        primary: bool,
        config: &SourceControlConfig,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.form.as_mut().filter(|form| {
            form.target.id == environment && form.target.primary == primary && form.target.read
        }) else {
            return;
        };
        if form.offers.as_ref() == Some(config.offers()) {
            return;
        }
        form.offers = Some(config.offers().clone());
        self.reconcile();
        cx.notify();
    }

    pub(super) fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.targets.first().cloned() {
            self.open(Mode::Add(Source::Folder), target, window, cx);
        }
    }

    pub(super) fn open_publish(
        &mut self,
        cwd: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.targets.iter().find(|target| target.primary).cloned() {
            self.open(
                Mode::Publish {
                    cwd,
                    provider: None,
                    public: false,
                    protocol: clone_flow::Protocol::Ssh,
                },
                target,
                window,
                cx,
            );
        }
    }

    fn open(&mut self, mode: Mode, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_none() {
            self.previous_focus = window.focused(cx);
        }
        self.set_form(mode, target, cx);
        window.focus(&self.focus, cx);
    }

    fn set_form(&mut self, mode: Mode, target: Target, cx: &mut Context<Self>) {
        self.end_calls();
        self.session += 1;
        self.form = Some(Form {
            mode,
            target,
            offers: None,
            clone_settings: Default::default(),
            discovery: None,
            error: None,
            progress: None,
            busy: false,
            retry_clone: None,
            finished: false,
        });
        self.reset_inputs = true;
        self.load(cx);
        cx.notify();
    }

    fn choose_target(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.form.as_ref().is_some_and(|form| {
            !form.busy && form.target.id != id && matches!(form.mode, Mode::Add(_))
        }) && let Some(target) = self.targets.iter().find(|target| target.id == id).cloned()
        {
            self.set_form(Mode::Add(Source::Folder), target, cx);
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.end_calls();
        self.form = None;
        if let Some(previous) = self.previous_focus.take() {
            let window = self.window;
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| window.focus(&previous, cx));
            });
        }
        cx.notify();
    }

    fn sender(&self) -> Option<ActionSender> {
        let target = &self.form.as_ref()?.target;
        if target.primary {
            Some(self.actions.clone())
        } else {
            environments::sender(&target.id)
        }
    }

    fn end_calls(&mut self) {
        if let Some(sender) = self.sender() {
            for (token, pending) in &self.pending {
                if matches!(
                    pending,
                    Pending::Settings | Pending::Discovery | Pending::WatchClone { .. }
                ) {
                    let _ = sender.try_send(Action::EndCall { token: *token });
                }
            }
        }
        self.pending.clear();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.form.as_ref().is_some_and(|form| form.target.read) {
            self.call(Call::GetConfig, json!({}), Pending::Settings, cx);
            self.call(
                Call::DiscoverSourceControl,
                json!({}),
                Pending::Discovery,
                cx,
            );
        }
    }

    fn call(&mut self, call: Call, payload: Value, pending: Pending, cx: &mut Context<Self>) {
        static NEXT_TOKEN: AtomicU64 = AtomicU64::new(TOKEN_BASE);
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        if self.sender().is_some_and(|sender| {
            sender
                .try_send(Action::Call {
                    token,
                    call,
                    payload,
                })
                .is_ok()
        }) {
            self.pending.insert(token, pending);
        } else {
            self.fail("Could not reach the selected environment.".into(), cx);
        }
    }

    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.form {
            form.error = Some(error);
            form.busy = false;
            form.progress = None;
            cx.notify();
        }
    }

    fn reconcile(&mut self) {
        let Some(form) = &mut self.form else { return };
        let next_provider = form
            .options()
            .into_iter()
            .find(|item| item.repository_unavailable().is_none())
            .map(|item| item.kind.clone());
        match &form.mode {
            Mode::Add(Source::Host(kind)) if form.provider(kind).is_none() => {
                form.mode = Mode::Add(Source::Folder);
                self.reset_inputs = true;
            }
            Mode::Publish { provider, .. }
                if provider
                    .as_ref()
                    .and_then(|kind| form.provider(kind))
                    .is_none()
                    && *provider != next_provider =>
            {
                if let Mode::Publish { provider, .. } = &mut form.mode {
                    *provider = next_provider
                }
                self.reset_inputs = true;
            }
            _ => {}
        }
    }

    fn select_source(&mut self, source: Source, cx: &mut Context<Self>) {
        let Some(form) = self
            .form
            .as_mut()
            .filter(|form| !form.busy && !form.finished && form.retry_clone.is_none())
        else {
            return;
        };
        if let Source::Host(kind) = &source
            && form.provider(kind).is_none()
        {
            return;
        }
        match (&mut form.mode, source) {
            (Mode::Add(current), next) if *current != next => *current = next,
            (Mode::Publish { provider, .. }, Source::Host(kind))
                if provider.as_ref() != Some(&kind) =>
            {
                *provider = Some(kind);
            }
            _ => return,
        }
        form.error = None;
        self.reset_inputs = true;
        cx.notify();
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref().filter(|form| {
            form.target.primary
                && form.target.operate
                && !form.busy
                && matches!(form.mode, Mode::Add(Source::Folder))
        }) else {
            return;
        };
        let id = form.target.id.clone();
        let session = self.session;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(key_or_text("a98430e73239726f", "Add project").into()),
        });
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let result = picked.await;
            this.update(cx, |this, cx| {
                if this.session != session
                    || this.form.as_ref().is_none_or(|form| {
                        form.target.id != id
                            || !form.target.operate
                            || !matches!(form.mode, Mode::Add(Source::Folder))
                    })
                {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.first() {
                            let path = path.to_string_lossy().into_owned();
                            this.close(cx);
                            cx.emit(Outcome::AddFolder(path));
                        }
                    }
                    Ok(Err(error)) => this.fail(error.to_string(), cx),
                    _ => {}
                }
            })
            .ok();
        })
        .detach();
    }

    fn destination(&self, form: &Form, repository: &str, cx: &App) -> String {
        let path = self.path.read(cx).value();
        let path = path.trim();
        if !path.is_empty() {
            return path.to_owned();
        }
        let directory = clone_flow::directory_path(repository, form.clone_settings.ghq_layout);
        if directory.is_empty() {
            return String::new();
        }
        clone_flow::destination_path(
            &clone_flow::initial_query(form.clone_settings.base_directory.as_deref()),
            &directory,
        )
    }

    fn submission(&self, cx: &App) -> Option<(String, String)> {
        let form = self.form.as_ref()?;
        if form.busy
            || form.finished
            || form.retry_clone.is_some()
            || form.permission_error().is_some()
            || self.reset_inputs
        {
            return None;
        }
        let input = self.repository.read(cx).value();
        let repository = input.trim();
        match &form.mode {
            Mode::Add(Source::Folder) => {
                let path = self.path.read(cx).value();
                NewProject::from_path(path.trim())
                    .map(|project| (String::new(), project.workspace_root))
            }
            Mode::Add(source) if !repository.is_empty() => {
                if let Source::Host(kind) = source {
                    form.provider(kind)?;
                }
                let destination = self.destination(form, repository, cx);
                (!destination.is_empty()).then(|| (repository.into(), destination))
            }
            Mode::Publish {
                provider: Some(kind),
                ..
            } => {
                form.provider(kind)?;
                let (owner, name) = repository.split_once('/')?;
                (!owner.trim().is_empty() && !name.trim().is_empty()).then(|| {
                    (
                        repository.into(),
                        self.path.read(cx).value().trim().to_owned(),
                    )
                })
            }
            _ => None,
        }
    }

    fn retry_clone(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(form) = &mut self.form else {
            return false;
        };
        let Some(project) = form.retry_clone.clone() else {
            return false;
        };
        if form.can_retry_clone() {
            form.busy = true;
            form.error = None;
            self.call(
                Call::RetryProjectClone,
                json!({"projectId": project}),
                Pending::RetryClone { project },
                cx,
            );
            cx.notify();
        }
        true
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.retry_clone(cx) {
            return;
        }
        let Some((repository, path)) = self.submission(cx) else {
            return;
        };
        let Some(form) = &mut self.form else { return };
        let project = new_project_id();
        let (call, payload, pending) = match &form.mode {
            Mode::Add(Source::Folder) if form.target.primary => {
                self.close(cx);
                cx.emit(Outcome::AddFolder(path));
                return;
            }
            Mode::Add(Source::Folder) => {
                let Some(new) = NewProject::from_path(&path) else {
                    return;
                };
                (
                    Call::DispatchCommand,
                    crate::settings_welcome::create_project_payload(
                        &project,
                        &command_id(),
                        &new.title,
                        &new.workspace_root,
                    ),
                    Pending::Add { project },
                )
            }
            Mode::Add(source) => {
                let Some(new) = NewProject::from_path(&path) else {
                    return;
                };
                let mut payload = json!({
                    "projectId": project, "title": new.title,
                    "createdAt": crate::connection_diagnosis::iso(crate::auth::now_ms()),
                    "destinationPath": path,
                });
                if let Source::Host(kind) = source {
                    payload["provider"] = json!(kind);
                    payload["repository"] = json!(repository);
                    payload["protocol"] = json!(match kind.as_str() {
                        "github" | "cursor-origin" | "forgejo" | "tanstack-source" => "https",
                        _ => "ssh",
                    });
                } else {
                    payload["remoteUrl"] = json!(repository);
                }
                (
                    Call::StartProjectClone,
                    payload,
                    Pending::StartClone { project },
                )
            }
            Mode::Publish {
                cwd,
                provider: Some(kind),
                public,
                protocol,
            } => (
                Call::PublishRepository,
                json!({"cwd": cwd, "provider": kind, "repository": repository,
                    "visibility": if *public { "public" } else { "private" },
                    "remoteName": if path.is_empty() { "origin" } else { &path },
                    "protocol": match protocol { clone_flow::Protocol::Ssh => "ssh", clone_flow::Protocol::Https => "https" }}),
                Pending::Publish,
            ),
            Mode::Publish { provider: None, .. } => return,
        };
        form.error = None;
        form.busy = true;
        form.progress =
            matches!(pending, Pending::Publish).then(|| "Publishing repository…".into());
        self.call(call, payload, pending, cx);
        cx.notify();
    }

    pub(super) fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else { return };
        if let CallEvent::Progress(value) = event {
            let Some(Pending::WatchClone { project }) = self.pending.get(&token) else {
                return;
            };
            let Some(clone) = value
                .as_array()
                .and_then(|items| items.iter().find(|item| item["projectId"] == *project))
            else {
                return;
            };
            match clone["phase"].as_str() {
                Some("done") => self.added(project.clone(), cx),
                Some("failed" | "cancelled") => {
                    form.retry_clone = Some(project.clone());
                    if let Some(sender) = self.sender() {
                        let _ = sender.try_send(Action::EndCall { token });
                    }
                    self.pending.remove(&token);
                    self.fail(
                        clone["error"]
                            .as_str()
                            .unwrap_or("The clone did not finish.")
                            .into(),
                        cx,
                    );
                }
                _ => {
                    form.progress = Some(clone["percent"].as_u64().map_or_else(
                        || "Cloning…".into(),
                        |percent| format!("Cloning… {percent}%"),
                    ));
                    cx.notify();
                }
            }
            return;
        }
        let Some(pending) = self.pending.remove(&token) else {
            return;
        };
        let data = match event {
            CallEvent::Done(data) => data,
            CallEvent::Failed(error) => {
                if matches!(pending, Pending::Settings | Pending::Discovery) {
                    if !form.busy {
                        form.error = Some(error);
                    }
                    cx.notify();
                } else {
                    self.fail(error, cx);
                }
                return;
            }
            CallEvent::Progress(_) => unreachable!(),
        };
        match pending {
            Pending::Settings => {
                form.offers
                    .get_or_insert_with(|| ProviderOffers::from_settings(&data["settings"]));
                form.clone_settings = clone_flow::decode_config(&data);
                self.reconcile();
            }
            Pending::Discovery => {
                form.discovery = Some(Discovery::parse(&data));
                self.reconcile();
            }
            Pending::Add { project } => self.added(project, cx),
            Pending::RetryClone { .. } if data["applied"] != true => {
                self.fail("The server could not retry this clone.".into(), cx);
            }
            Pending::StartClone { project } | Pending::RetryClone { project } => {
                form.retry_clone = None;
                form.progress = Some("Cloning…".into());
                self.call(
                    Call::WatchProjectClones,
                    json!({}),
                    Pending::WatchClone { project },
                    cx,
                );
            }
            Pending::WatchClone { .. } => self.fail("The clone status stream closed.".into(), cx),
            Pending::Publish => {
                let repository = data["repository"]["nameWithOwner"].as_str().map_or_else(
                    || key_or_text("640914bc91985c4c", "Repository"),
                    str::to_owned,
                );
                let pushed = data["status"] == "pushed";
                form.busy = false;
                form.finished = true;
                form.progress = Some(if pushed {
                    format!("Published {repository}.")
                } else {
                    format!(
                        "Created {repository} and added its remote. Push when you have a commit."
                    )
                });
                cx.emit(Outcome::Published);
            }
        }
        cx.notify();
    }

    fn added(&mut self, project: String, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let outcome = Outcome::Added {
            primary: form.target.primary,
            project,
            label: form.target.label.clone(),
        };
        self.close(cx);
        cx.emit(outcome);
    }

    #[cfg(test)]
    pub(super) fn set_repository_for_test(
        &mut self,
        repository: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.repository
            .update(cx, |input, cx| input.set_value(repository, window, cx));
    }

    fn publish_options(
        &self,
        public: bool,
        protocol: clone_flow::Protocol,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let label = |text: String| div().text_sm().text_color(muted).child(text);
        let private = key_or_text("f1a92226021b1db2", "Private");
        let public_label = key_or_text("02c77a172072fe25", "Public");
        let visibility = [(false, private), (true, public_label)].map(|(choice, title)| {
            Button::new(title.clone())
                .small()
                .outline()
                .label(title)
                .selected(public == choice)
                .disabled(locked)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(form) = &mut this.form
                        && !form.busy
                        && let Mode::Publish { public, .. } = &mut form.mode
                    {
                        *public = choice;
                        cx.notify();
                    }
                }))
        });
        let transports = [
            (clone_flow::Protocol::Ssh, "SSH"),
            (clone_flow::Protocol::Https, "HTTPS"),
        ]
        .map(|(choice, title)| {
            Button::new(title)
                .small()
                .outline()
                .label(title)
                .selected(protocol == choice)
                .disabled(locked)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(form) = &mut this.form
                        && !form.busy
                        && let Mode::Publish { protocol, .. } = &mut form.mode
                    {
                        *protocol = choice;
                        cx.notify();
                    }
                }))
        });
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_4()
                    .child(
                        v_flex()
                            .gap_2()
                            .child(label(key_or_text("662ee5f0f9e31760", "Visibility")))
                            .child(h_flex().gap_2().children(visibility)),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(label(key_or_text("3309a41a16389eaa", "Protocol")))
                            .child(h_flex().gap_2().children(transports)),
                    ),
            )
            .child(label("Remote name (defaults to origin)".to_owned()))
            .child(Input::new(&self.path).disabled(locked).small())
            .into_any_element()
    }

    fn choice(
        &self,
        source: Source,
        label: String,
        selected: bool,
        disabled: bool,
        unavailable: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(match &source {
            Source::Folder => "project-source-folder".to_owned(),
            Source::Url => "project-source-url".to_owned(),
            Source::Host(kind) => format!("project-source-{kind}"),
        });
        let selector = id.to_string();
        let view = cx.entity();
        let button = Button::new(id)
            .outline()
            .small()
            .label(label)
            .selected(selected)
            .disabled(disabled || unavailable.is_some())
            .on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.select_source(source.clone(), cx))
            });
        div()
            .debug_selector(move || selector.clone())
            .child(button)
            .children(unavailable.map(|reason| div().max_w(px(220.)).text_xs().child(reason)))
            .into_any_element()
    }
}

impl Render for ProjectSource {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(form) = &self.form else {
            return gpui::Empty.into_any_element();
        };
        if self.reset_inputs {
            let prefill = form.repository_prefill();
            self.reset_inputs = false;
            self.repository
                .update(cx, |input, cx| input.set_value(prefill, window, cx));
            self.path
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        let (title, submit) = match &form.mode {
            Mode::Add(Source::Folder) => (
                key_or_text("a98430e73239726f", "Add project"),
                key_or_text("a98430e73239726f", "Add project"),
            ),
            Mode::Add(_) => (
                key_or_text("a98430e73239726f", "Add project"),
                "Clone project".to_owned(),
            ),
            Mode::Publish { .. } => (
                key_or_text("c81b748d11429657", "Publish repository"),
                key_or_text("c81b748d11429657", "Publish repository"),
            ),
        };
        let title_selector = format!("project-source-title-{title}");
        let add = matches!(form.mode, Mode::Add(_));
        let folder = matches!(form.mode, Mode::Add(Source::Folder));
        let retry = form.retry_clone.is_some();
        let locked = form.busy || form.finished || retry;
        let permission = form.permission_error();
        let theme = cx.theme();
        let (muted, background, border) = (theme.muted_foreground, theme.background, theme.border);
        let label = |text: String| div().text_sm().text_color(muted).child(text);

        let mut sources = Vec::new();
        if add {
            sources.push(self.choice(
                Source::Folder,
                "Existing folder".into(),
                folder,
                locked,
                None,
                cx,
            ));
            let url = matches!(form.mode, Mode::Add(Source::Url));
            sources.push(self.choice(
                Source::Url,
                key_or_text("43f8b64a91308514", "Git URL"),
                url,
                locked,
                None,
                cx,
            ));
        }
        for item in form.options() {
            let selected = match &form.mode {
                Mode::Add(Source::Host(kind)) => kind == &item.kind,
                Mode::Publish { provider, .. } => provider.as_ref() == Some(&item.kind),
                _ => false,
            };
            sources.push(self.choice(
                Source::Host(item.kind.clone()),
                item.label.clone(),
                selected,
                locked,
                item.repository_unavailable(),
                cx,
            ));
        }
        let status = form
            .error
            .as_deref()
            .or(form.progress.as_deref())
            .or(permission.as_deref())
            .or(
                (form.target.read && (form.offers.is_none() || form.discovery.is_none()))
                    .then_some("Checking available providers…"),
            )
            .or((!add && sources.is_empty())
                .then_some("Enable a provider in Source Control settings."));
        let view = cx.entity();
        let targets = self.targets.iter().cloned().map(|target| {
            let view = view.clone();
            let id = SharedString::from(format!("project-source-environment-{}", target.id));
            let selector = id.to_string();
            let button = Button::new(id)
                .outline()
                .small()
                .label(target.label.clone())
                .disabled(form.busy)
                .selected(form.target.id == target.id)
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.choose_target(&target.id, cx))
                });
            div().debug_selector(move || selector.clone()).child(button)
        });
        let path = if add {
            let browse = Button::new("project-source-browse")
                .small()
                .outline()
                .label(key_or_text("2e2db5059c528f47", "Browse"))
                .disabled(locked || permission.is_some())
                .on_click(cx.listener(|this, _, _, cx| this.browse(cx)));
            let input = h_flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .child(Input::new(&self.path).disabled(locked).small()),
                )
                .children((folder && form.target.primary).then_some(browse));
            let suggested = (!folder && self.path.read(cx).value().trim().is_empty())
                .then(|| self.destination(form, self.repository.read(cx).value().trim(), cx))
                .filter(|path| !path.is_empty());
            v_flex()
                .gap_2()
                .child(label(if folder {
                    key_or_text("44ef16f15cee8fc2", "Project folder")
                } else {
                    "Clone destination".to_owned()
                }))
                .child(input)
                .children(suggested.map(|path| div().text_xs().text_color(muted).child(path)))
                .into_any_element()
        } else {
            let Mode::Publish {
                public, protocol, ..
            } = form.mode
            else {
                unreachable!()
            };
            self.publish_options(public, protocol, locked, cx)
        };
        let close = Button::new("project-source-close")
            .small()
            .outline()
            .label(if form.finished {
                key_or_text("3289313a9cc92802", "Done")
            } else {
                key_or_text("10da7d087cc8511f", "Close")
            })
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)));
        let close = div()
            .debug_selector(|| "project-source-close".into())
            .child(close);
        let can_submit = if retry {
            form.can_retry_clone()
        } else {
            self.submission(cx).is_some()
        };
        let submit = Button::new("project-source-submit")
            .small()
            .primary()
            .label(if retry {
                "Retry clone".to_owned()
            } else {
                submit
            })
            .disabled(!can_submit)
            .on_click(cx.listener(|this, _, _, cx| this.submit(cx)));
        let submit = div()
            .debug_selector(|| "project-source-submit".into())
            .child(submit);
        let content = v_flex()
            .id("project-source-dialog")
            .overflow_y_scroll()
            .debug_selector(|| "project-source-dialog".into())
            .w_full()
            .max_w(px(528.))
            .max_h(window.viewport_size().height - px(32.))
            .gap_3()
            .p_4()
            .occlude()
            .rounded(px(12.))
            .border_1()
            .border_color(border)
            .bg(background)
            .shadow_lg()
            .child(
                div()
                    .debug_selector(move || title_selector.clone())
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .when(add && self.targets.len() > 1, |panel| {
                panel
                    .child(label(key_or_text("276c164b589875ce", "Environment")))
                    .child(h_flex().flex_wrap().gap_2().children(targets))
            })
            .when(!form.finished, |panel| {
                let repository = if matches!(form.mode, Mode::Add(Source::Url)) {
                    key_or_text("43f8b64a91308514", "Git URL")
                } else {
                    "Repository path".to_owned()
                };
                panel
                    .child(label(if add {
                        key_or_text("bc0c8d53701032db", "Source")
                    } else {
                        key_or_text("f6ee86dff72ea9ff", "Provider")
                    }))
                    .child(h_flex().flex_wrap().items_start().gap_2().children(sources))
                    .when(!folder, |panel| {
                        panel
                            .child(label(repository))
                            .child(Input::new(&self.repository).disabled(locked).small())
                    })
                    .child(path)
            })
            .children(
                status.map(|status| div().text_sm().text_color(muted).child(status.to_owned())),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(close)
                    .children((!form.finished).then_some(submit)),
            );
        div()
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &CloseProjectSource, _, cx| this.close(cx)))
            .child(
                div()
                    .id("project-source-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(background.opacity(0.64))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .child(content),
            )
            .into_any_element()
    }
}
