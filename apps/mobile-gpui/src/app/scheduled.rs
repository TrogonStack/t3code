use super::*;
use crate::scheduled::{Reply, Report, Request, Task};
use crate::usage::parse_timestamp;
use crate::usage_data::{Zone, format_date_time_medium, format_upcoming, iso_from_ms};
use gpui::Div;
use serde_json::{Value, json};

mod voice;

const CARD: u32 = 0x1c1c1e;
const SUBTLE: u32 = 0x99999f;
const BLUE: u32 = 0x3469f6;

struct Group {
    owner: Owner,
    epoch: u64,
    report: Option<Report>,
    message: Option<&'static str>,
}

pub(super) struct State {
    generation: u64,
    groups: Vec<Group>,
    list: ListState,
    draft: Option<Draft>,
    error: Option<&'static str>,
    saving: Option<Owner>,
    zone: Zone,
}

impl Default for State {
    fn default() -> Self {
        Self {
            generation: 0,
            groups: vec![],
            list: ListState::new(0, ListAlignment::Top, px(260.)),
            draft: None,
            error: None,
            saving: None,
            zone: Zone::Utc,
        }
    }
}

impl State {
    pub(super) fn editing(&self) -> bool {
        self.draft.is_some()
    }
    pub(super) fn can_filter(&self) -> bool {
        self.draft.is_none() && self.saving.is_none()
    }
    pub(super) fn title(&self) -> &'static str {
        match &self.draft {
            Some(d) if d.original.is_some() => "Edit scheduled task",
            Some(_) => "New scheduled task",
            None => "Scheduled tasks",
        }
    }
    pub(super) fn offline(&mut self, owner: Owner) {
        if let Some(group) = self.groups.iter_mut().find(|g| g.owner == owner) {
            group.report = None;
            group.message = Some("Server disconnected");
            self.reindex();
        }
        if self.draft.as_ref().is_some_and(|d| d.owner == owner) || self.saving == Some(owner) {
            self.draft = None;
            self.saving = None;
            self.error = Some("Connection lost. Check the task before retrying.");
        }
    }
    fn reindex(&self) {
        let count = self
            .groups
            .iter()
            .map(|g| 1 + g.report.as_ref().map_or(1, |r| r.tasks.len().max(1)))
            .sum();
        let top = self.list.logical_scroll_top();
        self.list.reset_with_uniform_height(count, px(76.));
        self.list.scroll_to(top);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Picker {
    Server,
    Project,
    Model,
    Destination,
    Thread,
    Workspace,
}

struct Draft {
    owner: Owner,
    original: Option<Task>,
    title: Entity<TextInput>,
    prompt: Entity<TextInput>,
    dictation: Option<voice::Dictation>,
    dictation_error: Option<&'static str>,
    project: String,
    model: Value,
    destination: String,
    thread: Option<String>,
    workspace: Value,
    mode: String,
    date: Entity<TextInput>,
    time: Entity<TextInput>,
    minutes: Entity<TextInput>,
    days: Vec<u8>,
    enabled: bool,
    picker: Option<Picker>,
}

fn selection(model: &Model) -> Value {
    json!({"instanceId":model.instance_id,"model":model.slug})
}

fn server_name(env: &Environment) -> &str {
    env.info
        .as_ref()
        .and_then(|i| i.name.as_deref())
        .unwrap_or(&env.base)
}

impl Draft {
    fn new(env: &Environment, original: Option<Task>, zone: &Zone, cx: &mut Context<App>) -> Self {
        let task = original.as_ref();
        let schedule = task.map(|t| &t.schedule).unwrap_or(&Value::Null);
        let mode = schedule["type"].as_str().unwrap_or("fixed_time");
        let title =
            cx.new(|cx| TextInput::new("Task name", task.map_or("", |t| &t.title), cx).wrapping());
        let prompt = cx.new(|cx| {
            // ScheduledTaskPromptField uses min-h-24 and max-h-40 with a 14-point rem.
            TextInput::new(
                "What should the agent do each time?",
                task.map_or("", |t| &t.prompt),
                cx,
            )
            .multiline(px(84.), px(140.))
        });
        let mut input = |hint: &str, value: &str| cx.new(|cx| TextInput::new(hint, value, cx));
        let once = schedule["runAt"]
            .as_str()
            .and_then(parse_timestamp)
            .unwrap_or_else(|| now_ms() + 3600000);
        let local = zone.local_input_value(once);
        let (date, time) = local.split_once('T').unwrap();
        let thread = task.and_then(|t| t.thread_id.clone());
        let project = task
            .map(|t| t.project_id.clone())
            .or_else(|| env.projects.first().map(|p| p.id.clone()))
            .unwrap_or_default();
        let mut days = schedule["weekdays"]
            .as_array()
            .map(|values| {
                values
                    .iter()
                    .filter_map(|v| v.as_u64().filter(|d| *d < 7).map(|d| d as u8))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if days.is_empty() {
            days = if task.is_some() {
                (0..7).collect()
            } else {
                (1..=5).collect()
            };
        }
        Self {
            owner: env.id,
            title,
            prompt,
            dictation: None,
            dictation_error: None,
            project,
            model: task
                .map(|t| t.model_selection.clone())
                .or_else(|| env.models.first().map(selection))
                .unwrap_or_default(),
            destination: task.and_then(|t| t.thread_mode.clone()).unwrap_or_else(|| {
                if thread.is_some() {
                    "continue".into()
                } else {
                    "new_thread".into()
                }
            }),
            thread,
            workspace: task
                .map(|t| t.workspace_strategy.clone())
                .unwrap_or_else(|| json!({"type":"root"})),
            mode: mode.into(),
            date: input("YYYY-MM-DD", date),
            time: input(
                "HH:MM",
                if mode == "once" {
                    time
                } else {
                    schedule["timeOfDay"].as_str().unwrap_or("09:00")
                },
            ),
            minutes: input(
                "Minutes",
                &(schedule["everyMs"].as_f64().unwrap_or(900000.) / 60000.).to_string(),
            ),
            days,
            enabled: task.is_none_or(|t| t.enabled),
            picker: None,
            original,
        }
    }

    fn schedule(&self, zone: &Zone, cx: &Context<App>) -> Option<Value> {
        let time = self.time.read(cx).text();
        let time = time.trim();
        let previous = self.original.as_ref().map(|t| &t.schedule);
        Some(match self.mode.as_str() {
            "once" => {
                let saved = previous
                    .and_then(|s| s["runAt"].as_str())
                    .and_then(parse_timestamp);
                let local = format!("{}T{time}", self.date.read(cx).text().trim());
                if saved.is_some_and(|at| zone.local_input_value(at) == local) {
                    return previous.cloned();
                }
                json!({"type":"once","runAt":iso_from_ms(zone.parse_local(&local,saved)?)})
            }
            "fixed_time" => {
                if self.days.is_empty() {
                    return None;
                }
                let (h, m) = time.split_once(':')?;
                if h.len() > 2
                    || m.len() != 2
                    || !h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit())
                    || h.parse::<u8>().ok()? > 23
                    || m.parse::<u8>().ok()? > 59
                {
                    return None;
                }
                let mut schedule = json!({"type":"fixed_time","timeOfDay":time});
                if self.days.len() != 7 {
                    schedule["weekdays"] = json!(self.days);
                }
                schedule
            }
            "interval" => {
                let ms = (self
                    .minutes
                    .read(cx)
                    .text()
                    .trim()
                    .replace(',', ".")
                    .parse::<f64>()
                    .ok()?
                    * 60000.)
                    .round();
                if !(60000. ..=9007199254740991.).contains(&ms) {
                    return None;
                }
                json!({"type":"interval","everyMs":ms as i64})
            }
            "webhook" => {
                let mut value = json!({"type":"webhook"});
                if let Some(old) = previous.filter(|s| s["type"] == "webhook") {
                    for key in ["dedupe", "maxDeliveryAgeMinutes"] {
                        if let Some(field) = old.get(key) {
                            value[key] = field.clone();
                        }
                    }
                    if old["signature"].is_object() {
                        let sig = &old["signature"];
                        value["signature"] = json!({"header":sig["header"],"encoding":sig["encoding"],"prefix":sig["prefix"]});
                    }
                }
                value
            }
            _ => return None,
        })
    }

    fn payload(
        &self,
        env: &Environment,
        report: &Report,
        zone: &Zone,
        cx: &Context<App>,
    ) -> Result<Value, &'static str> {
        let old = self.original.as_ref();
        if let Some(task) = old
            && !report
                .tasks
                .iter()
                .any(|t| t.id == task.id && t.updated_at == task.updated_at)
        {
            return Err("This task changed. Open it again to edit.");
        }
        let title = self.title.read(cx).text();
        let prompt = self.prompt.read(cx).text();
        if title.trim().is_empty() || prompt.trim().is_empty() {
            return Err("Enter a name and prompt.");
        }
        if !env.projects.iter().any(|p| p.id == self.project) {
            return Err("Choose an available project.");
        }
        if self.model.is_null()
            || (old.is_none_or(|t| t.model_selection != self.model)
                && !env.models.iter().any(|m| selection(m) == self.model))
        {
            return Err("Choose an available model.");
        }
        let schedule = self
            .schedule(zone, cx)
            .ok_or("Check the date, time or interval.")?;
        let mut payload = json!({
            "title":title.trim(),"prompt":prompt.trim(),"enabled":self.enabled,"schedule":schedule,
            "projectId":self.project,"threadId":self.thread,"threadMode":self.destination,
            "modelSelection":self.model,"workspaceStrategy":self.workspace,
            "runtimeMode":old.map_or("approval-required",|t|&t.runtime_mode),
            "interactionMode":old.map_or("default",|t|&t.interaction_mode),
            "creationSource":old.map_or("mobile",|t|&t.creation_source)
        });
        if let Some(task) = old {
            payload["id"] = json!(task.id);
            payload["requireExisting"] = json!(true);
            if self.thread.is_none() && task.thread_id.is_some() {
                payload["unbindThread"] = json!(true);
            }
        }
        Ok(payload)
    }
}

fn column() -> Div {
    div().flex().flex_col().min_w_0()
}
fn card() -> Div {
    column()
        .flex_none()
        .bg(rgb(CARD))
        .rounded(px(21.))
        .p_3()
        .gap_1()
}
fn caption(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(14.))
        .line_height(px(19.))
        .text_color(rgb(SUBTLE))
        .child(text.into())
}
fn section(title: &'static str, body: Div) -> Div {
    column()
        .flex_none()
        .gap_2()
        .child(caption(title).px_2())
        .child(body)
}
fn control(id: impl Into<String>) -> gpui::Stateful<Div> {
    let id = id.into();
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .role(gpui::Role::Button)
        .min_h(px(44.))
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
}

