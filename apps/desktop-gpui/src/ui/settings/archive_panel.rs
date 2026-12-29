use super::components::{group, row, section};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{Variant, button, icon_button, spinner};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call, command_id};
use crate::localization::{format, format_slots, key_or_text, settings_text as tr};
use crate::projects::ProjectIcon;
use crate::settings_archive::{self as archive, Entry, EnvironmentVisibility, Snapshot, Target};
use crate::settings_labs::{Scope, resolve};
use crate::settings_scheduled_tasks::{ProjectsByEnvironment, relative_label};
use crate::status::CallEvent;
use crate::ui::add_to_machine::Notice;
use crate::ui::project_icon::project_icon;
use gpui::{ListAlignment, ListState, list};
use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

const PRIMARY: &str = "primary";

#[derive(Default)]
struct Load {
    request: Option<u64>,
    result: Option<Result<Snapshot, LoadError>>,
    refresh_again: bool,
}

enum LoadError {
    Disconnected,
    InvalidSnapshot,
    Server(String),
}

impl LoadError {
    fn message(&self) -> String {
        match self {
            Self::Disconnected => tr("The environment is not connected."),
            Self::InvalidSnapshot => tr("The server returned an invalid archive snapshot."),
            Self::Server(message) => message.clone(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Unarchive,
    Delete,
}

impl Command {
    const ALL: [Self; 2] = [Self::Unarchive, Self::Delete];

    fn label(self) -> &'static str {
        match self {
            Self::Unarchive => "Unarchive",
            Self::Delete => "Delete",
        }
    }

    fn icon(self) -> Icons {
        match self {
            Self::Unarchive => Icons::ArchiveX,
            Self::Delete => Icons::Trash,
        }
    }

    fn wire(self) -> &'static str {
        match self {
            Self::Unarchive => "thread.unarchive",
            Self::Delete => "thread.delete",
        }
    }

    fn failure(self) -> &'static str {
        match self {
            Self::Unarchive => "Failed to unarchive thread",
            Self::Delete => "Failed to delete thread",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Unarchive => "unarchive",
            Self::Delete => "delete",
        }
    }

    fn label_text(self) -> String {
        match self {
            Self::Delete => key_or_text("f02cb349294e714e", self.label()),
            _ => tr(self.label()),
        }
    }
}

enum Row {
    Header {
        title: String,
        icon: ProjectIcon,
        first: bool,
    },
    Thread {
        entry: Entry,
        first: bool,
        last: bool,
    },
}

pub(super) struct ArchivePanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    active: bool,
    wide: bool,
    loads: HashMap<String, Load>,
    pending: HashMap<u64, (Target, Command)>,
    confirmation: Option<(Target, String)>,
    projects: ProjectsByEnvironment,
    visibility: HashMap<String, EnvironmentVisibility>,
    rows: Vec<Row>,
    show_environment: bool,
    list: ListState,
    next_token: u64,
    _scope_subscription: Subscription,
}

impl gpui::EventEmitter<Notice> for ArchivePanel {}

