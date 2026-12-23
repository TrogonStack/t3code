use super::*;
use crate::net::feed::{Answer, Ask};

const SIDE: f32 = 14.;

#[derive(Default)]
pub(super) struct State {
    /// Where each plan was last written to.
    paths: HashMap<String, String>,
    saving: HashSet<String>,
}

impl App {
    /// The folder on the server that the open thread works in.
    pub(in crate::app) fn workspace_folder(&self) -> Option<String> {
        let row = self.open_row()?;
        let (env, _) = self.media_scope()?;
        let project = || {
            let mut projects = env.projects.iter();
            let project = projects.find(|project| project.id == row.project_id)?;
            Some(project.root.clone()).filter(|root| !root.is_empty())
        };
        row.worktree.clone().or_else(project)
    }

    pub(super) fn plan_card(
        &mut self,
        item: &Item,
        row: &str,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let Some(plan) = &item.activity.plan else {
            return div();
        };
        let entry = Entry {
            id: item.id.clone(),
            kind: Kind::Assistant,
            text: plan.body.as_str().into(),
        };
        let math = self.settings.prefs.appearance.math;
        let blocks = self.markdown.blocks(&entry, math);
        let row = SharedString::from(row.to_owned());
        let inner = width - 2. * (SIDE + 1.);
        let body = transcript::message(&blocks, self, &row, false, inner, cx);
        let p = self.settings.prefs.appearance.palette();
        let copied = self.is_copied(&item.id);
        let copy = conversation::meta_button(
            format!("copy-{}", item.id),
            self.local(if copied { "Copied" } else { "Copy plan" }),
            crate::icons::feed(if copied { "checkmark" } else { "doc.on.doc" }, 13., p.text),
        )
        .size(px(30.))
        .rounded(px(9.))
        .active(|d| d.opacity(0.52))
        .on_click(cx.listener({
            let (id, activity) = (item.id.clone(), item.activity.clone());
            move |app, _, _, cx| {
                if let Some(plan) = &activity.plan {
                    app.copy_as(id.clone(), plan.text.clone(), cx);
                }
            }
        }));
        let title = plan.title.clone();
        let title = title.unwrap_or_else(|| self.local("Proposed plan"));
        let head = div().flex().items_center().gap(px(7.)).child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(16.))
                .line_height(px(23.))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(p.text))
                .child(title),
        );
        let saving = self.work.plans.saving.contains(&item.id);
        let writable = self
            .media_scope()
            .is_some_and(|(env, _)| env.access.files_write);
        let idle = !saving && writable && self.workspace_folder().is_some();
        let label = if saving {
            "Saving..."
        } else {
            "Save to workspace"
        };
        let item = item.clone();
        let save = self
            .text_button("save-plan", None, label, !idle)
            .when(idle, |d| {
                d.on_click(
                    cx.listener(move |app, _, window, cx| app.ask_plan_path(&item, window, cx)),
                )
            });
        div()
            .debug_selector(|| "plan-card".into())
            .p(px(SIDE))
            .rounded(px(20.))
            .border(px(1.))
            .border_color(rgb(p.line))
            .bg(rgb(p.card_alt))
            .flex()
            .flex_col()
            .gap(px(10.5))
            .child(head.child(copy))
            .child(body)
            .child(div().flex().child(save))
    }

    fn ask_plan_path(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.work.plans.paths.get(&item.id);
        let labels = [
            &self.local("Save plan to workspace"),
            &self.local(
                "Enter a path relative to the thread's workspace. A file already at that path is replaced.",
            ),
            &self.local("Cancel"),
            &self.local("Save"),
        ];
        let last = last.map_or("plan.md", String::as_str);
        let answer = ask_text::ask_text(window, labels.map(String::as_str), last);
        let lifetime = Rc::downgrade(&self.media.lifetime);
        let (item, window) = (item.clone(), window.window_handle());
        cx.spawn(async move |this, cx| {
            let Ok(path) = answer.recv().await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if lifetime.upgrade().is_some() {
                    app.save_plan(&item, path.trim(), window, cx);
                }
            });
        })
        .detach();
    }

    pub(in crate::app) fn save_plan(
        &mut self,
        item: &Item,
        path: &str,
        window: gpui::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        if path.is_empty() {
            return self.tell(window, "Enter a workspace path", "", cx);
        }
        let (Some(plan), Some(folder)) = (&item.activity.plan, self.workspace_folder()) else {
            return;
        };
        let ask = Ask::Save {
            folder,
            path: path.to_owned(),
            text: plan.text.clone(),
        };
        let (reply, answer) = async_channel::bounded(1);
        if self.work.plans.saving.contains(&item.id) || !self.ask_feed(ask, reply) {
            return;
        }
        let id = item.id.clone();
        self.work.plans.saving.insert(id.clone());
        self.work.plans.paths.insert(id.clone(), path.to_owned());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = answer.recv().await;
            let _ = this.update(cx, |app, cx| {
                app.work.plans.saving.remove(&id);
                cx.notify();
                match answer {
                    Ok(Answer::Done(file)) => {
                        let path = file["relativePath"].as_str().unwrap_or_default();
                        app.tell(window, "Plan saved to workspace", path, cx);
                    }
                    Ok(Answer::Failed(error)) => {
                        app.tell(window, "Could not save plan", &error, cx)
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }
}