fn summary(task: &Task, zone: &Zone) -> String {
    let schedule = &task.schedule;
    let time = match schedule["type"].as_str() {
        Some("interval") => format!(
            "Every {} min",
            schedule["everyMs"].as_f64().unwrap_or_default() / 60000.
        ),
        Some("fixed_time") => {
            let days = schedule["weekdays"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|d| {
                    ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
                        .get(d.as_u64()? as usize)
                        .copied()
                })
                .collect::<Vec<_>>();
            let days = if days.is_empty() {
                "Daily".into()
            } else {
                days.join(", ")
            };
            format!(
                "{days} at {}",
                schedule["timeOfDay"].as_str().unwrap_or_default()
            )
        }
        Some("webhook") => "On webhook".into(),
        Some("once") => schedule["runAt"]
            .as_str()
            .and_then(parse_timestamp)
            .map(|at| format!("Once, {}", format_date_time_medium(at, zone)))
            .unwrap_or_else(|| "Once".into()),
        _ => "Unknown schedule".into(),
    };
    if !task.enabled {
        return format!("{time} · Paused");
    }
    if task.last_run_status == "running" {
        return format!("{time} · Running");
    }
    match task.next_run_at.as_deref().and_then(parse_timestamp) {
        Some(at) => format!("{time} · Next run {}", format_upcoming(at, now_ms(), zone)),
        None => time,
    }
}