impl ArchivePanel {
    pub fn new(actions: ActionSender, scope: Entity<ScopeBar>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&scope, |this, _, cx| this.sync_scope(cx));
        Self {
            actions,
            scope,
            active: false,
            wide: true,
            loads: HashMap::new(),
            pending: HashMap::new(),
            confirmation: None,
            projects: ProjectsByEnvironment::new(),
            visibility: HashMap::new(),
            rows: Vec::new(),
            show_environment: false,
            list: ListState::new(0, ListAlignment::Top, px(600.)),
            next_token: archive::TOKEN_BASE,
            _scope_subscription: subscription,
        }
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.loads.clear();
        self.confirmation = None;
        self.sync_scope(cx);
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            self.list.remeasure_items(0..self.rows.len());
            cx.notify();
        }
    }

    pub fn set_projects(&mut self, projects: ProjectsByEnvironment, cx: &mut Context<Self>) {
        if self.projects != projects {
            self.projects = projects;
            self.sync_scope(cx);
        }
    }

    pub fn set_visibility(
        &mut self,
        environment: String,
        visibility: EnvironmentVisibility,
        cx: &mut Context<Self>,
    ) {
        if self.visibility.get(&environment) != Some(&visibility) {
            self.visibility.insert(environment, visibility);
            if self.active {
                self.rebuild(cx);
            }
        }
    }

    pub fn disconnected(&mut self, environment: &str, cx: &mut Context<Self>) {
        self.pending
            .retain(|_, (target, _)| target.environment != environment);
        if self.loads.remove(environment).is_some() {
            self.rebuild(cx);
        }
    }

    pub fn cancel_confirmation(&mut self, cx: &mut Context<Self>) -> bool {
        if self.confirmation.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }

    pub fn sync_scope(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            self.rows.clear();
            self.list.reset(0);
            return;
        }
        let bar = self.scope.read(cx);
        let targets: Vec<_> =
            archive::connected_environments(&resolve(bar.search(), bar.data()), bar.data())
                .into_iter()
                .map(|environment| environment.id.clone())
                .collect();
        self.loads
            .retain(|environment, _| targets.contains(environment));
        for environment in targets
            .iter()
            .filter(|id| !self.loads.contains_key(*id))
            .cloned()
            .collect::<Vec<_>>()
        {
            self.refresh(&environment);
        }
        self.rebuild(cx);
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let bar = self.scope.read(cx);
        let scope = resolve(bar.search(), bar.data());
        let selected_project = match scope {
            Scope::Project(_) => bar.search().project.as_deref(),
            _ => None,
        };
        let snapshots = archive::connected_environments(&scope, bar.data())
            .into_iter()
            .filter_map(|environment| {
                let snapshot = self
                    .loads
                    .get(&environment.id)?
                    .result
                    .as_ref()?
                    .as_ref()
                    .ok()?;
                Some((environment, snapshot))
            })
            .collect::<Vec<_>>();
        let snapshots =
            archive::visible_snapshots(snapshots, &self.visibility, &bar.data().environments);
        let (groups, show_environment) = archive::groups(
            snapshots
                .iter()
                .map(|(environment, snapshot)| (*environment, snapshot)),
            selected_project,
            &self.projects,
            bar.data(),
        );
        self.show_environment = show_environment;
        self.rows.clear();
        for group in groups {
            self.rows.push(Row::Header {
                title: group.title,
                icon: group.icon,
                first: self.rows.is_empty(),
            });
            let count = group.entries.len();
            self.rows
                .extend(
                    group
                        .entries
                        .into_iter()
                        .enumerate()
                        .map(|(index, entry)| Row::Thread {
                            entry,
                            first: index == 0,
                            last: index + 1 == count,
                        }),
                );
        }
        let offset = self.list.logical_scroll_top();
        self.list.reset(self.rows.len());
        if offset.item_ix < self.rows.len() {
            self.list.scroll_to(offset);
        }
        if self
            .confirmation
            .as_ref()
            .is_some_and(|(target, _)| !self.contains(target))
        {
            self.confirmation = None;
        }
        cx.notify();
    }

    fn contains(&self, target: &Target) -> bool {
        self.rows
            .iter()
            .any(|row| matches!(row, Row::Thread { entry, .. } if &entry.target == target))
    }

    fn busy(&self, target: &Target) -> bool {
        self.pending.values().any(|(pending, _)| pending == target)
    }

    fn send(&mut self, environment: &str, call: Call, payload: Value) -> Option<u64> {
        let sender = if environment == PRIMARY {
            self.actions.clone()
        } else {
            crate::environments::sender(environment)?
        };
        let token = self.next_token;
        self.next_token += 1;
        sender
            .try_send(Action::Call {
                token,
                call,
                payload,
            })
            .ok()?;
        Some(token)
    }

    fn refresh(&mut self, environment: &str) {
        let request = self.send(environment, Call::GetArchivedShellSnapshot, json!({}));
        let load = self.loads.entry(environment.to_owned()).or_default();
        load.request = request;
        load.refresh_again = false;
        if request.is_none() {
            load.result = Some(Err(LoadError::Disconnected));
        }
    }

    fn retry_failed(&mut self, cx: &mut Context<Self>) {
        let failed: Vec<String> = self
            .loads
            .iter()
            .filter(|(_, load)| matches!(load.result, Some(Err(_))))
            .map(|(environment, _)| environment.clone())
            .collect();
        if failed.is_empty() {
            return;
        }
        for environment in failed {
            self.refresh(&environment);
        }
        self.rebuild(cx);
    }

    pub fn invalidate(
        &mut self,
        environment: &str,
        change: &archive::Change,
        cx: &mut Context<Self>,
    ) {
        let Some(load) = self.loads.get_mut(environment) else {
            return;
        };
        if let archive::Change::Activated(thread_id) = change {
            if load.request.is_none()
                && !matches!(&load.result, Some(Ok(snapshot)) if snapshot.contains(thread_id))
            {
                return;
            }
        }
        if load.request.is_some() {
            load.refresh_again = true;
        } else {
            self.refresh(environment);
            cx.notify();
        }
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        let result = match event {
            CallEvent::Progress(_) => return,
            CallEvent::Done(value) => Ok(value),
            CallEvent::Failed(message) => Err(message),
        };
        if let Some((environment, load)) = self
            .loads
            .iter_mut()
            .find(|(_, load)| load.request == Some(token))
        {
            if load.refresh_again {
                let environment = environment.clone();
                self.refresh(&environment);
                cx.notify();
                return;
            }
            load.request = None;
            load.result = Some(result.map_err(LoadError::Server).and_then(|value| {
                serde_json::from_value::<
                    crate::wire::generated::OrchestrationGetArchivedShellSnapshotSuccess,
                >(value)
                .map(Snapshot::from)
                .map_err(|_| LoadError::InvalidSnapshot)
            }));
            self.rebuild(cx);
            return;
        }
        let Some((target, command)) = self.pending.remove(&token) else {
            return;
        };
        match result {
            Ok(_) => {
                if let Some(load) = self.loads.get_mut(&target.environment) {
                    if let Some(Ok(snapshot)) = &mut load.result {
                        snapshot.remove(&target.thread_id);
                    }
                    self.invalidate(&target.environment, &archive::Change::SnapshotChanged, cx);
                    self.rebuild(cx);
                }
            }
            Err(error) => Self::report_failure(command, error, cx),
        }
        cx.notify();
    }

    fn report_failure(command: Command, message: String, cx: &mut Context<Self>) {
        cx.emit(Notice {
            title: tr(command.failure()),
            description: Some(if message.is_empty() {
                tr("An error occurred.")
            } else {
                message
            }),
            error: true,
        });
    }

    fn choose(&mut self, command: Command, target: &Target, title: &str, cx: &mut Context<Self>) {
        if !self.active || !self.contains(target) || self.busy(target) {
            return;
        }
        if command == Command::Delete && crate::settings::DeviceSettings::load().confirm_delete {
            self.confirmation = Some((target.clone(), title.to_owned()));
            cx.notify();
        } else {
            self.run(command, target, cx);
        }
    }

    fn run(&mut self, command: Command, target: &Target, cx: &mut Context<Self>) {
        if !self.active || !self.contains(target) || self.busy(target) {
            return;
        }
        let payload = json!({ "type": command.wire(), "commandId": command_id(), "threadId": target.thread_id });
        if let Some(token) = self.send(&target.environment, Call::DispatchCommand, payload) {
            self.pending.insert(token, (target.clone(), command));
        } else {
            Self::report_failure(command, tr("The environment is not connected."), cx);
        }
        cx.notify();
    }

    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (target, title) = self.confirmation.clone()?;
        let (confirm, dismiss) = (cx.entity(), cx.entity());
        let title = format("5e26a7ec14a66804", &[("title", title.as_str())])
            .unwrap_or_else(|| format!("Delete thread \"{title}\"?"));
        Some(confirm_dialog(
            ConfirmSpec::titled(
                "archive-delete-thread",
                title,
                tr("This permanently clears conversation history for this thread."),
            )
            .destructive(),
            move |_, cx| {
                confirm.update(cx, |this, cx| {
                    this.confirmation = None;
                    this.run(Command::Delete, &target, cx);
                    cx.notify();
                })
            },
            move |_, cx| {
                dismiss.update(cx, |this, cx| this.cancel_confirmation(cx));
            },
            window,
            cx,
        ))
    }

    fn action_button(&self, command: Command, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let target = entry.target.clone();
        let title = entry.thread.title.clone();
        let enabled = !self.busy(&target);
        let variant = match command {
            Command::Unarchive => Variant::Outline,
            Command::Delete => Variant::DestructiveOutline,
        };
        let id = format!(
            "archive-{}-{}-{}",
            command.id(),
            entry.target.environment,
            entry.target.thread_id
        );
        icon_button(id.clone(), variant, enabled, cx)
            .debug_selector(move || id.clone())
            .tooltip(tooltip(command.label_text()))
            .child(Icon::new(command.icon()).size_3p5())
            .when(enabled, |button| {
                button.on_click(cx.listener(move |this, _, _, cx| {
                    this.choose(command, &target, &title, cx);
                }))
            })
            .into_any_element()
    }

    fn list_item(&self, index: usize, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.rows.get(index) else {
            return gpui::Empty.into_any_element();
        };
        match item {
            Row::Header { title, icon, first } => h_flex()
                .px_10()
                .pt(if *first { px(0.) } else { px(32.) })
                .pb(px(16.))
                .items_center()
                .gap_2()
                .font_weight(FontWeight::SEMIBOLD)
                .child(project_icon(icon, 16., cx))
                .child(title.clone())
                .into_any_element(),
            Row::Thread { entry, first, last } => {
                let theme = Tokens::of(cx);
                let key = SharedString::from(format!(
                    "archive:{}:{}",
                    entry.target.environment, entry.target.thread_id
                ));
                let muted_border = theme.border.opacity(0.5);
                let prefix = self
                    .show_environment
                    .then(|| format!("{} · ", entry.environment_label))
                    .unwrap_or_default();
                let archived = relative_label(Some(entry.thread.archived_at()), now);
                let created = relative_label(Some(&entry.thread.created_at), now);
                let description = format!(
                    "{prefix}{}",
                    format_slots("5792186af998d39a", &[&archived, &created])
                        .unwrap_or_else(|| format!("Archived {archived} · Created {created}"))
                );
                let controls = h_flex()
                    .items_center()
                    .gap_2()
                    .children(Command::ALL.map(|command| self.action_button(command, entry, cx)));
                let busy = self.busy(&entry.target);
                let view = cx.entity();
                let (target, title) = (entry.target.clone(), entry.thread.title.clone());
                let inner = div()
                    .id(key)
                    .border_x_1()
                    .border_color(muted_border)
                    .when(*first, |item| item.border_t_1().rounded_t(px(12.)))
                    .when(*last, |item| item.rounded_b(px(12.)))
                    .border_b_1()
                    .child(row(
                        div().truncate().child(entry.thread.title.clone()),
                        description,
                        None,
                        controls.into_any_element(),
                        self.wide,
                        cx,
                    ))
                    .context_menu(move |menu, _, _| {
                        Command::ALL.into_iter().fold(menu, |menu, command| {
                            let (view, target, title) =
                                (view.clone(), target.clone(), title.clone());
                            menu.item(
                                PopupMenuItem::new(command.label_text())
                                    .icon(Icon::new(command.icon()))
                                    .disabled(busy)
                                    .on_click(move |_, _, cx| {
                                        view.update(cx, |this, cx| {
                                            this.choose(command, &target, &title, cx)
                                        })
                                    }),
                            )
                        })
                    });
                div()
                    .px_6()
                    .child(inner)
                    .when(index + 1 == self.rows.len(), |item| item.pb_12())
                    .into_any_element()
            }
        }
    }

    fn status(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let loading = self.loads.values().any(|load| load.request.is_some());
        let error = self
            .loads
            .values()
            .find_map(|load| load.result.as_ref()?.as_ref().err());
        let muted = Tokens::of(cx).muted_foreground;
        let (state, icon, title, description) = if loading {
            (
                "archive-loading",
                spinner(14., muted),
                tr("Loading archived threads"),
                tr("Checking connected environments."),
            )
        } else {
            let icon = Icon::new(Icons::Archive)
                .size_3p5()
                .text_color(muted)
                .into_any_element();
            match error {
                Some(error) => (
                    "archive-error",
                    icon,
                    tr("Could not load archived threads"),
                    error.message(),
                ),
                None => (
                    "archive-empty",
                    icon,
                    tr("No archived threads"),
                    tr("Archived threads will appear here."),
                ),
            }
        };
        let retry = (state == "archive-error").then(|| {
            button("archive-retry", Variant::Outline, true, cx)
                .child(tr("Try again"))
                .debug_selector(|| "archive-retry".to_owned())
                .on_click(cx.listener(|this, _, _, cx| this.retry_failed(cx)))
                .into_any_element()
        });
        let debug_title = title.clone();
        let heading = h_flex()
            .id(state)
            .debug_selector(|| state.to_owned())
            .items_center()
            .gap_2()
            .child(icon)
            .child(title);
        let heading = div()
            .debug_selector(move || format!("archive-status-{debug_title}"))
            .child(heading);
        let section_title = tr("Archived threads");
        let section_selector = format!("archive-section-{section_title}");
        div()
            .px_6()
            .child(section(
                section_title,
                group(
                    vec![
                        row(
                            heading,
                            description.to_owned(),
                            None,
                            retry.unwrap_or_else(|| gpui::Empty.into_any_element()),
                            self.wide,
                            cx,
                        )
                        .into_any_element(),
                    ],
                    cx,
                ),
            ))
            .debug_selector(move || section_selector.clone())
            .into_any_element()
    }
}

