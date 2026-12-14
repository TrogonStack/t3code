//! Scans and imports agent sessions on the selected environment. Closing discards local
//! state and leaves any request already sent to the server to settle.

use super::settings::tokens::Tokens;
use super::*;
use crate::connection::{Action, Call, new_project_id};
use crate::settings_welcome::{self as welcome, Candidate};
use crate::status::CallEvent;
use gpui::{FocusHandle, KeyBinding};
use std::collections::HashMap;

actions!(welcome, [CloseWelcome]);

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("escape", CloseWelcome, Some(CONTEXT))]
}

const CONTEXT: &str = "WelcomePage";
/// `sm:max-w-xl`.
const WIDTH: f32 = 576.;

/// What a token under the welcome range stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pending {
    Scan,
    Create { index: usize, project_id: String },
    Import { index: usize, project_id: String },
}

/// One candidate's import outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    Pending,
    InProgress,
    Done { imported: u64, skipped: u64 },
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Loading,
    Ready,
    Importing,
    Done,
    Error(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    Unavailable,
    NoRead,
    ReadOnly,
    ReadWrite,
}

impl Access {
    fn scan_error(self) -> Option<&'static str> {
        match self {
            Self::Unavailable => Some("This environment is not connected."),
            Self::NoRead => Some("This connection cannot scan agent sessions."),
            Self::ReadOnly | Self::ReadWrite => None,
        }
    }
}

pub struct WelcomeView {
    actions: ActionSender,
    environment: String,
    access: Access,
    label: String,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    open: bool,
    phase: Phase,
    candidates: Vec<Candidate>,
    selected: Vec<bool>,
    outcomes: Vec<Outcome>,
    pending: HashMap<u64, Pending>,
}

impl WelcomeView {
    pub fn new(actions: ActionSender, cx: &mut Context<Self>) -> Self {
        Self {
            actions,
            environment: String::new(),
            access: Access::Unavailable,
            label: String::new(),
            focus: cx.focus_handle(),
            previous_focus: None,
            open: false,
            phase: Phase::Loading,
            candidates: Vec::new(),
            selected: Vec::new(),
            outcomes: Vec::new(),
            pending: HashMap::new(),
        }
    }