impl App {
    pub(super) fn open_scheduled(&mut self, cx: &mut Context<Self>) {
        let generation = self.scheduled.generation + 1;
        self.scheduled = State {
            generation,
            zone: iana_time_zone::get_timezone()
                .map(Zone::Local)
                .unwrap_or(Zone::Utc),
            ..State::default()
        };
        for i in 0..self.environments.len() {
            self.subscribe_scheduled(self.environments[i].id);
        }
        cx.notify();
    }
    pub(super) fn subscribe_scheduled(&mut self, owner: Owner) {
        if self
            .settings
            .owner
            .or(self.filter)
            .is_some_and(|id| id != owner)
        {
            return;
        }
        let Some(env) = self.environments.iter().find(|e| e.id == owner) else {
            return;
        };
        let epoch = env.access.epoch;
        let message = if env.status != Status::Connected {
            Some("Waiting for connection…")
        } else if !env.access.read {
            Some("This connection cannot read tasks.")
        } else if self
            .commands
            .try_send((
                owner,
                Command::Scheduled(Request::Watch {
                    epoch,
                    generation: self.scheduled.generation,
                }),
            ))
            .is_err()
        {
            Some("Unable to connect.")
        } else {
            None
        };
        let group = Group {
            owner,
            epoch,
            report: None,
            message,
        };
        let state = &mut self.scheduled;
        if let Some(old) = state.groups.iter_mut().find(|g| g.owner == owner) {
            *old = group;
        } else {
            state.groups.push(group);
        }
        state.reindex();
    }
    pub(super) fn scheduled_back(&mut self) -> bool {
        let state = &mut self.scheduled;
        if let Some(draft) = state.draft.as_mut() {
            if draft.picker.take().is_some() {
                return true;
            }
            state.draft = None;
            state.error = None;
            return true;
        }
        for group in state.groups.drain(..) {
            let _ = self
                .commands
                .try_send((group.owner, Command::Scheduled(Request::Close)));
        }
        false
    }

    pub(super) fn receive_scheduled(&mut self, owner: Owner, reply: Reply, cx: &mut Context<Self>) {
        let state = &mut self.scheduled;
        let Some(group) = state.groups.iter_mut().find(|g| g.owner == owner) else {
            return;
        };
        match reply {
            Reply::Report(generation, result) if generation == state.generation => {
                match result {
                    Ok(report) => {
                        group.report = Some(report);
                        group.message = None;
                    }
                    Err(message) => {
                        group.report = None;
                        group.message = Some(message);
                    }
                }
                state.reindex();
            }
            Reply::Saved(generation, result)
                if generation == state.generation && state.saving == Some(owner) =>
            {
                state.saving = None;
                state.error = result.err();
                if state.error.is_none() {
                    state.draft = None;
                }
            }
            _ => return,
        }
        cx.notify();
    }

