//! The Add/Edit/import MCP server dialog (`McpServerDialog.tsx`). It owns the draft inputs and
//! validation only; the parent Tools panel performs the settings write and any sign-in.

use super::devices_panel::widgets::{
    Variant, button, dialog_of, field, icon_button, labeled, note, problem,
};
use super::tokens::Tokens;
use super::*;
use crate::localization::settings_text as tr;
use crate::settings_tools::mcp_server_form::{
    McpServerDraft, McpServerFormMode, McpServerFormProblem, McpServerKind, McpServerSave,
    McpVariableDraft,
};
use gpui::{AnyElement, Entity, EventEmitter, Subscription};
use gpui_component::Disableable as _;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
use std::collections::{HashMap, HashSet};

const DIALOG_WIDTH: f32 = 576.;

pub(crate) enum McpServerDialogEvent {
    Save(McpServerSave),
    Cancel,
}

impl EventEmitter<McpServerDialogEvent> for McpServerDialog {}

struct Inputs {
    name: Entity<InputState>,
    command: Entity<InputState>,
    args: Entity<TextareaState>,
    url: Entity<InputState>,
    client_id: Entity<InputState>,
    client_secret: Entity<InputState>,
    issuer: Entity<InputState>,
    token_endpoint: Entity<InputState>,
}

struct VariableInputs {
    name: Entity<InputState>,
    value: Entity<InputState>,
}

pub(crate) struct McpServerDialog {
    mode: McpServerFormMode,
    names: HashSet<String>,
    draft: McpServerDraft,
    inputs: Inputs,
    variables: HashMap<u64, VariableInputs>,
    submitted: bool,
    saving: bool,
    failure: Option<&'static str>,
    _subscriptions: Vec<Subscription>,
}

fn text_of(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().to_string()
}

fn textarea_of(input: &Entity<TextareaState>, cx: &App) -> String {
    input.read(cx).value().to_string()
}

fn input(
    value: String,
    placeholder: &'static str,
    masked: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value)
            .masked(masked)
    })
}

fn set_masked(input: &Entity<InputState>, masked: bool, window: &mut Window, cx: &mut App) {
    input.update(cx, |state, cx| state.set_masked(masked, window, cx));
}