    pub(super) fn open(
        &mut self,
        environment: &str,
        label: &str,
        access: Access,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open {
            return;
        }
        self.environment = environment.to_owned();
        self.access = access;
        self.label = label.to_owned();
        self.open = true;
        self.previous_focus = window.focused(cx);
        window.focus(&self.focus, cx);
        self.retry(cx);
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.reset_results();
        self.phase = Phase::Loading;
        if let Some(previous) = self.previous_focus.take() {
            window.focus(&previous, cx);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn target(&self) -> Option<&str> {
        (self.open && !self.environment.is_empty()).then_some(self.environment.as_str())
    }

    pub(super) fn invalidate_primary(&mut self, cx: &mut Context<Self>) {
        if self.target() == Some("primary") {
            self.environment.clear();
            self.access = Access::Unavailable;
            self.reset_results();
            self.phase = Phase::Error(
                "The attached environment changed. Reopen Welcome to continue.".to_owned(),
            );
            cx.notify();
        }
    }

    pub(super) fn set_access(&mut self, access: Access, cx: &mut Context<Self>) {
        if self.access == access {
            return;
        }
        self.access = access;
        if let Some(message) = access.scan_error() {
            self.reset_results();
            self.phase = Phase::Error(message.to_owned());
        } else if self.phase == Phase::Importing && access != Access::ReadWrite {
            self.pending.clear();
            self.phase =
                Phase::Error("This connection can no longer import agent sessions.".to_owned());
        }
        cx.notify();
    }

    /// The sender for the environment the calls go to.
    fn sender(&self) -> Option<ActionSender> {
        if self.environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(&self.environment)
        }
    }

    fn send(
        &mut self,
        call: Call,
        payload: serde_json::Value,
        pending: Pending,
        cx: &mut Context<Self>,
    ) {
        let token = welcome::next_token();
        let Some(sender) = self.sender() else {
            self.pending.clear();
            self.phase = Phase::Error(
                "This environment is not connected. Reconnect, then open Welcome again.".to_owned(),
            );
            cx.notify();
            return;
        };
        if sender
            .try_send(Action::Call {
                token,
                call,
                payload,
            })
            .is_err()
        {
            self.pending.clear();
            self.phase = Phase::Error(
                "This environment is not connected. Reconnect, then open Welcome again.".to_owned(),
            );
            cx.notify();
            return;
        }
        self.pending.insert(token, pending);
        cx.notify();
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        let Some(pending) = self.pending.remove(&token) else {
            return;
        };
        self.settle(pending, event, cx);
    }

    fn settle(&mut self, pending: Pending, event: CallEvent, cx: &mut Context<Self>) {
        let is_import = matches!(&pending, Pending::Import { .. });
        match pending {
            Pending::Scan => match event {
                CallEvent::Done(value) => match welcome::decode_scan(&value) {
                    Ok(candidates) => {
                        self.candidates = candidates;
                        self.selected = self
                            .candidates
                            .iter()
                            .map(|candidate| !candidate.already_imported)
                            .collect();
                        self.outcomes = vec![Outcome::Pending; self.candidates.len()];
                        self.phase = Phase::Ready;
                    }
                    Err(message) => self.phase = Phase::Error(message),
                },
                CallEvent::Failed(message) => self.phase = Phase::Error(message),
                CallEvent::Progress(_) => {}
            },
            Pending::Create { index, project_id } => match event {
                CallEvent::Done(_value) => {
                    self.candidates[index].project_id = Some(project_id.clone());
                    self.outcomes[index] = Outcome::InProgress;
                    let path = self.candidates[index].path.clone();
                    self.send(
                        Call::AgentSessionsImport,
                        welcome::import_payload(&project_id, &path),
                        Pending::Import { index, project_id },
                        cx,
                    );
                }
                CallEvent::Failed(message) => {
                    self.outcomes[index] = Outcome::Failed(message);
                    self.start_next(cx);
                }
                CallEvent::Progress(_) => {}
            },
            Pending::Import { index, .. } => match event {
                CallEvent::Done(value) => match welcome::decode_import(&value) {
                    Ok((imported, skipped)) => {
                        self.outcomes[index] = Outcome::Done { imported, skipped };
                    }
                    Err(message) => self.outcomes[index] = Outcome::Failed(message),
                },
                CallEvent::Failed(message) => {
                    self.outcomes[index] = Outcome::Failed(message);
                }
                CallEvent::Progress(_) => {
                    cx.notify();
                    return;
                }
            },
        }
        if is_import {
            self.start_next(cx);
        }
        cx.notify();
    }

    /// Kicks the first selected candidate whose import is still pending.
    fn start_next(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self
            .selected
            .iter()
            .enumerate()
            .find_map(|(index, &selected)| {
                (selected && self.outcomes[index] == Outcome::Pending).then_some(index)
            })
        else {
            self.finish(cx);
            return;
        };
        self.outcomes[index] = Outcome::InProgress;
        if let Some(project_id) = self.candidates[index].project_id.clone() {
            let path = self.candidates[index].path.clone();
            self.send(
                Call::AgentSessionsImport,
                welcome::import_payload(&project_id, &path),
                Pending::Import { index, project_id },
                cx,
            );
            return;
        }
        let project_id = new_project_id();
        let command_id = format!("onboarding:project:create:{project_id}");
        let title = self.candidates[index].title.clone();
        let path = self.candidates[index].path.clone();
        self.send(
            Call::ProjectsMutate,
            welcome::create_project_payload(&project_id, &command_id, &title, &path),
            Pending::Create { index, project_id },
            cx,
        );
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.phase = Phase::Done;
        cx.notify();
    }

    pub fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.phase != Phase::Ready {
            return;
        }
        if let Some(selected) = self.selected.get_mut(index) {
            *selected = !*selected;
            cx.notify();
        }
    }