    fn edit_task(&mut self, owner: Owner, task: Option<Task>, cx: &mut Context<Self>) {
        if self.scheduled.saving.is_some() {
            return;
        }
        if let Some(env) = self.environments.iter().find(|env| env.id == owner) {
            self.scheduled.draft = Some(Draft::new(env, task, &self.scheduled.zone, cx));
            self.scheduled.error = None;
            cx.notify();
        }
    }

    fn save_task(&mut self, cx: &mut Context<Self>) -> Result<(), &'static str> {
        let state = &mut self.scheduled;
        if state.saving.is_some() {
            return Ok(());
        }
        let Some(draft) = &state.draft else {
            return Ok(());
        };
        if draft.dictation.is_some() {
            return Err("Finish or cancel dictation before saving.");
        }
        let owner = draft.owner;
        let error = "This connection cannot edit tasks.";
        let group = state
            .groups
            .iter()
            .find(|g| g.owner == owner)
            .ok_or(error)?;
        let env = self
            .environments
            .iter()
            .find(|e| {
                e.id == owner
                    && e.status == Status::Connected
                    && e.access.epoch == group.epoch
                    && e.access.read
                    && e.access.operate
            })
            .ok_or(error)?;
        let payload = draft.payload(env, group.report.as_ref().ok_or(error)?, &state.zone, cx)?;
        let request = Request::Save {
            epoch: group.epoch,
            generation: state.generation,
            payload,
        };
        self.commands
            .try_send((owner, Command::Scheduled(request)))
            .map_err(|_| "Unable to contact this server.")?;
        state.saving = Some(owner);
        Ok(())
    }

    pub(super) fn scheduled_actions(&self, cx: &mut Context<Self>) -> Div {
        let mut right = div().size(px(44.));
        if self.scheduled.draft.is_none()
            && self.scheduled.saving.is_none()
            && let Some(owner) = self
                .scheduled
                .groups
                .iter()
                .filter(|g| g.report.is_some())
                .map(|g| g.owner)
                .find(|owner| {
                    self.environments.iter().any(|e| {
                        e.id == *owner && e.access.operate && e.status == Status::Connected
                    })
                })
        {
            right = right.child(
                control("new-scheduled")
                    .aria_label("New scheduled task")
                    .w_full()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(0x282829))
                    .text_size(px(24.))
                    .child("+")
                    .on_click(cx.listener(move |this, _, _, cx| this.edit_task(owner, None, cx))),
            );
        }
        right
    }

    pub(super) fn scheduled_screen(&mut self, cx: &mut Context<Self>) -> Div {
        let body = column()
            .flex_1()
            .min_h_0()
            .text_color(rgb(0xf7f7f8))
            .text_size(px(16.));
        if let Some(draft) = &self.scheduled.draft {
            return body.child(self.scheduled_editor(draft, cx));
        }
        if self.scheduled.groups.is_empty() {
            return body.child(caption("Connect an environment to see scheduled tasks.").p_4());
        }
        body.when_some(self.scheduled.error, |d, error| {
            d.child(caption(error).text_color(rgb(ERROR)).px_4())
        })
        .child(
            list(
                self.scheduled.list.clone(),
                cx.processor(|this, index, _, cx| this.task_item(index, cx).into_any_element()),
            )
            .flex_1()
            .min_h_0()
            .w_full()
            .pb(px(32.)),
        )
    }

    fn task_item(&self, mut index: usize, cx: &mut Context<Self>) -> Div {
        let outer = div().px(px(18.));
        for group in &self.scheduled.groups {
            let owner = group.owner;
            if index == 0 {
                let name = self
                    .environments
                    .iter()
                    .find(|env| env.id == owner)
                    .map_or("Disconnected", server_name);
                return outer.pt_4().pb_2().child(caption(name.to_owned()).px_2());
            }
            index -= 1;
            let tasks = group
                .report
                .as_ref()
                .map_or(&[][..], |r| r.tasks.as_slice());
            if tasks.is_empty() && index == 0 {
                let text = group.message.unwrap_or(if group.report.is_some() {
                    "No scheduled tasks yet."
                } else {
                    "Loading tasks…"
                });
                return outer.child(card().child(caption(text)));
            }
            if let Some(task) = tasks.get(index) {
                let id = task.id.clone();
                let trouble = task.blocked_by_policy.clone().or_else(|| {
                    if task.last_run_status == "failed" {
                        Some(format!(
                            "Last run failed. {}",
                            task.last_run_error.as_deref().unwrap_or_default()
                        ))
                    } else {
                        None
                    }
                });
                return outer.child(
                    control(format!("scheduled-{owner}-{id}"))
                        .bg(rgb(CARD))
                        .px_3()
                        .py_3()
                        .when(index == 0, |d| d.rounded_t(px(20.)))
                        .when(index + 1 == tasks.len(), |d| d.rounded_b(px(20.)))
                        .child(
                            column()
                                .flex_1()
                                .gap_1()
                                .child(div().child(task.title.clone()))
                                .child(caption(summary(task, &self.scheduled.zone)))
                                .when_some(trouble, |d, text| {
                                    d.child(caption(text).text_color(rgb(0xff5a52)))
                                }),
                        )
                        .child(div().flex_none().px_2().child("•••"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(task) = this
                                .scheduled
                                .groups
                                .iter()
                                .find(|g| g.owner == owner)
                                .and_then(|g| g.report.as_ref())
                                .and_then(|r| r.tasks.iter().find(|t| t.id == id))
                                .cloned()
                            {
                                this.edit_task(owner, Some(task), cx);
                            }
                        })),
                );
            }
            index -= tasks.len().max(1);
        }
        outer
    }
}