impl McpServerDialog {
    pub(crate) fn new(
        mode: McpServerFormMode,
        names: impl IntoIterator<Item = impl Into<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let names: HashSet<String> = names.into_iter().map(Into::into).collect();
        let draft = mode.draft();
        let inputs = Inputs {
            name: input(draft.name.clone(), "linear", false, window, cx),
            command: input(draft.command.clone(), "npx", false, window, cx),
            args: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("One argument per line")
                    .default_value(draft.args.clone())
                    .auto_grow(3, 6)
            }),
            url: input(draft.url.clone(), "https://", false, window, cx),
            client_id: input(
                draft.oauth.client_id.clone(),
                "1234.apps.googleusercontent.com",
                false,
                window,
                cx,
            ),
            client_secret: input(
                draft.oauth.client_secret.clone(),
                if draft.oauth.secret_saved {
                    "Saved. Type to replace it."
                } else {
                    "Only if the client has one"
                },
                true,
                window,
                cx,
            ),
            issuer: input(draft.oauth.issuer.clone(), "https://", false, window, cx),
            token_endpoint: input(
                draft.oauth.token_endpoint.clone(),
                "https://",
                false,
                window,
                cx,
            ),
        };
        let mut subscriptions = Vec::new();
        for input in [
            &inputs.name,
            &inputs.command,
            &inputs.url,
            &inputs.client_id,
            &inputs.client_secret,
            &inputs.issuer,
            &inputs.token_endpoint,
        ] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.submit(cx),
                    _ => {}
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &inputs.args,
            window,
            |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        let mut variables = HashMap::new();
        let http = draft.kind == McpServerKind::Http;
        for variable in &draft.variables {
            let (inputs, subscriptions_for_variable) =
                Self::variable_inputs(variable, http, window, cx);
            variables.insert(variable.id, inputs);
            subscriptions.extend(subscriptions_for_variable);
        }
        let initial = match &mode {
            McpServerFormMode::Edit { .. } if http => &inputs.url,
            McpServerFormMode::Edit { .. } => &inputs.command,
            _ => &inputs.name,
        };
        let focus = initial.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        Self {
            mode,
            names,
            draft,
            inputs,
            variables,
            submitted: false,
            saving: false,
            failure: None,
            _subscriptions: subscriptions,
        }
    }

    fn variable_inputs(
        variable: &McpVariableDraft,
        http: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (VariableInputs, Vec<Subscription>) {
        let id = variable.id;
        let inputs = VariableInputs {
            name: input(
                variable.name.clone(),
                if http { "Authorization" } else { "API_KEY" },
                false,
                window,
                cx,
            ),
            value: input(
                variable.value.clone(),
                if variable.saved_as.is_some() {
                    "Saved. Type to replace it."
                } else {
                    "Value"
                },
                variable.sensitive,
                window,
                cx,
            ),
        };
        let subscriptions = vec![
            cx.subscribe_in(
                &inputs.name,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.submit(cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &inputs.value,
                window,
                move |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        let variable = this.draft.variables.iter().find(|item| item.id == id);
                        if let Some(variable) = variable {
                            let placeholder = if variable.saved_as.is_some()
                                && input.read(cx).value().is_empty()
                            {
                                "Saved. Type to replace it."
                            } else {
                                "Value"
                            };
                            input.update(cx, |state, cx| {
                                state.set_placeholder(placeholder, window, cx)
                            });
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.submit(cx),
                    _ => {}
                },
            ),
        ];
        (inputs, subscriptions)
    }

    fn current_draft(&self, cx: &App) -> McpServerDraft {
        let mut draft = self.draft.clone();
        draft.name = text_of(&self.inputs.name, cx);
        draft.command = text_of(&self.inputs.command, cx);
        draft.args = textarea_of(&self.inputs.args, cx);
        draft.url = text_of(&self.inputs.url, cx);
        draft.oauth.client_id = text_of(&self.inputs.client_id, cx);
        draft.oauth.client_secret = text_of(&self.inputs.client_secret, cx);
        draft.oauth.issuer = text_of(&self.inputs.issuer, cx);
        draft.oauth.token_endpoint = text_of(&self.inputs.token_endpoint, cx);
        draft.variables = self
            .draft
            .variables
            .iter()
            .map(|variable| {
                let mut current = variable.clone();
                if let Some(inputs) = self.variables.get(&variable.id) {
                    current.name = text_of(&inputs.name, cx);
                    current.value = text_of(&inputs.value, cx);
                }
                current
            })
            .collect();
        draft
    }

    pub(crate) fn submit(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.submitted = true;
        let draft = self.current_draft(cx);
        match McpServerSave::from_form(&self.mode, &draft, &self.names) {
            Ok(save) => cx.emit(McpServerDialogEvent::Save(save)),
            Err(_) => cx.notify(),
        }
    }

    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.saving {
            cx.emit(McpServerDialogEvent::Cancel);
        }
    }

    pub(super) fn set_save_state(
        &mut self,
        saving: bool,
        failure: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        self.saving = saving;
        self.failure = failure;
        cx.notify();
    }

    fn add_variable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let variable = McpVariableDraft::new();
        let (inputs, subscriptions) = Self::variable_inputs(
            &variable,
            self.draft.kind == McpServerKind::Http,
            window,
            cx,
        );
        let focus = inputs.name.read(cx).focus_handle(cx);
        self.variables.insert(variable.id, inputs);
        self.draft.variables.push(variable);
        self._subscriptions.extend(subscriptions);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn remove_variable(&mut self, id: u64, cx: &mut Context<Self>) {
        self.draft.variables.retain(|variable| variable.id != id);
        self.variables.remove(&id);
        cx.notify();
    }

    fn set_kind(&mut self, kind: McpServerKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.kind != kind {
            self.draft.kind = kind;
            let http = kind == McpServerKind::Http;
            for inputs in self.variables.values() {
                inputs.name.update(cx, |state, cx| {
                    state.set_placeholder(
                        if http { "Authorization" } else { "API_KEY" },
                        window,
                        cx,
                    )
                });
            }
            cx.notify();
        }
    }

    fn set_manual(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.draft.oauth.manual != manual {
            self.draft.oauth.manual = manual;
            cx.notify();
        }
    }

    fn set_sensitive(
        &mut self,
        id: u64,
        sensitive: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(variable) = self
            .draft
            .variables
            .iter_mut()
            .find(|variable| variable.id == id)
        {
            variable.sensitive = sensitive;
        }
        if let Some(inputs) = self.variables.get(&id) {
            set_masked(&inputs.value, sensitive, window, cx);
        }
        cx.notify();
    }

    fn field_problem(
        problem: Option<&McpServerFormProblem>,
        field: fn(&McpServerFormProblem) -> bool,
    ) -> Option<&'static str> {
        problem
            .filter(|problem| field(problem))
            .map(McpServerFormProblem::message)
    }

    fn input_field(
        id: String,
        title: &'static str,
        input: &Entity<InputState>,
        disabled: bool,
        message: Option<&'static str>,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let control = div()
            .id(id.clone())
            .debug_selector(move || id.clone())
            .child(field(input, disabled, window, cx))
            .into_any_element();
        labeled(
            title,
            v_flex()
                .gap(px(6.))
                .child(control)
                .children(message.map(|message| problem(message, cx))),
        )
        .into_any_element()
    }

    fn segment(
        id: &'static str,
        label: &'static str,
        selected: bool,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        button(
            id,
            if selected {
                Variant::Primary
            } else {
                Variant::Outline
            },
            true,
            cx,
        )
        .debug_selector(move || id.to_owned())
        .child(label)
        .on_click(move |_, window, cx| on_click(window, cx))
        .into_any_element()
    }

    fn variable_row(
        &self,
        variable: &McpVariableDraft,
        index: usize,
        problem: Option<&McpServerFormProblem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let Some(inputs) = self.variables.get(&variable.id) else {
            return div().into_any_element();
        };
        let value = text_of(&inputs.value, cx);
        let saved = variable.saved_as.is_some() && value.is_empty();
        let message = match problem {
            Some(McpServerFormProblem::Variable { id, .. }) if *id == variable.id => {
                problem.map(McpServerFormProblem::message)
            }
            _ => None,
        };
        let view = cx.entity();
        let id = variable.id;
        h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id(format!("mcp-server-variable-name-{index}"))
                    .debug_selector(|| format!("mcp-server-variable-name-{index}"))
                    .w(px(176.))
                    .max_w_full()
                    .child(field(&inputs.name, false, window, cx)),
            )
            .child(
                div()
                    .id(format!("mcp-server-variable-value-{index}"))
                    .debug_selector(|| format!("mcp-server-variable-value-{index}"))
                    .min_w(px(160.))
                    .flex_1()
                    .child(field(&inputs.value, false, window, cx)),
            )
            .child(
                Checkbox::new(format!("mcp-server-variable-secret-{index}"))
                    .checked(variable.sensitive)
                    .disabled(saved)
                    .label("Secret")
                    .debug_selector(|| format!("mcp-server-variable-secret-{index}"))
                    .on_click({
                        let view = view.clone();
                        move |checked, window, cx| {
                            view.update(cx, |this, cx| {
                                this.set_sensitive(id, *checked, window, cx)
                            });
                        }
                    }),
            )
            .child(
                icon_button(
                    format!("mcp-server-variable-remove-{index}"),
                    Variant::GhostDestructive,
                    true,
                    cx,
                )
                .debug_selector(|| format!("mcp-server-variable-remove-{index}"))
                .child(Icon::new(Icons::X).size(px(14.)))
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.remove_variable(id, cx));
                }),
            )
            .children(message.map(|message| {
                div()
                    .w_full()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(theme.destructive)
                    .child(message)
            }))
            .into_any_element()
    }

    fn variables_section(
        &self,
        http: bool,
        problem: Option<&McpServerFormProblem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, variable) in self.draft.variables.iter().enumerate() {
            rows.push(self.variable_row(variable, index, problem, window, cx));
        }
        let add = view.clone();
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(if http {
                                tr("Headers")
                            } else {
                                tr("Environment variables")
                            }),
                    )
                    .child(
                        button("mcp-server-add-variable", Variant::Outline, true, cx)
                            .debug_selector(|| "mcp-server-add-variable".to_owned())
                            .child(Icon::new(Icons::Plus).size(px(14.)))
                            .child(if http { tr("Add header") } else { tr("Add variable") })
                            .on_click(move |_, window, cx| {
                                add.update(cx, |this, cx| this.add_variable(window, cx));
                            }),
                    ),
            )
            .children(rows)
            .child(note(
                "Write ${NAME} to read a value from the environment's variables instead of saving it here.",
                cx,
            ))
            .into_any_element()
    }

    fn oauth_section(
        &self,
        problem: Option<&McpServerFormProblem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let (automatic, manual) = (view.clone(), view.clone());
        let registration = h_flex()
            .gap_1()
            .child(Self::segment(
                "mcp-server-oauth-automatic",
                "Automatic",
                !self.draft.oauth.manual,
                move |_, cx| automatic.update(cx, |this, cx| this.set_manual(false, cx)),
                cx,
            ))
            .child(Self::segment(
                "mcp-server-oauth-manual",
                "Manual",
                self.draft.oauth.manual,
                move |_, cx| manual.update(cx, |this, cx| this.set_manual(true, cx)),
                cx,
            ));
        let mut section = v_flex()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(tr("Client registration")))
                    .child(registration),
            )
            .child(note(
                if self.draft.oauth.manual {
                    "Use a client you registered with the server, for servers such as Google's that don't let T3 Code register one."
                } else {
                    "T3 Code registers a client itself when the server signs in with OAuth and allows it."
                },
                cx,
            ));
        if self.draft.oauth.manual {
            section = section
                .child(Self::input_field(
                    "mcp-server-client-id".to_owned(),
                    "Client ID",
                    &self.inputs.client_id,
                    false,
                    Self::field_problem(problem, |problem| {
                        matches!(problem, McpServerFormProblem::ClientId)
                    }),
                    window,
                    cx,
                ))
                .child(Self::input_field(
                    "mcp-server-client-secret".to_owned(),
                    "Client secret",
                    &self.inputs.client_secret,
                    false,
                    None,
                    window,
                    cx,
                ))
                .child(Self::input_field(
                    "mcp-server-issuer".to_owned(),
                    "Issuer, if not the server's own",
                    &self.inputs.issuer,
                    false,
                    Self::field_problem(problem, |problem| {
                        matches!(problem, McpServerFormProblem::Issuer)
                    }),
                    window,
                    cx,
                ))
                .child(Self::input_field(
                    "mcp-server-token-endpoint".to_owned(),
                    "Token endpoint, if not on the issuer's address",
                    &self.inputs.token_endpoint,
                    false,
                    Self::field_problem(problem, |problem| {
                        matches!(problem, McpServerFormProblem::TokenEndpoint)
                    }),
                    window,
                    cx,
                ));
        }
        section.into_any_element()
    }

    fn dialog_view(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let draft = self.current_draft(cx);
        let problem = self
            .submitted
            .then(|| draft.problem(&self.mode.other_names(&self.names)))
            .flatten();
        let problem = problem.as_ref();
        let editing = matches!(self.mode, McpServerFormMode::Edit { .. });
        let http = draft.kind == McpServerKind::Http;
        let mut body: Vec<AnyElement> = Vec::new();
        body.push(Self::input_field(
            "mcp-server-name".to_owned(),
            "Name",
            &self.inputs.name,
            editing,
            Self::field_problem(problem, |problem| {
                matches!(problem, McpServerFormProblem::Name(_))
            }),
            window,
            cx,
        ));
        if matches!(self.mode, McpServerFormMode::Add) {
            let (command, url) = (cx.entity(), cx.entity());
            body.push(
                labeled(
                    tr("How T3 Code reaches it"),
                    h_flex()
                        .gap_1()
                        .child(Self::segment(
                            "mcp-server-kind-command",
                            "Command",
                            !http,
                            move |window, cx| {
                                command.update(cx, |this, cx| {
                                    this.set_kind(McpServerKind::Stdio, window, cx)
                                })
                            },
                            cx,
                        ))
                        .child(Self::segment(
                            "mcp-server-kind-url",
                            "URL",
                            http,
                            move |window, cx| {
                                url.update(cx, |this, cx| {
                                    this.set_kind(McpServerKind::Http, window, cx)
                                })
                            },
                            cx,
                        )),
                )
                .into_any_element(),
            );
        }
        if http {
            body.push(Self::input_field(
                "mcp-server-url".to_owned(),
                "URL",
                &self.inputs.url,
                false,
                Self::field_problem(problem, |problem| {
                    matches!(problem, McpServerFormProblem::Url(_))
                }),
                window,
                cx,
            ));
        } else {
            body.push(Self::input_field(
                "mcp-server-command".to_owned(),
                "Command",
                &self.inputs.command,
                false,
                Self::field_problem(problem, |problem| {
                    matches!(problem, McpServerFormProblem::Command)
                }),
                window,
                cx,
            ));
            let args = div()
                .id("mcp-server-args")
                .debug_selector(|| "mcp-server-args".to_owned())
                .w_full()
                .rounded(px(8.))
                .border_1()
                .border_color(Tokens::of(cx).input)
                .bg(if Tokens::of(cx).dark {
                    Tokens::of(cx).input.opacity(0.32)
                } else {
                    Tokens::of(cx).background
                })
                .text_size(px(14.))
                .child(
                    Textarea::new(&self.inputs.args)
                        .appearance(false)
                        .bordered(false),
                );
            body.push(labeled(tr("Arguments, one per line"), args).into_any_element());
        }
        body.push(self.variables_section(http, problem, window, cx));
        if http {
            body.push(self.oauth_section(problem, window, cx));
        }
        if !self.mode.dropped().is_empty() {
            body.push(
                div()
                    .id("mcp-server-dropped")
                    .debug_selector(|| "mcp-server-dropped".to_owned())
                    .child(note(
                        format!(
                            "T3 Code doesn't keep these settings: {}.",
                            self.mode.dropped().join(", ")
                        ),
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        if let Some(failure) = self.failure {
            body.push(super::devices_panel::widgets::problem(failure, cx).into_any_element());
        }
        let (cancel, save, dismiss) = (cx.entity(), cx.entity(), cx.entity());
        let footer = vec![
            button("mcp-server-cancel", Variant::Outline, !self.saving, cx)
                .debug_selector(|| "mcp-server-cancel".to_owned())
                .child(tr("Cancel"))
                .on_click(move |_, _, cx| cancel.update(cx, |this, cx| this.cancel(cx)))
                .into_any_element(),
            button("mcp-server-save", Variant::Primary, !self.saving, cx)
                .debug_selector(|| "mcp-server-save".to_owned())
                .child(tr(if self.saving {
                    "Saving…"
                } else {
                    self.mode.submit_label()
                }))
                .on_click(move |_, _, cx| save.update(cx, |this, cx| this.submit(cx)))
                .into_any_element(),
        ];
        dialog_of(
            "mcp-server-dialog",
            DIALOG_WIDTH,
            self.mode.title(),
            self.mode.description(),
            body,
            footer,
            move |_, cx| dismiss.update(cx, |this, cx| this.cancel(cx)),
            cx,
        )
    }

    /// The dialog over the settings surface; the parent places this in its overlay layer.
    pub(crate) fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.dialog_view(window, cx)
    }
}

impl Render for McpServerDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.overlay(window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_tools::{
        AgentMcpServer, AgentMcpServerSource, McpOAuth, McpOAuthSecret, McpServerConfig,
        McpTransport, McpVariable,
    };
    use gpui::Modifiers;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone)]
    enum Seen {
        Save(McpServerSave),
        Cancel,
    }

    struct Host {
        dialog: Entity<McpServerDialog>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(900.)).h(px(700.)).child(self.dialog.clone())
        }
    }

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }

    fn set_text(cx: &mut gpui::VisualTestContext, input: &Entity<InputState>, value: &str) {
        cx.update(|window, cx| {
            input.update(cx, |state, cx| {
                state.set_value(value.to_owned(), window, cx)
            });
        });
        draw(cx);
    }

    fn open(
        cx: &mut gpui::TestAppContext,
        mode: McpServerFormMode,
        names: &[&str],
    ) -> (
        Entity<McpServerDialog>,
        Rc<RefCell<Vec<Seen>>>,
        gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let names: HashSet<String> = names.iter().map(|name| (*name).to_owned()).collect();
        let (host, mut cx) = cx.add_window_view(|window, cx| {
            let dialog = cx.new(|cx| McpServerDialog::new(mode, names.clone(), window, cx));
            Host { dialog }
        });
        let dialog = cx.update(|_, cx| host.read(cx).dialog.clone());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let captured = seen.clone();
        cx.update(|_, cx| {
            cx.subscribe(&dialog, move |_, event: &McpServerDialogEvent, _| {
                captured.borrow_mut().push(match event {
                    McpServerDialogEvent::Save(save) => Seen::Save(save.clone()),
                    McpServerDialogEvent::Cancel => Seen::Cancel,
                });
            })
            .detach();
        });
        draw(&mut cx);
        (dialog, seen, cx)
    }

    #[gpui::test]
    fn cancel_is_an_event_for_the_parent(cx: &mut gpui::TestAppContext) {
        let (_dialog, seen, ref mut cx) = open(cx, McpServerFormMode::Add, &[]);
        click(cx, "mcp-server-cancel");
        assert!(matches!(seen.borrow().as_slice(), [Seen::Cancel]));
    }

    #[gpui::test]
    fn add_url_server_emits_a_typed_save_with_headers(cx: &mut gpui::TestAppContext) {
        let (dialog, seen, ref mut cx) = open(cx, McpServerFormMode::Add, &[]);
        click(cx, "mcp-server-kind-url");
        let name = cx.update(|_, cx| dialog.read(cx).inputs.name.clone());
        set_text(cx, &name, "tracker");
        let url = cx.update(|_, cx| dialog.read(cx).inputs.url.clone());
        set_text(cx, &url, "https://tracker.example/mcp");

        click(cx, "mcp-server-add-variable");
        let (name, value) = cx.update(|_, cx| {
            let dialog = dialog.read(cx);
            let id = dialog.draft.variables[0].id;
            let inputs = &dialog.variables[&id];
            (inputs.name.clone(), inputs.value.clone())
        });
        set_text(cx, &name, "Authorization");
        set_text(cx, &value, "test-token");
        click(cx, "mcp-server-save");

        let seen = seen.borrow();
        let [Seen::Save(save)] = seen.as_slice() else {
            panic!("save event");
        };
        assert_eq!(save.name, "tracker");
        assert!(save.sign_in_after_save);
        assert_eq!(
            save.config.transport,
            McpTransport::Http {
                url: "https://tracker.example/mcp".to_owned(),
                headers: vec![McpVariable {
                    name: "Authorization".to_owned(),
                    value: "test-token".to_owned(),
                    sensitive: true,
                    value_redacted: false,
                    stored_as: None,
                }],
                oauth: None,
            }
        );
    }

    #[gpui::test]
    fn edit_save_preserves_redacted_values_without_signing_in(cx: &mut gpui::TestAppContext) {
        let config = McpServerConfig {
            enabled: false,
            transport: McpTransport::Http {
                url: "https://gmailmcp.googleapis.com/mcp/v1".to_owned(),
                headers: vec![McpVariable {
                    name: "Authorization".to_owned(),
                    value: String::new(),
                    sensitive: true,
                    value_redacted: true,
                    stored_as: None,
                }],
                oauth: Some(McpOAuth {
                    client_id: "client.apps.googleusercontent.com".to_owned(),
                    issuer: None,
                    token_endpoint: None,
                    client_secret: Some(McpOAuthSecret {
                        value: String::new(),
                        sensitive: true,
                        value_redacted: true,
                        stored_as: None,
                    }),
                }),
            },
        };
        let (_dialog, seen, ref mut cx) = open(
            cx,
            McpServerFormMode::Edit {
                name: "gmail".to_owned(),
                config: config.clone(),
            },
            &["gmail"],
        );
        click(cx, "mcp-server-save");

        let seen = seen.borrow();
        let [Seen::Save(save)] = seen.as_slice() else {
            panic!("save event");
        };
        assert_eq!(save.name, "gmail");
        assert_eq!(save.config, config);
        assert!(!save.sign_in_after_save);
    }

    #[gpui::test]
    fn import_shows_dropped_settings_and_saves_its_transport(cx: &mut gpui::TestAppContext) {
        let server = AgentMcpServer {
            name: "Linear".to_owned(),
            transport: Some(McpTransport::Http {
                url: "https://mcp.linear.app/mcp".to_owned(),
                headers: Vec::new(),
                oauth: None,
            }),
            unsupported: None,
            values_to_enter: Vec::new(),
            dropped: vec!["cwd".to_owned(), "timeout".to_owned()],
            sources: vec![AgentMcpServerSource {
                agent: "Claude".to_owned(),
                driver: "claudeAgent".to_owned(),
                file: "~/.claude.json".to_owned(),
                project: None,
                disabled: None,
            }],
            icon: None,
        };
        let mode = McpServerFormMode::import("linear", &server).expect("supported import");
        let (_dialog, seen, ref mut cx) = open(cx, mode, &[]);
        assert!(cx.debug_bounds("mcp-server-dropped").is_some());
        click(cx, "mcp-server-save");

        let seen = seen.borrow();
        let [Seen::Save(save)] = seen.as_slice() else {
            panic!("save event");
        };
        assert_eq!(save.name, "linear");
        assert!(save.sign_in_after_save);
        assert_eq!(save.config.transport, server.transport.expect("transport"));
    }
}