    pub fn import(&mut self, cx: &mut Context<Self>) {
        if !self.can_import() {
            return;
        }
        self.outcomes = vec![Outcome::Pending; self.candidates.len()];
        self.phase = Phase::Importing;
        self.start_next(cx);
        cx.notify();
    }

    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.reset_results();
        if let Some(message) = self.access.scan_error() {
            self.phase = Phase::Error(message.to_owned());
            cx.notify();
            return;
        }
        self.phase = Phase::Loading;
        self.send(
            Call::AgentSessionsScan,
            welcome::scan_payload(),
            Pending::Scan,
            cx,
        );
    }

    fn reset_results(&mut self) {
        self.candidates = Vec::new();
        self.selected = Vec::new();
        self.outcomes = Vec::new();
        self.pending.clear();
    }

    fn total_imported(&self) -> u64 {
        self.outcomes
            .iter()
            .map(|outcome| match outcome {
                Outcome::Done { imported, .. } => *imported,
                _ => 0,
            })
            .sum()
    }

    fn total_skipped(&self) -> u64 {
        self.outcomes
            .iter()
            .map(|outcome| match outcome {
                Outcome::Done { skipped, .. } => *skipped,
                _ => 0,
            })
            .sum()
    }

    fn failure_count(&self) -> usize {
        self.outcomes
            .iter()
            .filter(|outcome| matches!(outcome, Outcome::Failed(_)))
            .count()
    }

    fn can_import(&self) -> bool {
        self.access == Access::ReadWrite
            && self.phase == Phase::Ready
            && self.selected.iter().any(|&selected| selected)
    }

    fn summary_text(&self) -> String {
        let failure_count = self.failure_count();
        let mut text = format!(
            "Imported {} threads, {} skipped",
            self.total_imported(),
            self.total_skipped(),
        );
        if failure_count > 0 {
            text.push_str(&format!(" ({failure_count} failed)"));
        }
        text
    }
}

fn outcome_text(outcome: &Outcome) -> Option<String> {
    match outcome {
        Outcome::Pending => None,
        Outcome::InProgress => Some("Importing...".to_owned()),
        Outcome::Done { imported, skipped } => {
            Some(format!("Imported {imported}, {skipped} skipped"))
        }
        Outcome::Failed(message) => Some(format!("Failed: {message}")),
    }
}

impl Render for WelcomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return gpui::Empty.into_any_element();
        }
        let t = Tokens::of(cx);
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 32.).min(WIDTH);

        let body: AnyElement = match self.phase.clone() {
            Phase::Loading => v_flex()
                .gap_2()
                .p(px(20.))
                .child(div().text_sm().child("Scanning for agent sessions..."))
                .child(
                    div()
                        .debug_selector(|| "welcome-loading".to_owned())
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child(self.label.clone()),
                )
                .into_any_element(),
            Phase::Error(message) => v_flex()
                .gap_3()
                .p(px(20.))
                .child(
                    div()
                        .text_sm()
                        .text_color(t.destructive)
                        .child(message.clone()),
                )
                .when(self.access.scan_error().is_none(), |body| {
                    body.child(
                        button_outline("welcome-retry", cx)
                            .debug_selector(|| "welcome-retry".to_owned())
                            .child("Retry")
                            .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                    )
                })
                .child(
                    button_outline("welcome-dismiss-error", cx)
                        .debug_selector(|| "welcome-dismiss-error".to_owned())
                        .child("Close")
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                )
                .into_any_element(),
            _ => {
                let mut rows: Vec<AnyElement> = Vec::new();
                for (index, candidate) in self.candidates.iter().enumerate() {
                    let selected = self.selected.get(index).copied().unwrap_or(false);
                    let outcome = self
                        .outcomes
                        .get(index)
                        .cloned()
                        .unwrap_or(Outcome::Pending);
                    let row_id = format!("welcome-candidate-{index}");
                    let row = div()
                        .id(row_id.clone())
                        .debug_selector(|| row_id.clone())
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if selected { t.ring } else { t.border })
                        .bg(if selected {
                            t.ring.opacity(0.12)
                        } else {
                            t.muted
                        })
                        .p(px(10.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle(index, cx)))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(14.))
                                        .h(px(14.))
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(t.ring)
                                        .bg(if selected {
                                            t.ring
                                        } else {
                                            gpui::transparent_black()
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .truncate()
                                        .child(candidate.title.clone()),
                                )
                                .child(div().text_xs().text_color(t.muted_foreground).child(
                                    if candidate.already_imported {
                                        "Already imported".to_owned()
                                    } else {
                                        format!("{} threads", candidate.thread_count)
                                    },
                                )),
                        );
                    let row = match outcome_text(&outcome) {
                        Some(text) => row.child(
                            div()
                                .font_family("monospace")
                                .text_xs()
                                .text_color(if matches!(outcome, Outcome::Failed(_)) {
                                    t.destructive
                                } else {
                                    t.muted_foreground
                                })
                                .child(text),
                        ),
                        None => row,
                    };
                    rows.push(row.into_any_element());
                }
                let mut column = v_flex().gap_3().p(px(20.));
                if self.phase == Phase::Done {
                    column = column.child(
                        div()
                            .debug_selector(|| "welcome-summary".to_owned())
                            .text_sm()
                            .child(self.summary_text()),
                    );
                }
                if rows.is_empty() {
                    column = column.child(
                        div()
                            .text_sm()
                            .text_color(t.muted_foreground)
                            .child("No agent sessions found on this machine."),
                    );
                } else {
                    column = column.children(rows);
                }
                column.into_any_element()
            }
        };

        let footer = h_flex()
            .items_center()
            .gap_2()
            .p(px(16.))
            .border_t_1()
            .border_color(t.border)
            .when(self.access == Access::ReadOnly, |footer| {
                footer.child(
                    div()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child("Read-only connection"),
                )
            })
            .child(
                div()
                    .flex_1()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(t.border)
                    .p(px(8.))
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(self.label.clone()),
            )
            .child(
                button_outline("welcome-close", cx)
                    .debug_selector(|| "welcome-close".to_owned())
                    .child("Close")
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
            .child(
                button_primary("welcome-import", self.can_import(), cx)
                    .debug_selector(|| "welcome-import".to_owned())
                    .child("Import")
                    .on_click(cx.listener(|this, _, _, cx| this.import(cx))),
            )
            .into_any_element();

        div()
            .absolute()
            .inset_0()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CloseWelcome, window, cx| this.close(window, cx)))
            .child(
                div()
                    .id("welcome-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(t.background.opacity(0.64))
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
            .child(
                div()
                    .absolute()
                    .left(px((f32::from(viewport.width) - width) / 2.))
                    .top(px(32.))
                    .w(px(width))
                    .max_h(px(480.))
                    .overflow_hidden()
                    .occlude()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(t.border)
                    .bg(t.background)
                    .shadow_lg()
                    .children([
                        h_flex()
                            .items_center()
                            .gap_2()
                            .p(px(16.))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Welcome"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child("Import and set up your agents"),
                            )
                            .into_any_element(),
                        body,
                        footer,
                    ]),
            )
            .into_any_element()
    }
}