const MODES: [(&str, &str); 3] = [
    ("new_thread", "New thread each run"),
    ("continue", "One thread, same conversation"),
    ("fresh_session", "One thread, fresh session"),
];

fn change(
    f: impl Fn(&mut Draft) + 'static,
    cx: &Context<App>,
) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |app, _, window, cx| {
        if app.scheduled.saving.is_some() {
            return;
        }
        if let Some(draft) = app.scheduled.draft.as_mut()
            && draft.dictation.is_none()
        {
            window.dismiss_virtual_keyboard();
            window.blur(cx);
            f(draft);
            app.scheduled.error = None;
            cx.notify();
        }
    })
}

fn row(
    title: &'static str,
    value: &str,
    picker: Option<Picker>,
    cx: &Context<App>,
) -> gpui::Stateful<Div> {
    use crate::icons::Icon;

    control(format!("scheduled-field-{title}"))
        .py_1()
        .child(div().flex_none().child(title))
        .child(caption(value.to_owned()).flex_1().min_w_0().text_right())
        .when_some(picker, |d, p| {
            let icon = match p {
                Picker::Model | Picker::Thread => Icon::Next,
                Picker::Server | Picker::Project | Picker::Destination | Picker::Workspace => {
                    Icon::ChevronDown
                }
            };
            d.child(
                icon.render()
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(0x555559)),
            )
            .on_click(change(move |draft| draft.picker = Some(p), cx))
        })
}