impl Render for ArchivePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.rows.is_empty() {
            return self.status(cx);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as i64);
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                list(
                    self.list.clone(),
                    cx.processor(move |this, index, _, cx| this.list_item(index, now, cx)),
                )
                .size_full(),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{PermissionState, ScopeRequirement};
    use crate::projects::MachineKind;
    use crate::settings_labs::{Environment, Project, ScopeData, ScopeSearch};
    use gpui::Modifiers;

    fn environment(id: &str, label: &str, display_url: &str) -> Environment {
        Environment {
            id: id.to_owned(),
            label: label.to_owned(),
            address: crate::settings_labs::environment_address(display_url, id),
            display_url: display_url.to_owned(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: true,
            permission: PermissionState::granted(ScopeRequirement::OrchestrationRead),
        }
    }

    fn project(key: &str, name: &str, environments: &[&str]) -> Project {
        Project {
            key: key.to_owned(),
            name: name.to_owned(),
            root: format!("/work/{key}"),
            icon: ProjectIcon::for_title(name),
            archived: false,
            environments: environments
                .iter()
                .map(|environment| (*environment).to_owned())
                .collect(),
        }
    }

    fn scope(environments: Vec<Environment>, projects: Vec<Project>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects,
        }
    }

    fn project_ids(environments: &[&str]) -> ProjectsByEnvironment {
        environments
            .iter()
            .map(|environment| {
                (
                    (*environment).to_owned(),
                    HashMap::from([
                        ("repo".to_owned(), vec!["p".to_owned()]),
                        ("other".to_owned(), vec!["other-p".to_owned()]),
                    ]),
                )
            })
            .collect()
    }

    fn thread_json(id: &str, project_id: &str, title: &str) -> Value {
        let mut fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/shell-thread-updated.json"
        ))
        .expect("thread fixture");
        let mut thread = fixture["thread"].take();
        thread["id"] = id.into();
        thread["projectId"] = project_id.into();
        thread["title"] = title.into();
        thread["archivedAt"] = "2026-03-01T00:00:00.000Z".into();
        thread
    }

    fn project_json(id: &str, title: &str) -> Value {
        let mut fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/shell-project-updated.json"
        ))
        .expect("project fixture");
        let mut project = fixture["project"].take();
        project["id"] = id.into();
        project["title"] = title.into();
        project
    }

    fn snapshot(projects: Vec<Value>, threads: Vec<Value>) -> Value {
        json!({
            "schemaVersion": 1,
            "snapshotSequence": 1,
            "projects": projects,
            "threads": threads,
        })
    }

    fn both_projects() -> Vec<Value> {
        vec![project_json("p", "Repo"), project_json("other-p", "Other")]
    }

    fn both_threads(environment: &str) -> Vec<Value> {
        vec![
            thread_json("same", "p", &format!("{environment} thread")),
            thread_json("other-thread", "other-p", "Other thread"),
        ]
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: impl Into<String>) {
        let selector = Box::leak(selector.into().into_boxed_str());
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }

    fn drain_calls(calls: &async_channel::Receiver<Action>) -> Vec<Action> {
        let mut drained = Vec::new();
        while let Ok(action) = calls.try_recv() {
            drained.push(action);
        }
        drained
    }

    fn snapshot_token(calls: &[Action]) -> u64 {
        calls
            .iter()
            .find_map(|action| match action {
                Action::Call {
                    token,
                    call: Call::GetArchivedShellSnapshot,
                    ..
                } => Some(*token),
                _ => None,
            })
            .expect("archive snapshot request")
    }

    fn dispatch(calls: &[Action]) -> Vec<(u64, Value)> {
        calls
            .iter()
            .filter_map(|action| match action {
                Action::Call {
                    token,
                    call: Call::DispatchCommand,
                    payload,
                } => Some((*token, payload.clone())),
                _ => None,
            })
            .collect()
    }

    fn thread_entries(dialog: &Entity<SettingsDialog>, cx: &App) -> Vec<(Target, String)> {
        dialog
            .read(cx)
            .archive
            .read(cx)
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Thread { entry, .. } => {
                    Some((entry.target.clone(), entry.environment_label.clone()))
                }
                Row::Header { .. } => None,
            })
            .collect()
    }

    fn open_archive(
        cx: &mut gpui::TestAppContext,
        data: ScopeData,
        projects: ProjectsByEnvironment,
        visibility: HashMap<String, EnvironmentVisibility>,
    ) -> (
        Entity<SettingsDialog>,
        async_channel::Receiver<Action>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (dialog, mut cx) =
            cx.add_window_view(|window, cx| SettingsDialog::new(actions.clone(), window, cx));
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.set_labs_data(data, None, cx);
                dialog.set_archive_projects(projects, cx);
                for (environment, visibility) in visibility {
                    dialog.set_archive_visibility(environment, visibility, cx);
                }
                dialog.open(window, cx);
                dialog.enter_section(Section::Archived, window, cx);
            });
        });
        (dialog, calls, cx)
    }

    #[gpui::test]
    fn archive_status_follows_a_runtime_language_switch(cx: &mut gpui::TestAppContext) {
        let _english = crate::localization::test_locale("en");
        let (dialog, _calls, ref mut cx) = open_archive(
            cx,
            scope(
                vec![environment(
                    "primary",
                    "Studio",
                    "https://primary.example:443",
                )],
                vec![project("repo", "Repo", &["primary"])],
            ),
            project_ids(&["primary"]),
            HashMap::from([("primary".to_owned(), EnvironmentVisibility::default())]),
        );
        draw(cx);
        assert!(
            cx.debug_bounds("archive-status-Loading archived threads")
                .is_some()
        );

        let _german = crate::localization::test_locale("de");
        cx.update(|_, cx| {
            let archive = dialog.read(cx).archive.clone();
            archive.update(cx, |_, cx| cx.notify());
        });
        draw(cx);
        assert!(
            cx.debug_bounds("archive-status-Archivierte Threads werden geladen")
                .is_some()
        );
        assert!(
            cx.debug_bounds("archive-section-Archivierte Threads")
                .is_some()
        );
        assert_eq!(Command::Delete.label_text(), "Löschen");
    }

    #[gpui::test]
    fn settings_entry_loads_pending_scope_labels_and_filters(cx: &mut gpui::TestAppContext) {
        let linked = "linked-archive-scope";
        let data = scope(
            vec![
                environment("primary", "Studio", "https://primary.example:443"),
                environment(linked, "Studio", "https://linked.example:443"),
            ],
            vec![
                project("repo", "Repo", &["primary", linked]),
                project("other", "Other", &["primary", linked]),
            ],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (dialog, calls, ref mut cx) = open_archive(
            cx,
            data,
            project_ids(&["primary", linked]),
            HashMap::from([
                ("primary".to_owned(), EnvironmentVisibility::default()),
                (linked.to_owned(), EnvironmentVisibility::default()),
            ]),
        );
        let primary_calls = drain_calls(&calls);
        let linked_calls_now = drain_calls(&linked_calls);
        let primary_token = snapshot_token(&primary_calls);
        let linked_token = snapshot_token(&linked_calls_now);
        draw(cx);
        assert!(cx.debug_bounds("archive-loading").is_some());

        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.on_archive_call(
                    primary_token,
                    CallEvent::Done(snapshot(both_projects(), both_threads("primary"))),
                    cx,
                );
                dialog.on_archive_call(
                    linked_token,
                    CallEvent::Done(snapshot(both_projects(), both_threads(linked))),
                    cx,
                );
            });
        });
        draw(cx);

        let entries = cx.update(|_, cx| thread_entries(&dialog, cx));
        let colliding: Vec<_> = entries
            .iter()
            .filter(|(target, _)| target.thread_id == "same")
            .collect();
        assert_eq!(colliding.len(), 2);
        assert!(colliding.iter().any(|(target, label)| {
            target.environment == "primary" && label == "Studio (primary.example)"
        }));
        assert!(colliding.iter().any(|(target, label)| {
            target.environment == linked && label == "Studio (linked.example)"
        }));

        let scope_bar = cx.update(|_, cx| dialog.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope_bar.update(cx, |scope, cx| {
                scope.set_search_for_test(
                    ScopeSearch {
                        project: Some("repo".to_owned()),
                        machine: Some(linked.to_owned()),
                    },
                    cx,
                );
            });
        });
        draw(cx);
        let (project_label, environment_label) = cx.update(|_, cx| {
            let scope = dialog.read(cx).scope.read(cx);
            (
                crate::settings_labs::project_label(scope.search(), scope.data()),
                crate::settings_labs::environment_trigger_label(scope.search(), scope.data()),
            )
        });
        assert_eq!(project_label, "Repo");
        assert_eq!(environment_label, "Studio \u{b7} linked.example");
        let entries = cx.update(|_, cx| thread_entries(&dialog, cx));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0.environment, linked);
        assert_eq!(entries[0].0.thread_id, "same");
        crate::environments::set_sender_for_test(linked, None);
    }

    #[gpui::test]
    fn failed_snapshot_retries_from_the_error_state(cx: &mut gpui::TestAppContext) {
        let data = scope(
            vec![environment("primary", "Primary", "https://primary.example")],
            vec![project("repo", "Repo", &["primary"])],
        );
        let (dialog, calls, ref mut cx) = open_archive(
            cx,
            data,
            project_ids(&["primary"]),
            HashMap::from([("primary".to_owned(), EnvironmentVisibility::default())]),
        );
        let token = snapshot_token(&drain_calls(&calls));
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.on_archive_call(token, CallEvent::Failed("Not authorized".to_owned()), cx);
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("archive-error").is_some());
        assert!(cx.debug_bounds("archive-retry").is_some());

        click(cx, "archive-retry");
        let retry = snapshot_token(&drain_calls(&calls));
        draw(cx);
        assert!(cx.debug_bounds("archive-loading").is_some());
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.on_archive_call(
                    retry,
                    CallEvent::Done(snapshot(Vec::new(), Vec::new())),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("archive-empty").is_some());
        assert!(cx.debug_bounds("archive-error").is_none());
    }

    #[gpui::test]
    fn tagged_parents_and_their_children_stay_out_of_archive_rows(cx: &mut gpui::TestAppContext) {
        let data = scope(
            vec![environment("primary", "Primary", "https://primary.example")],
            vec![project("repo", "Repo", &["primary"])],
        );
        let visibility = HashMap::from([(
            "primary".to_owned(),
            EnvironmentVisibility {
                hidden_tags: Some(vec!["private".to_owned()]),
                ..Default::default()
            },
        )]);
        let (dialog, calls, ref mut cx) =
            open_archive(cx, data, project_ids(&["primary"]), visibility);
        let token = snapshot_token(&drain_calls(&calls));
        let mut parent = thread_json("parent", "p", "Private parent");
        parent["tags"] = json!(["private"]);
        let mut child = thread_json("child", "p", "Child");
        child["lineage"] = json!({
            "parentThreadId": "parent",
            "relationshipToParent": "subagent",
            "rootThreadId": "parent"
        });
        let visible = thread_json("visible", "p", "Visible");
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.on_archive_call(
                    token,
                    CallEvent::Done(snapshot(
                        vec![project_json("p", "Repo")],
                        vec![parent, child, visible],
                    )),
                    cx,
                );
            });
        });
        draw(cx);
        let entries = cx.update(|_, cx| thread_entries(&dialog, cx));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0.thread_id, "visible");
    }

    #[gpui::test]
    fn same_thread_ids_route_actions_to_their_own_environment(cx: &mut gpui::TestAppContext) {
        let linked = "linked-archive-actions";
        let data = scope(
            vec![
                environment("primary", "Primary", "https://primary.example"),
                environment(linked, "Linked", "https://linked.example"),
            ],
            vec![project("repo", "Repo", &["primary", linked])],
        );
        let (linked_actions, linked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test(linked, Some(linked_actions));
        let (dialog, calls, ref mut cx) = open_archive(
            cx,
            data,
            project_ids(&["primary", linked]),
            HashMap::from([
                ("primary".to_owned(), EnvironmentVisibility::default()),
                (linked.to_owned(), EnvironmentVisibility::default()),
            ]),
        );
        let primary_token = snapshot_token(&drain_calls(&calls));
        let linked_token = snapshot_token(&drain_calls(&linked_calls));
        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.on_archive_call(
                    primary_token,
                    CallEvent::Done(snapshot(
                        vec![project_json("p", "Repo")],
                        vec![thread_json("same", "p", "Primary thread")],
                    )),
                    cx,
                );
                dialog.on_archive_call(
                    linked_token,
                    CallEvent::Done(snapshot(
                        vec![project_json("p", "Repo")],
                        vec![thread_json("same", "p", "Linked thread")],
                    )),
                    cx,
                );
            });
        });
        draw(cx);

        click(cx, format!("archive-unarchive-{linked}-same"));
        let linked_dispatch = dispatch(&drain_calls(&linked_calls));
        assert_eq!(linked_dispatch.len(), 1);
        assert_eq!(linked_dispatch[0].1["threadId"], "same");
        assert_eq!(linked_dispatch[0].1["type"], "thread.unarchive");
        let primary_busy = cx.update(|_, cx| {
            dialog.read(cx).archive.read(cx).busy(&Target {
                environment: "primary".to_owned(),
                thread_id: "same".to_owned(),
            })
        });
        assert!(!primary_busy);

        click(cx, "archive-unarchive-primary-same");
        let primary_dispatch = dispatch(&drain_calls(&calls));
        assert_eq!(primary_dispatch.len(), 1);
        assert_eq!(primary_dispatch[0].1["threadId"], "same");
        let linked_busy = cx.update(|_, cx| {
            dialog.read(cx).archive.read(cx).busy(&Target {
                environment: linked.to_owned(),
                thread_id: "same".to_owned(),
            })
        });
        assert!(linked_busy);

        cx.update(|_, cx| {
            dialog.update(cx, |dialog, cx| {
                dialog.on_archive_call(linked_dispatch[0].0, CallEvent::Done(json!({})), cx);
            });
        });
        draw(cx);
        let entries = cx.update(|_, cx| thread_entries(&dialog, cx));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0.environment, "primary");
        crate::environments::set_sender_for_test(linked, None);
    }
}
