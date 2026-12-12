use super::components::{group, row, section};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{Variant, icon_button, spinner};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call, command_id};
use crate::projects::ProjectIcon;
use crate::settings_archive::{self as archive, Entry, Snapshot, Target};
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
    result: Option<Result<Snapshot, String>>,
    refresh_again: bool,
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
            });
        let (groups, show_environment) =
            archive::groups(snapshots, selected_project, &self.projects, bar.data());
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
            load.result = Some(Err("Failed to load archived threads.".to_owned()));
        }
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
            load.result = Some(result.and_then(|value| {
                serde_json::from_value::<
                    crate::wire::generated::OrchestrationGetArchivedShellSnapshotSuccess,
                >(value)
                .map(Snapshot::from)
                .map_err(|_| "The server returned an invalid archive snapshot.".to_owned())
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
            title: command.failure().to_owned(),
            description: Some(if message.is_empty() {
                "An error occurred.".to_owned()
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
            Self::report_failure(command, "The environment is not connected.".to_owned(), cx);
        }
        cx.notify();
    }

    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (target, title) = self.confirmation.clone()?;
        let (confirm, dismiss) = (cx.entity(), cx.entity());
        let message = format!(
            "Delete thread \"{title}\"?\nThis permanently clears conversation history for this thread."
        );
        Some(confirm_dialog(
            ConfirmSpec::from_message("archive-delete-thread", &message).destructive(),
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
        icon_button(command.label(), variant, enabled, cx)
            .tooltip(tooltip(command.label()))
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
                let description = format!(
                    "{prefix}Archived {} · Created {}",
                    relative_label(Some(entry.thread.archived_at()), now),
                    relative_label(Some(&entry.thread.created_at), now)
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
                                PopupMenuItem::new(command.label())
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

    fn status(&self, cx: &App) -> AnyElement {
        let loading = self.loads.values().any(|load| load.request.is_some());
        let error = self
            .loads
            .values()
            .find_map(|load| load.result.as_ref()?.as_ref().err());
        let muted = Tokens::of(cx).muted_foreground;
        let (icon, title, description) = if loading {
            (
                spinner(14., muted),
                "Loading archived threads",
                "Checking connected environments.",
            )
        } else {
            let icon = Icon::new(Icons::Archive)
                .size_3p5()
                .text_color(muted)
                .into_any_element();
            match error {
                Some(error) => (icon, "Could not load archived threads", error.as_str()),
                None => (
                    icon,
                    "No archived threads",
                    "Archived threads will appear here.",
                ),
            }
        };
        let heading = h_flex().items_center().gap_2().child(icon).child(title);
        div()
            .px_6()
            .child(section(
                "Archived threads",
                group(
                    vec![
                        row(
                            heading,
                            description.to_owned(),
                            None,
                            gpui::Empty.into_any_element(),
                            self.wide,
                            cx,
                        )
                        .into_any_element(),
                    ],
                    cx,
                ),
            ))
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
