use super::*;
use crate::net::{
    feed::{Answer, Ask},
    subagents::Subagent,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const FOLDED_LINES: usize = 10;

struct Member {
    item: Item,
    agent: Option<Subagent>,
}

/// One stage of the workflow, or the agents that belong to none.
struct Phase {
    index: Option<i64>,
    title: Option<String>,
    members: Vec<Member>,
}

/// What the parent thread knows about the workflow that this thread runs.
#[derive(Default)]
struct Plan {
    name: Option<String>,
    description: Option<String>,
    phases: Vec<Phase>,
}

fn named(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn settled(stage: Stage) -> bool {
    !matches!(stage, Stage::Running | Stage::Idle)
}

impl Member {
    fn read(coordinator: &Value, agent: &Value) -> Option<Self> {
        let id = format!("{}:agent:{}", coordinator["id"].as_str()?, agent["index"]);
        let waits = matches!(agent["state"].as_str(), Some("queued" | "running"));
        let ended = settled(Stage::read(coordinator));
        let status = if waits && ended {
            &coordinator["status"]
        } else {
            &agent["state"]
        };
        let instance = &coordinator["providerInstanceId"];
        let selection = agent["model"].as_str().map(|model| {
            let effort = agent["effort"].as_str();
            let options = effort.map(|value| json!({"id": "effort", "value": value}));
            json!({"instanceId": instance, "model": model,
                "options": options.into_iter().collect::<Vec<_>>()})
        });
        let item = json!({
            "type": "subagent", "id": id, "title": agent["label"], "status": status,
            "result": agent["result"], "childThreadId": agent["childThreadId"],
            "driver": coordinator["driver"], "providerInstanceId": instance,
            "model": agent["model"], "modelSelection": selection,
        });
        let activity = Activity::read(&item)?;
        Some(Self {
            item: Item {
                id,
                running: activity.running(),
                activity: Arc::new(activity),
                created: None,
            },
            agent: Subagent::read(&item),
        })
    }
}

impl Plan {
    fn read(coordinator: &Value) -> Self {
        let workflow = &coordinator["workflow"];
        let mut agents: Vec<_> = workflow["agents"]
            .as_array()
            .into_iter()
            .flatten()
            .collect();
        agents.sort_by_key(|agent| agent["index"].as_i64());
        let mut phases = BTreeMap::<i64, Phase>::new();
        let mut rest = Vec::new();
        for agent in agents {
            let Some(member) = Member::read(coordinator, agent) else {
                continue;
            };
            let Some(index) = agent["phaseIndex"].as_i64() else {
                rest.push(member);
                continue;
            };
            let phase = phases.entry(index).or_insert_with(|| Phase {
                index: Some(index),
                title: None,
                members: Vec::new(),
            });
            phase.title = named(&agent["phaseTitle"]).or(phase.title.take());
            phase.members.push(member);
        }
        for declared in workflow["phases"].as_array().into_iter().flatten() {
            let phase = declared["index"].as_i64().and_then(|v| phases.get_mut(&v));
            if let Some((phase, title)) = phase.zip(named(&declared["title"])) {
                phase.title = Some(title);
            }
        }
        let mut phases: Vec<_> = phases.into_values().collect();
        if !rest.is_empty() {
            phases.push(Phase {
                index: None,
                title: None,
                members: rest,
            });
        }
        Self {
            name: named(&workflow["name"]),
            description: named(&coordinator["title"]),
            phases,
        }
    }
}

/// The workflow that opens the thread, as its parent thread follows it.
#[derive(Default)]
pub(super) struct State {
    followed: Option<(Owner, u64)>,
    reader: Option<gpui::Task<()>>,
    plan: Option<Plan>,
}

impl App {
    /// Whether this message is the script of the workflow that the thread runs.
    pub(in crate::app) fn opens_workflow(&self, entry: &Entry) -> bool {
        self.media.parent.is_some()
            && self.media.rows.get(&entry.id).is_some_and(|x| x.script)
            && self
                .work
                .source
                .iter()
                .flatten()
                .find(|entry| entry.kind == Kind::User)
                .is_some_and(|first| first.id == entry.id)
    }

    /// Reads the parent thread only while the open thread starts with a workflow script, so that
    /// no other thread causes that traffic.
    pub(super) fn follow_opening(&mut self, cx: &mut Context<Self>) {
        let first = self
            .work
            .source
            .iter()
            .flatten()
            .find(|entry| entry.kind == Kind::User);
        let wanted = first
            .filter(|entry| self.opens_workflow(entry))
            .and_then(|_| self.media_scope())
            .map(|(env, thread)| ((env.id, env.access.epoch), thread.to_owned()));
        let scope = wanted.as_ref().map(|(scope, _)| *scope);
        if scope == self.work.opening.followed {
            return;
        }
        self.work.opening.reader = None;
        self.work.opening.followed = scope;
        let Some(((_, child), parent)) = wanted.zip(self.media.parent.clone()) else {
            return;
        };
        let (reply, answers) = async_channel::unbounded();
        if !self.ask_feed(Ask::Workflow { parent, child }, reply) {
            return;
        }
        self.work.opening.reader = Some(cx.spawn(async move |this, cx| {
            while let Ok(Answer::Item(value)) = answers.recv().await {
                let told = this.update(cx, |app, cx| {
                    app.work.opening.plan = Some(Plan::read(&value));
                    if let Some(id) = app.opening_id() {
                        app.remeasure_row(&id);
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        }));
    }

    fn opening_id(&self) -> Option<String> {
        let mut entries = self.work.source.iter().flatten();
        let first = entries.find(|entry| entry.kind == Kind::User)?;
        Some(first.id.clone())
    }

    fn opening_agents(&self, plan: &Plan) -> Option<String> {
        let count = |stages: &[Stage]| {
            let members = plan.phases.iter().flat_map(|phase| &phase.members);
            members
                .filter(|member| stages.contains(&member.item.activity.stage))
                .count() as i64
        };
        let counts = [
            ("{count} working", count(&[Stage::Running, Stage::Idle])),
            ("{count} done", count(&[Stage::Done])),
            ("{count} failed", count(&[Stage::Failed])),
            ("{count} stopped", count(&[Stage::Stopped, Stage::Declined])),
        ];
        let total = counts.iter().map(|(_, count)| count).sum::<i64>();
        (total > 0).then(|| {
            std::iter::once(self.local_count("{count} agents", total))
                .chain(
                    counts
                        .into_iter()
                        .filter(|(_, count)| *count > 0)
                        .map(|(label, count)| {
                            self.local(label).replace("{count}", &count.to_string())
                        }),
                )
                .collect::<Vec<_>>()
                .join(" · ")
        })
    }

    fn opening_phase(
        &self,
        phase: &Phase,
        owner: Owner,
        p: appearance::Palette,
        cx: &Context<Self>,
    ) -> Div {
        let light = self.settings.prefs.appearance.is_light();
        let heading = phase.index.map(|index| {
            let title = phase.title.clone().unwrap_or_else(|| {
                self.local("Phase {number}")
                    .replace("{number}", &(index + 1).to_string())
            });
            let ended = |member: &&Member| settled(member.item.activity.stage);
            let done = phase.members.iter().filter(ended).count();
            div()
                .px(px(3.5))
                .pt(px(3.5))
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(crate::MEDIUM)
                .text_color(rgb(p.muted))
                .child(format!("{title} · {done}/{}", phase.members.len()))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(if heading.is_some() { 1. } else { 10.5 }))
            .children(heading)
            .children(
                phase.members.iter().map(|member| {
                    self.agent(&member.item, member.agent.as_ref(), owner, light, p, cx)
                }),
            )
    }

    pub(in crate::app) fn workflow_opening(&mut self, entry: &Entry, cx: &Context<Self>) -> Div {
        let source = self.work.code.entry(entry.id.clone()).or_default().clone();
        let this = &*self;
        let p = self.settings.prefs.appearance.palette();
        let light = self.settings.prefs.appearance.is_light();
        let empty = Plan::default();
        let plan = self.work.opening.plan.as_ref().unwrap_or(&empty);
        let title = plan
            .name
            .clone()
            .or_else(|| plan.description.clone())
            .unwrap_or_else(|| self.local("Workflow"));
        let description = plan.description.clone().filter(|text| *text != title);
        let small = || {
            div()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(rgb(p.muted))
        };
        let script = entry.text.trim_end();
        let folds = script.lines().count() > FOLDED_LINES;
        let key = format!("script:{}", entry.id);
        let open = self.work.is_open(&key);
        let shown = if folds && !open {
            script
                .lines()
                .take(FOLDED_LINES)
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            script.to_owned()
        };
        let row = entry.id.clone();
        let owner = self.media_scope().map(|(env, _)| env.id);
        div()
            .debug_selector(|| "workflow-opening".into())
            .mb(px(17.5))
            .flex()
            .flex_col()
            .gap(px(10.5))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(7.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.75))
                            .child(
                                small()
                                    .font_weight(crate::MEDIUM)
                                    .child(self.local("Workflow started")),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(LABEL.0))
                                    .line_height(px(LABEL.1))
                                    .font_weight(crate::MEDIUM)
                                    .text_color(rgb(p.text))
                                    .child(title),
                            )
                            .children(description.map(|text| {
                                div()
                                    .text_size(px(13.))
                                    .line_height(px(17.))
                                    .text_color(rgb(p.muted))
                                    .child(text)
                            })),
                    )
                    .children(self.opening_agents(plan).map(|text| {
                        small()
                            .flex_none()
                            .font_features(conversation::tabular())
                            .child(text)
                    })),
            )
            .children(owner.into_iter().flat_map(|owner| {
                plan.phases
                    .iter()
                    .map(move |phase| this.opening_phase(phase, owner, p, cx))
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(3.5))
                    .child(
                        div()
                            .w_full()
                            .px(px(10.5))
                            .py(px(8.75))
                            .rounded(px(7.))
                            .bg(rgb(p.subtle))
                            .font_family(self.settings.prefs.appearance.mono())
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(rgb(p.text))
                            .child(source.fence("javascript", shown, light, cx)),
                    )
                    .when(folds, |d| {
                        d.child(
                            div()
                                .id("script")
                                .debug_selector(|| "workflow-script".into())
                                .role(gpui::Role::Button)
                                .aria_expanded(open)
                                .py(px(3.5))
                                .text_size(px(13.))
                                .line_height(px(17.))
                                .font_weight(crate::MEDIUM)
                                .text_color(rgb(p.muted))
                                .active(|d| d.opacity(0.7))
                                .child(self.local(if open {
                                    "Show less"
                                } else {
                                    "Show full script"
                                }))
                                .on_click(
                                    cx.listener(move |app, _, _, cx| app.toggle(&key, &row, cx)),
                                ),
                        )
                    }),
            )
    }
}

#[cfg(test)]
#[test]
fn agents_join_their_phases_and_stop_with_the_workflow() {
    let plan = Plan::read(&json!({
        "id": "w", "status": "interrupted", "title": "Audit the docs", "driver": "claude",
        "providerInstanceId": "claude",
        "workflow": {"name": "audit", "phases": [{"index": 0, "title": "Find"},
            {"index": 7, "title": "Never reached"}],
            "agents": [
                {"index": 2, "label": "loose", "state": "completed"},
                {"index": 3, "label": "late", "state": "running", "phaseIndex": 1},
                {"index": 1, "label": "b", "state": "queued", "phaseIndex": 0},
                {"index": 0, "label": "a", "state": "failed", "phaseIndex": 0, "phaseTitle": "x"},
            ]},
    }));
    let phases: Vec<_> = plan
        .phases
        .iter()
        .map(|phase| {
            let members = phase.members.iter().map(|member| {
                let activity = &member.item.activity;
                (activity.label.as_str(), activity.stage)
            });
            (phase.title.as_deref(), members.collect::<Vec<_>>())
        })
        .collect();
    assert_eq!(
        phases,
        [
            (
                Some("Find"),
                vec![("a", Stage::Failed), ("b", Stage::Stopped)]
            ),
            (None, vec![("late", Stage::Stopped)]),
            (None, vec![("loose", Stage::Done)]),
        ]
    );
}