impl App {
    fn scheduled_editor(&self, d: &Draft, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let body = column()
            .id("scheduled-editor")
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .flex_1()
            .min_h_0()
            .px(px(18.))
            .pt_4()
            .pb(px(36.))
            .gap_4();
        let Some(env) = self.environments.iter().find(|e| e.id == d.owner) else {
            return body.child(caption("Server disconnected"));
        };
        if let Some(picker) = d.picker {
            return body.child(self.task_options(d, env, picker, cx));
        }
        let data = self
            .scheduled
            .groups
            .iter()
            .find(|g| g.owner == d.owner)
            .and_then(|g| g.report.as_ref());
        let editable = env.status == Status::Connected
            && env.access.operate
            && env.access.read
            && data.is_some();
        let project = env
            .projects
            .iter()
            .find(|p| p.id == d.project)
            .map_or("Choose project", |p| p.title.as_str());
        let model = env
            .models
            .iter()
            .find(|m| m.instance_id == d.model["instanceId"] && m.slug == d.model["model"])
            .map_or_else(
                || d.model["model"].as_str().unwrap_or("Choose model"),
                |m| &m.label,
            );
        let destination = MODES
            .iter()
            .find(|(id, _)| *id == d.destination)
            .map_or("Unknown", |(_, label)| *label);
        let thread = d
            .thread
            .as_deref()
            .and_then(|id| env.rows.iter().find(|r| r.id == id))
            .map_or_else(
                || d.thread.as_deref().unwrap_or("Create on first run"),
                |r| &r.title,
            );
        let workspace = match d.workspace["type"].as_str() {
            Some("root") => "Project checkout",
            Some("worktree") => "New worktree",
            Some("existing_worktree") => "Existing worktree",
            _ => "Unknown",
        };
        let fields = card()
            .child(caption("Name"))
            .child(
                div()
                    .debug_selector(|| "edit-scheduled-name".into())
                    .child(d.title.clone()),
            )
            .child(caption("Prompt").pt_2())
            .child(self.prompt_field(d, editable, cx));
        let mut schedule = card().child(
            div()
                .rounded_full()
                .bg(rgb(0x0d0d0d))
                .flex()
                .p_0p5()
                .children(
                    [
                        ("fixed_time", "At a time"),
                        ("once", "Once"),
                        ("interval", "Interval"),
                        ("webhook", "On webhook"),
                    ]
                    .map(|(mode, title)| {
                        control(format!("scheduled-{mode}"))
                            .flex_1()
                            .min_w_0()
                            .rounded_full()
                            .justify_center()
                            .text_size(px(13.))
                            .when(mode == d.mode, |r| r.bg(rgb(0x565657)))
                            .child(
                                div()
                                    .min_w_0()
                                    .w_full()
                                    .text_center()
                                    .line_height(px(16.))
                                    .child(title),
                            )
                            .on_click(change(move |draft| draft.mode = mode.to_string(), cx))
                    }),
                ),
        );
        let field = |title: &'static str, input: &Entity<TextInput>| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().child(title))
                .child(div().w(px(160.)).child(input.clone()))
        };
        schedule = match d.mode.as_str() {
            "once" => schedule
                .child(field("Date", &d.date))
                .child(field("Time", &d.time))
                .child(caption("Local time on this device")),
            "fixed_time" => {
                schedule
                    .child(field("Time", &d.time))
                    .child(caption(
                        data.and_then(|r| r.time_zone.clone())
                            .unwrap_or_else(|| "Server time".into()),
                    ))
                    .child(div().flex().children(
                        ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate().map(
                            |(index, &name)| {
                                let day = index as u8;
                                control(format!("scheduled-day-{day}"))
                                    .flex_1()
                                    .justify_center()
                                    .text_color(rgb(if d.days.contains(&day) {
                                        0x5396ff
                                    } else {
                                        SUBTLE
                                    }))
                                    .child(name)
                                    .on_click(change(
                                        move |draft| {
                                            if draft.days.contains(&day) {
                                                draft.days.retain(|v| *v != day);
                                            } else {
                                                draft.days.push(day);
                                                draft.days.sort_unstable();
                                            }
                                        },
                                        cx,
                                    ))
                            },
                        ),
                    ))
            }
            "interval" => schedule.child(field("Minutes", &d.minutes)),
            "webhook" => schedule.child(
                caption("Runs when a webhook arrives. Manage the endpoint and filters on desktop.")
                    .py_2(),
            ),
            _ => schedule.child(caption("Choose a supported schedule.")),
        };
        schedule = schedule.child(
            control("scheduled-enabled")
                .justify_between()
                .child("Enabled")
                .child(
                    div()
                        .flex()
                        .w(px(54.))
                        .rounded_full()
                        .p(px(3.))
                        .bg(rgb(if d.enabled { BLUE } else { 0x555557 }))
                        .when(d.enabled, |r| r.justify_end())
                        .child(div().w(px(30.)).h(px(23.)).rounded_full().bg(rgb(0xffffff))),
                )
                .on_click(change(|draft| draft.enabled = !draft.enabled, cx)),
        );
        body.child(card().child(row(
            "Runs on",
            server_name(env),
            (d.original.is_none() && self.scheduled.groups.len() > 1).then_some(Picker::Server),
            cx,
        )))
        .child(section("Task", fields))
        .child(section(
            "Context",
            card()
                .child(row("Project", project, Some(Picker::Project), cx))
                .child(row(
                    "Model",
                    model,
                    d.thread.is_none().then_some(Picker::Model),
                    cx,
                )),
        ))
        .child(section(
            "Destination",
            card()
                .child(row(
                    "Runs go to",
                    destination,
                    Some(Picker::Destination),
                    cx,
                ))
                .when(d.destination != "new_thread", |c| {
                    c.child(row("Thread", thread, Some(Picker::Thread), cx))
                }),
        ))
        .when(d.destination != "new_thread", |b| {
            b.child(caption("Runs share a thread. Deleting it also deletes this task.").px_2())
        })
        .child(section(
            "Workspace",
            card().child(row(
                "Run in",
                workspace,
                d.thread.is_none().then_some(Picker::Workspace),
                cx,
            )),
        ))
        .child(section("Schedule", schedule))
        .when_some(self.scheduled.error, |b, error| {
            b.child(caption(error).text_color(rgb(ERROR)))
        })
        .map(|b| {
            if d.dictation.is_some() {
                b
            } else if editable {
                b.child(
                    control("save-scheduled")
                        .rounded_full()
                        .bg(rgb(BLUE))
                        .justify_center()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if self.scheduled.saving.is_some() {
                            "Saving…"
                        } else if d.original.is_some() {
                            "Save changes"
                        } else {
                            "Create task"
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.dismiss_virtual_keyboard();
                            window.blur(cx);
                            this.scheduled.error = this.save_task(cx).err();
                            cx.notify();
                        })),
                )
            } else {
                b.child(caption("Read only. This connection cannot save changes."))
            }
        })
    }

    fn task_options(
        &self,
        d: &Draft,
        env: &Environment,
        picker: Picker,
        cx: &Context<Self>,
    ) -> Div {
        let mut options = card();
        let option = |index: usize, label: String| {
            control(format!("task-option-{index}"))
                .py_1()
                .child(div().flex_1().min_w_0().child(label))
        };
        match picker {
            Picker::Server => {
                for (i, e) in self
                    .environments
                    .iter()
                    .filter(|e| {
                        e.access.operate
                            && self
                                .scheduled
                                .groups
                                .iter()
                                .any(|g| g.owner == e.id && g.report.is_some())
                    })
                    .enumerate()
                {
                    let id = e.id;
                    let project = e.projects.first().map(|p| p.id.clone()).unwrap_or_default();
                    let model = e.models.first().map(selection).unwrap_or_default();
                    options = options.child(option(i, e.base.clone()).on_click(change(
                        move |d| {
                            if d.owner != id {
                                d.owner = id;
                                d.project = project.clone();
                                d.model = model.clone();
                                d.thread = None;
                                d.workspace = json!({"type":"root"});
                            }
                            d.picker = None;
                        },
                        cx,
                    )));
                }
            }
            Picker::Project => {
                for (i, p) in env.projects.iter().enumerate() {
                    let id = p.id.clone();
                    options = options.child(option(i, p.title.clone()).on_click(change(
                        move |d| {
                            if d.project != id {
                                d.project = id.clone();
                                d.thread = None;
                                d.workspace = json!({"type":"root"});
                            }
                            d.picker = None;
                        },
                        cx,
                    )));
                }
            }
            Picker::Model => {
                for (i, m) in env.models.iter().enumerate() {
                    let model = selection(m);
                    options = options.child(option(i, m.label.clone()).on_click(change(
                        move |d| {
                            if model["model"] != d.model["model"]
                                || model["instanceId"] != d.model["instanceId"]
                            {
                                d.model = model.clone();
                            }
                            d.picker = None;
                        },
                        cx,
                    )));
                }
            }
            Picker::Destination => {
                for (i, (mode, label)) in MODES.into_iter().enumerate() {
                    options = options.child(option(i, label.to_string()).on_click(change(
                        move |d| {
                            d.destination = mode.into();
                            if mode == "new_thread" {
                                d.thread = None;
                            }
                            d.picker = None;
                        },
                        cx,
                    )));
                }
            }
            Picker::Thread => {
                options = options.child(option(0, "Create on first run".into()).on_click(change(
                    |d| {
                        d.thread = None;
                        d.picker = None;
                    },
                    cx,
                )));
                for (i, t) in env
                    .rows
                    .iter()
                    .filter(|r| r.project_id == d.project && r.writable)
                    .enumerate()
                {
                    let id = t.id.clone();
                    options = options.child(option(i + 1, t.title.clone()).on_click(change(
                        move |d| {
                            d.thread = Some(id.clone());
                            d.picker = None;
                        },
                        cx,
                    )));
                }
            }
            Picker::Workspace => {
                for (i, (title, workspace)) in [
                    ("Project checkout", json!({"type":"root"})),
                    (
                        "New worktree from HEAD",
                        json!({"type":"worktree","baseRef":"HEAD","startFromOrigin":false}),
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    options = options.child(option(i, title.to_string()).on_click(change(
                        move |d| {
                            d.workspace = workspace.clone();
                            d.picker = None;
                        },
                        cx,
                    )));
                }
            }
        }
        options.child(
            control("scheduled-cancel-option")
                .text_color(rgb(0x5396ff))
                .child("Cancel")
                .on_click(change(|d| d.picker = None, cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{draw, tap};
    use super::*;

    fn report() -> Report {
        serde_json::from_value(json!({
            "tasks":[{
                "id":"daily","projectId":"p","title":"Inspect build","prompt":"Summarize\nthe logs.",
                "threadId":"t","threadMode":"continue","schedule":{"type":"once","runAt":"2030-11-03T05:30:12.000Z"},
                "modelSelection":{"instanceId":"test","model":"small","options":[{"id":"level","value":"low"}]},
                "enabled":true,"lastRunStatus":"never","runtimeMode":"approval-required","interactionMode":"default",
                "creationSource":"web","workspaceStrategy":{"type":"root","branch":"main"},"updatedAt":"2026-11-01T00:00:00Z"
            }]
        })).unwrap()
    }

    #[gpui::test]
    fn scheduled_edit_preserves_selection_time_and_connection(cx: &mut gpui::TestAppContext) {
        let (commands, calls) = async_channel::unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(320.), px(1600.)));
            let mut app = App::new(commands, window, cx);
            for owner in [1, 2] {
                let mut env = Environment::new(owner, format!("https://server-{owner}.test"));
                env.status = Status::Connected;
                env.access = Access {
                    epoch: owner,
                    read: true,
                    operate: true,
                    ..Default::default()
                };
                env.projects.push(Project {
                    id: "p".into(),
                    title: "Application build and deployment tools for the mobile release team"
                        .into(),
                    root: "/fixture".into(),
                    favicon_path: None,
                    project_icon: None,
                    repository: None,
                    default_model: None,
                });
                app.environments.push(env);
            }
            app.settings.owner = Some(2);
            app.screen = Screen::SettingsPage(settings::Page::Scheduled);
            app.open_scheduled(cx);
            app
        });
        let Ok((
            2,
            Command::Scheduled(Request::Watch {
                generation,
                epoch: 2,
            }),
        )) = calls.try_recv()
        else {
            panic!("expected one subscription")
        };
        assert!(calls.is_empty());
        view.update(cx, |app, cx| {
            let mut tasks = report();
            let mut short = tasks.tasks[0].clone();
            short.id = "short".into();
            tasks.tasks[0].title =
                "Inspect the latest mobile build and summarize any failures for the team".into();
            tasks.tasks.push(short);
            app.receive_scheduled(2, Reply::Report(generation, Ok(tasks)), cx)
        });
        draw(cx);
        let long = cx.debug_bounds("scheduled-2-daily").unwrap();
        let short = cx.debug_bounds("scheduled-2-short").unwrap();
        assert!(
            long.size.height > short.size.height,
            "task title did not wrap"
        );
        assert!(long.bottom() <= short.top());
        tap(cx, "scheduled-2-daily");
        assert!(cx.debug_bounds("edit-scheduled-name").unwrap().size.height > px(44.));
        let project = cx.debug_bounds("scheduled-field-Project").unwrap();
        let model = cx.debug_bounds("scheduled-field-Model").unwrap();
        assert!(
            project.size.height > model.size.height,
            "project did not wrap"
        );
        assert!(project.bottom() <= model.top());
        let prompt = cx.debug_bounds("edit-scheduled-prompt").unwrap();
        assert_eq!(prompt.size.height, px(84.));
        let microphone = cx.debug_bounds("scheduled-dictate").unwrap();
        assert!(microphone.left() >= prompt.right());
        assert_eq!(microphone.bottom(), prompt.bottom());
        tap(cx, "scheduled-dictate");
        assert!(cx.debug_bounds("save-scheduled").is_none());
        tap(cx, "scheduled-field-Project");
        tap(cx, "scheduled-cancel-dictation");
        view.update(cx, |app, cx| {
            let draft = app.scheduled.draft.as_ref().unwrap();
            assert_eq!(draft.prompt.read(cx).text(), "Summarize\nthe logs.");
        });
        cx.simulate_click(
            gpui::point(prompt.left() + px(6.), prompt.top() + px(40.)),
            gpui::Modifiers::default(),
        );
        draw(cx);
        cx.simulate_input("🔍\nReview\n");
        draw(cx);
        let edited = cx.debug_bounds("edit-scheduled-prompt").unwrap();
        assert!(edited.size.height > prompt.size.height);
        cx.simulate_input("builds\ntests\nlints\ncoverage\nwarnings\nerrors\n");
        draw(cx);
        draw(cx);
        let edited = cx.debug_bounds("edit-scheduled-prompt").unwrap();
        assert_eq!(edited.size.height, px(140.));
        assert!(edited.bottom() <= cx.debug_bounds("scheduled-field-Project").unwrap().top());
        cx.simulate_click(
            gpui::point(edited.left() + px(6.), edited.bottom() - px(12.)),
            gpui::Modifiers::default(),
        );
        cx.simulate_input("in ");
        draw(cx);
        cx.simulate_event(gpui::ScrollEvent {
            position: edited.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(300.))),
            source: gpui::ScrollSource::Touch,
            ..Default::default()
        });
        draw(cx);
        cx.simulate_click(
            gpui::point(edited.left() + px(6.), edited.top() + px(12.)),
            gpui::Modifiers::default(),
        );
        cx.simulate_input("Please ");
        draw(cx);
        assert_eq!(
            cx.debug_bounds("scheduled-dictate").unwrap().bottom(),
            edited.bottom()
        );
        tap(cx, "scheduled-dictate");
        view.update(cx, |app, cx| assert!(app.save_task(cx).is_err()));
        assert!(calls.is_empty());
        tap(cx, "scheduled-finish-dictation");
        tap(cx, "scheduled-enabled");
        tap(cx, "save-scheduled");
        let Ok((
            2,
            Command::Scheduled(Request::Save {
                epoch: 2, payload, ..
            }),
        )) = calls.try_recv()
        else {
            panic!("expected task save")
        };
        assert_eq!(payload["id"], "daily");
        assert_eq!(payload["enabled"], false);
        assert_eq!(
            payload["prompt"],
            "Please review results Summarize\n🔍\nReview\nbuilds\ntests\nlints\ncoverage\nwarnings\nerrors\nin the logs."
        );
        assert_eq!(payload["requireExisting"], true);
        assert_eq!(payload["schedule"], report().tasks[0].schedule);
        assert_eq!(payload["modelSelection"], report().tasks[0].model_selection);
        assert_eq!(payload["workspaceStrategy"]["branch"], "main");
        view.update(cx, |app, cx| {
            app.receive_scheduled(1, Reply::Saved(generation, Ok(())), cx);
            app.receive_scheduled(2, Reply::Saved(generation + 1, Ok(())), cx);
            assert_eq!(app.scheduled.saving, Some(2));
            app.receive_scheduled(2, Reply::Saved(generation, Err("Denied")), cx);
            assert!(app.scheduled.draft.is_some());
            app.environments[1].access.operate = false;
            assert!(app.save_task(cx).is_err());
            app.environments[1].access.operate = true;
            app.receive_scheduled(
                2,
                Reply::Report(
                    generation,
                    Ok(Report {
                        tasks: vec![],
                        time_zone: None,
                    }),
                ),
                cx,
            );
            assert!(app.save_task(cx).is_err());
            assert!(app.scheduled_back());
            assert!(!app.scheduled_back());
        });
        assert!(matches!(
            calls.try_recv(),
            Ok((2, Command::Scheduled(Request::Close)))
        ));
        assert!(calls.is_empty());
    }
}