fn button_outline(id: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = Tokens::of(cx);
    let (background, hover) = if t.dark {
        (t.input.opacity(0.32), t.input.opacity(0.64))
    } else {
        (t.popover, t.accent.opacity(0.5))
    };
    div()
        .id(id)
        .h(px(32.))
        .px(px(11.))
        .rounded(px(8.))
        .border_1()
        .border_color(t.input)
        .bg(background)
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.foreground)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
}

fn button_primary(id: &'static str, enabled: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = Tokens::of(cx);
    let primary = t.primary;
    div()
        .id(id)
        .h(px(32.))
        .px(px(11.))
        .rounded(px(8.))
        .bg(primary)
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(gpui::white())
        .cursor_pointer()
        .hover(|style| style.opacity(0.9))
        .when(!enabled, |style| style.opacity(0.5).cursor_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_channel::Receiver;
    use gpui::{Entity, VisualTestContext};
    use serde_json::json;

    struct Host(Entity<WelcomeView>);

    impl gpui::Render for Host {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            _cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div().relative().size_full().child(self.0.clone())
        }
    }

    fn harness(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<WelcomeView>,
        Receiver<Action>,
        &mut VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded::<Action>();
        let (host, cx) =
            cx.add_window_view(|_, cx| Host(cx.new(|cx| WelcomeView::new(actions.clone(), cx))));
        let view = cx.update(|_, cx| host.read(cx).0.clone());
        (view, calls, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        draw(cx);
    }

    fn expect_call(calls: &Receiver<Action>, call: Call) -> (u64, serde_json::Value) {
        match calls.try_recv().unwrap_or_else(|_| panic!("no {call:?}")) {
            Action::Call {
                token,
                call: actual,
                payload,
            } if actual == call => (token, payload),
            other => panic!("expected {call:?}, got {other:?}"),
        }
    }

    fn answer(
        view: &Entity<WelcomeView>,
        cx: &mut VisualTestContext,
        token: u64,
        value: serde_json::Value,
    ) {
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.on_call(token, CallEvent::Done(value), cx)
            });
        });
    }

    fn fail(view: &Entity<WelcomeView>, cx: &mut VisualTestContext, token: u64, message: &str) {
        cx.update(|_, cx| {
            view.update(cx, |welcome, cx| {
                welcome.on_call(token, CallEvent::Failed(message.to_owned()), cx)
            });
        });
    }

    fn open(view: &Entity<WelcomeView>, cx: &mut VisualTestContext, environment: &str) {
        cx.update(|window, cx| {
            view.update(cx, |welcome, cx| {
                welcome.open(environment, "Label", Access::ReadWrite, window, cx)
            });
        });
    }

    #[gpui::test]
    fn read_only_can_scan_but_cannot_import(cx: &mut gpui::TestAppContext) {
        let (view, calls, cx) = harness(cx);
        cx.update(|window, cx| {
            view.update(cx, |welcome, cx| {
                welcome.open("primary", "Label", Access::ReadOnly, window, cx)
            });
        });
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        answer(
            &view,
            cx,
            token,
            json!({
                "candidates": [{"path": "/work/repo", "projectId": "p-1", "threadCount": 3}]
            }),
        );
        click(cx, "welcome-import");
        assert!(calls.try_recv().is_err());
        assert_eq!(phase(&view, cx), Phase::Ready);
    }

    fn phase(view: &Entity<WelcomeView>, cx: &mut VisualTestContext) -> Phase {
        cx.update(|_, cx| view.read(cx).phase.clone())
    }

    fn selected(view: &Entity<WelcomeView>, cx: &mut VisualTestContext) -> Vec<bool> {
        cx.update(|_, cx| view.read(cx).selected.clone())
    }

    fn outcomes(view: &Entity<WelcomeView>, cx: &mut VisualTestContext) -> Vec<Outcome> {
        cx.update(|_, cx| view.read(cx).outcomes.clone())
    }

    fn summary(view: &Entity<WelcomeView>, cx: &mut VisualTestContext) -> String {
        cx.update(|_, cx| view.read(cx).summary_text())
    }

    #[gpui::test]
    fn open_sends_a_scan_and_ready_on_done(cx: &mut gpui::TestAppContext) {
        let (view, calls, cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, payload) = expect_call(&calls, Call::AgentSessionsScan);
        assert_eq!(payload, json!({}));
        draw(cx);
        assert!(cx.debug_bounds("welcome-loading").is_some());
        answer(
            &view,
            cx,
            token,
            json!({
                "candidates": [
                    {"path": "/work/repo", "title": "Repo", "projectId": "p-1", "threadCount": 3}
                ]
            }),
        );
        draw(cx);
        assert!(cx.debug_bounds("welcome-candidate-0").is_some());
        assert_eq!(phase(&view, cx), Phase::Ready);
    }

    #[gpui::test]
    fn import_with_a_project_id_sends_import_directly(cx: &mut gpui::TestAppContext) {
        let (view, calls, cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        answer(
            &view,
            cx,
            token,
            json!({
                "candidates": [
                    {"path": "/work/repo", "title": "Repo", "projectId": "p-1", "threadCount": 2}
                ]
            }),
        );
        draw(cx);
        click(cx, "welcome-import");
        let (token, payload) = expect_call(&calls, Call::AgentSessionsImport);
        assert_eq!(
            payload,
            json!({"projectId": "p-1", "expectedWorkspaceRoot": "/work/repo"})
        );
        answer(
            &view,
            cx,
            token,
            json!({"importedCount": 2, "skippedCount": 1}),
        );
        draw(cx);
        assert_eq!(phase(&view, cx), Phase::Done);
        assert_eq!(summary(&view, cx), "Imported 2 threads, 1 skipped");
        assert!(cx.debug_bounds("welcome-summary").is_some());
    }

    #[gpui::test]
    fn import_without_a_project_creates_first(cx: &mut gpui::TestAppContext) {
        let (view, calls, cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        answer(
            &view,
            cx,
            token,
            json!({
                "candidates": [
                    {"path": "/work/repo", "title": "Repo", "threadCount": 1}
                ]
            }),
        );
        draw(cx);
        click(cx, "welcome-import");
        let (token, payload) = expect_call(&calls, Call::ProjectsMutate);
        assert_eq!(payload["type"], "project.create");
        assert!(
            payload["commandId"]
                .as_str()
                .unwrap()
                .starts_with("onboarding:project:create:")
        );
        assert_eq!(payload["projectId"].as_str().map(|id| id.len()), Some(36));
        assert_eq!(payload["title"], "Repo");
        assert_eq!(payload["workspaceRoot"], "/work/repo");
        assert_eq!(payload["createWorkspaceRootIfMissing"], false);
        assert!(payload["defaultModelSelection"].is_null());
        let create_id = payload["projectId"].as_str().unwrap().to_owned();
        answer(&view, cx, token, json!({}));
        let (token, import_payload) = expect_call(&calls, Call::AgentSessionsImport);
        assert_eq!(import_payload["projectId"], create_id);
        assert_eq!(import_payload["expectedWorkspaceRoot"], "/work/repo");
        answer(
            &view,
            cx,
            token,
            json!({"importedCount": 1, "skippedCount": 0}),
        );
        draw(cx);
        assert_eq!(phase(&view, cx), Phase::Done);
        assert_eq!(summary(&view, cx), "Imported 1 threads, 0 skipped");
    }

    #[gpui::test]
    fn a_failed_create_continues_to_the_next_candidate(cx: &mut gpui::TestAppContext) {
        let (view, calls, cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        answer(
            &view,
            cx,
            token,
            json!({
                "candidates": [
                    {"path": "/work/one", "title": "One", "threadCount": 1},
                    {"path": "/work/two", "title": "Two", "threadCount": 2}
                ]
            }),
        );
        draw(cx);
        click(cx, "welcome-import");
        let (token, first) = expect_call(&calls, Call::ProjectsMutate);
        assert_eq!(first["workspaceRoot"], "/work/one");
        fail(&view, cx, token, "create failed");
        draw(cx);
        let (_token, second) = expect_call(&calls, Call::ProjectsMutate);
        assert_eq!(second["workspaceRoot"], "/work/two");
        let outcomes = outcomes(&view, cx);
        assert!(matches!(&outcomes[0], Outcome::Failed(message) if message == "create failed"));
        assert_eq!(outcomes[1], Outcome::InProgress);
    }

    #[gpui::test]
    fn scan_failure_shows_error_and_retry_resent_the_scan(cx: &mut gpui::TestAppContext) {
        let (view, calls, cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        fail(&view, cx, token, "scan down");
        draw(cx);
        assert!(matches!(phase(&view, cx), Phase::Error(_)));
        assert!(cx.debug_bounds("welcome-retry").is_some());
        click(cx, "welcome-retry");
        let (_token, payload) = expect_call(&calls, Call::AgentSessionsScan);
        assert_eq!(payload, json!({}));
    }

    #[gpui::test]
    fn already_imported_candidates_start_unselected(cx: &mut gpui::TestAppContext) {
        let (view, calls, cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        answer(
            &view,
            cx,
            token,
            json!({
                "candidates": [
                    {"path": "/work/new", "title": "New", "threadCount": 2},
                    {"path": "/work/old", "title": "Old", "threadCount": 1, "alreadyImported": true}
                ]
            }),
        );
        draw(cx);
        assert_eq!(selected(&view, cx), vec![true, false]);
        click(cx, "welcome-candidate-1");
        assert_eq!(selected(&view, cx), vec![true, true]);
        click(cx, "welcome-candidate-0");
        assert_eq!(selected(&view, cx), vec![false, true]);
    }

    #[gpui::test]
    fn late_replies_after_close_are_ignored(cx: &mut gpui::TestAppContext) {
        let (view, calls, cx) = harness(cx);
        open(&view, cx, "primary");
        let (token, _) = expect_call(&calls, Call::AgentSessionsScan);
        cx.update(|window, cx| {
            view.update(cx, |welcome, cx| welcome.close(window, cx));
        });
        draw(cx);
        assert!(!cx.update(|_, cx| view.read(cx).is_open()));
        answer(&view, cx, token, json!({"candidates": []}));
        draw(cx);
        assert!(!cx.update(|_, cx| view.read(cx).is_open()));
        assert_eq!(phase(&view, cx), Phase::Loading);
    }

    #[gpui::test]
    fn a_linked_environment_routes_calls_to_its_sender(cx: &mut gpui::TestAppContext) {
        let (linked, linked_calls) = async_channel::unbounded::<Action>();
        crate::environments::set_sender_for_test("linked-w", Some(linked));
        let (view, calls, cx) = harness(cx);
        open(&view, cx, "linked-w");
        match linked_calls.try_recv().unwrap() {
            Action::Call {
                call: Call::AgentSessionsScan,
                ..
            } => {}
            other => panic!("expected a scan on the linked channel, got {other:?}"),
        }
        assert!(calls.try_recv().is_err());
        crate::environments::set_sender_for_test("linked-w", None);
    }

    #[gpui::test]
    fn an_unconnected_environment_shows_error(cx: &mut gpui::TestAppContext) {
        crate::environments::set_sender_for_test("gone", None);
        let (view, calls, cx) = harness(cx);
        open(&view, cx, "gone");
        assert!(calls.try_recv().is_err());
        draw(cx);
        assert!(matches!(phase(&view, cx), Phase::Error(_)));
        assert!(cx.debug_bounds("welcome-retry").is_some());
    }
}
