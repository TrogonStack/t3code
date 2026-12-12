//! The Diagnostics subpage's Trace Diagnostics section.
//!
//! The web keeps this route environment-scoped. This panel reads the same
//! `server.getTraceDiagnostics` contract, preflights `diagnostics:read`, and
//! retains the last successful result while a refresh is in flight.

use super::components::{group, note_row, section, section_with_action};
use super::devices_panel::widgets::{Variant, icon_button, warning};
use super::scope_pickers::ScopeBar;
use super::tokens::Tokens;
use super::*;
use crate::connection::{Action, ActionSender, Call};
use crate::permissions::{PermissionState, ScopeRequirement};
use crate::settings_diagnostics::{self, TraceDiagnostics};
use crate::settings_labs::{Scope, resolve};
use crate::status::CallEvent;
use crate::ui::add_to_machine::Notice;
use gpui::{ClipboardItem, ElementId, Entity, EventEmitter, Subscription};
use serde_json::json;
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
struct Request {
    token: u64,
    environment: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    NoEnvironment,
    Disconnected,
    Checking,
    Denied,
    Allowed,
}

pub(super) struct DiagnosticsPanel {
    actions: ActionSender,
    scope: Entity<ScopeBar>,
    active: bool,
    environment: Option<String>,
    loaded_environment: Option<String>,
    request: Option<Request>,
    data: Option<TraceDiagnostics>,
    data_environment: Option<String>,
    error: Option<String>,
    expanded: HashSet<String>,
    _subscription: Subscription,
}

impl EventEmitter<Notice> for DiagnosticsPanel {}

impl DiagnosticsPanel {
    pub fn new(actions: ActionSender, scope: Entity<ScopeBar>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&scope, |this, _, cx| this.scope_changed(cx));
        Self {
            actions,
            scope,
            active: false,
            environment: None,
            loaded_environment: None,
            request: None,
            data: None,
            data_environment: None,
            error: None,
            expanded: HashSet::new(),
            _subscription: subscription,
        }
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.loaded_environment = None;
            self.sync(cx);
        } else {
            self.request = None;
            self.loaded_environment = None;
        }
        cx.notify();
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        let Some(request) = self.request.as_ref() else {
            return;
        };
        if request.token != token {
            return;
        }
        let request = self.request.take().expect("request checked above");
        if self.target_environment(cx).as_deref() != Some(request.environment.as_str())
            || self.access(cx) != Access::Allowed
        {
            self.sync(cx);
            cx.notify();
            return;
        }
        match event {
            CallEvent::Done(value) => match TraceDiagnostics::decode(&value) {
                Ok(data) => {
                    self.data = Some(data);
                    self.data_environment = Some(request.environment);
                    self.error = None;
                }
                Err(()) => {
                    self.error = Some("The diagnostics response could not be read.".to_owned());
                }
            },
            CallEvent::Failed(message) => {
                self.error = Some(if message.is_empty() {
                    "The environment request failed.".to_owned()
                } else {
                    message
                });
            }
            CallEvent::Progress(_) => {}
        }
        cx.notify();
    }

    fn scope_changed(&mut self, cx: &mut Context<Self>) {
        self.sync(cx);
        if self.active {
            cx.notify();
        }
    }

    fn sender(&self, environment: &str) -> Option<ActionSender> {
        if environment == "primary" {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn target_environment(&self, cx: &App) -> Option<String> {
        let data = self.scope.read(cx).data();
        let ids = match resolve(self.scope.read(cx).search(), data) {
            Scope::Unavailable(_) => Vec::new(),
            Scope::Environment(id) => return Some(id),
            Scope::Project(ids) => ids,
            Scope::All => data
                .environments
                .iter()
                .map(|environment| environment.id.clone())
                .collect(),
        };
        let connected: Vec<String> = ids
            .into_iter()
            .filter(|id| {
                data.environments
                    .iter()
                    .any(|environment| &environment.id == id && environment.connected)
            })
            .collect();
        connected
            .iter()
            .find(|id| id.as_str() == "primary")
            .cloned()
            .or_else(|| connected.first().cloned())
    }

    fn access(&self, cx: &App) -> Access {
        let Some(environment) = self.environment.as_deref() else {
            return Access::NoEnvironment;
        };
        let Some(environment) = self
            .scope
            .read(cx)
            .data()
            .environments
            .iter()
            .find(|candidate| candidate.id == environment)
        else {
            return Access::NoEnvironment;
        };
        if !environment.connected {
            return Access::Disconnected;
        }
        match &environment.permission {
            PermissionState::Unknown => Access::Checking,
            PermissionState::Known(grants) => {
                if grants.grants(ScopeRequirement::DiagnosticsRead) {
                    Access::Allowed
                } else {
                    Access::Denied
                }
            }
        }
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let target = self.target_environment(cx);
        if target != self.environment
            || (self.data_environment.is_some() && self.data_environment != target)
        {
            self.environment = target.clone();
            self.loaded_environment = None;
            self.request = None;
            self.data = None;
            self.data_environment = None;
            self.error = None;
            self.expanded.clear();
        }
        if self.access(cx) != Access::Allowed {
            self.request = None;
            self.loaded_environment = None;
            self.data = None;
            self.data_environment = None;
            self.error = None;
            self.expanded.clear();
            return;
        }
        if self.active
            && let Some(environment) = target
            && self.loaded_environment.as_deref() != Some(environment.as_str())
        {
            self.start_request(environment, cx);
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.request.is_some() || self.access(cx) != Access::Allowed {
            return;
        }
        self.loaded_environment = None;
        self.sync(cx);
    }

    fn start_request(&mut self, environment: String, cx: &mut Context<Self>) {
        self.loaded_environment = Some(environment.clone());
        self.error = None;
        let Some(sender) = self.sender(&environment) else {
            self.error = Some("This environment is not connected.".to_owned());
            cx.notify();
            return;
        };
        let token = settings_diagnostics::next_token();
        let action = Action::Call {
            token,
            call: Call::GetTraceDiagnostics,
            payload: json!({}),
        };
        if sender.try_send(action).is_ok() {
            self.request = Some(Request { token, environment });
        } else {
            self.error = Some("The diagnostics request could not be started.".to_owned());
        }
        cx.notify();
    }

    fn now_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_millis() as i64)
    }

    fn initial_loading(&self) -> bool {
        self.request.is_some() && self.data.is_none()
    }

    fn loading(&self) -> bool {
        self.request.is_some()
    }

    fn current_data(&self) -> Option<&TraceDiagnostics> {
        self.data
            .as_ref()
            .filter(|_| self.data_environment == self.environment)
    }

    fn header_action(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        let loading = self.loading();
        let checked = settings_diagnostics::checked_label(
            self.current_data().map(|data| data.read_at.as_str()),
            Self::now_ms(),
        );
        let refresh = icon_button(
            "diagnostics-refresh-trace",
            Variant::GhostMuted,
            !loading,
            cx,
        )
        .debug_selector(|| "diagnostics-refresh-trace".to_owned())
        .tooltip(tooltip("Refresh trace diagnostics"))
        .child(Icon::new(Icons::RefreshCw).size(px(14.)));
        let refresh = if loading {
            refresh
        } else {
            refresh.on_click(move |_, _, cx| {
                view.update(cx, |this, cx| this.refresh(cx));
            })
        };
        h_flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground.opacity(0.6))
                    .child(checked),
            )
            .child(refresh)
            .into_any_element()
    }

    fn stats(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let data = self.current_data();
        let count = |value: Option<u64>| {
            value
                .map(crate::diff::format_count)
                .unwrap_or_else(|| "...".to_owned())
        };
        let mut cells = Vec::new();
        let labels = [
            (
                "Spans",
                count(data.map(|data| data.record_count)),
                None,
                None,
            ),
            (
                "Failures",
                count(data.map(|data| data.failure_count)),
                data.filter(|data| data.failure_count > 0)
                    .map(|_| theme.destructive),
                None,
            ),
            (
                "Slow Spans",
                count(data.map(|data| data.slow_span_count)),
                data.filter(|data| data.slow_span_count > 0)
                    .map(|_| warning(&theme)),
                data.map(|data| {
                    format!(
                        "Spans with a duration of {} or longer.",
                        settings_diagnostics::format_duration(data.slow_span_threshold_ms as f64)
                    )
                }),
            ),
            (
                "Parse Errors",
                count(data.map(|data| data.parse_error_count)),
                data.filter(|data| data.parse_error_count > 0)
                    .map(|_| warning(&theme)),
                None,
            ),
        ];
        for (index, (label, value, tone, tip)) in labels.into_iter().enumerate() {
            let mut label_row = h_flex()
                .min_w_0()
                .items_center()
                .gap_1()
                .text_size(px(10.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground.opacity(0.7))
                .child(div().truncate().child(label));
            if let Some(tip) = tip {
                label_row = label_row.child(
                    div()
                        .id("diagnostics-slow-spans-tip")
                        .flex_shrink_0()
                        .child(Icon::new(Icons::Info).size(px(11.)))
                        .tooltip(tooltip(tip)),
                );
            }
            let value = div()
                .mt_1()
                .truncate()
                .font_family("monospace")
                .text_size(px(18.))
                .line_height(px(24.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tone.unwrap_or(theme.foreground))
                .child(value);
            let cell = div()
                .flex_1()
                .min_w_0()
                .px_4()
                .py_3()
                .when(index > 0, |cell| {
                    cell.border_l_1().border_color(theme.border.opacity(0.6))
                })
                .child(label_row)
                .child(value);
            cells.push(cell.into_any_element());
        }
        h_flex().w_full().children(cells).into_any_element()
    }

    fn error_element(&self, cx: &App) -> Option<AnyElement> {
        let theme = Tokens::of(cx);
        let mut rows = Vec::new();
        if let Some(error) = &self.error {
            rows.push(error_row(error.clone(), theme.destructive));
        }
        if let Some(error) = self.current_data().and_then(|data| data.error.as_ref()) {
            let partial = self
                .current_data()
                .and_then(|data| data.partial_failure)
                .unwrap_or(false);
            let message = if partial {
                format!(
                    "Some trace files could not be read, so diagnostics may be incomplete. {}",
                    error.message
                )
            } else {
                error.message.clone()
            };
            rows.push(error_row(
                message,
                if partial {
                    warning(&theme)
                } else {
                    theme.destructive
                },
            ));
        }
        if rows.is_empty() {
            return None;
        }
        Some(
            v_flex()
                .w_full()
                .gap_2()
                .border_t_1()
                .border_color(theme.border.opacity(0.6))
                .px_4()
                .py_3()
                .children(rows)
                .into_any_element(),
        )
    }

    fn trace_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let stats = self.stats(cx);
        let mut content = vec![stats];
        if let Some(error) = self.error_element(cx) {
            content.push(error);
        }
        section_with_action(
            "Trace Diagnostics",
            Some(self.header_action(cx)),
            group(content, cx),
        )
        .into_any_element()
    }

    fn expandable_text(
        &mut self,
        key: String,
        text: &str,
        expand_label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let can_expand = text.chars().count() > 180 || text.contains('\n');
        let expanded = self.expanded.contains(&key);
        let mut rendered = div()
            .min_w_0()
            .text_xs()
            .line_height(px(18.))
            .text_color(theme.muted_foreground)
            .child(text.to_owned());
        if can_expand && !expanded {
            rendered = rendered.line_clamp(2);
        }
        if !can_expand {
            return rendered.into_any_element();
        }
        let toggle_key = key.clone();
        let selector = key.clone();
        let toggle = div()
            .id(ElementId::from(key))
            .debug_selector(move || selector.clone())
            .mt_1()
            .cursor_pointer()
            .text_xs()
            .text_color(theme.muted_foreground)
            .hover(|style| style.text_color(theme.foreground))
            .child(if expanded { "Show less" } else { expand_label })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_expanded(&toggle_key);
                cx.notify();
            }));
        v_flex()
            .min_w_0()
            .child(rendered)
            .child(toggle)
            .into_any_element()
    }

    fn toggle_expanded(&mut self, key: &str) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.to_owned());
        }
    }

    fn trace_cell(
        &self,
        trace_id: &str,
        kind: &'static str,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let trace = trace_id.to_owned();
        let environment = self.environment.clone();
        let id = format!("diagnostics-copy-{kind}-trace-{index}");
        let short = settings_diagnostics::shorten_trace_id(trace_id);
        let copy = icon_button(id.clone(), Variant::GhostMuted, true, cx)
            .size(px(20.))
            .debug_selector(move || id.clone())
            .tooltip(tooltip("Copy full trace ID"))
            .child(Icon::new(Icons::Copy).size(px(12.)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.access(cx) != Access::Allowed || this.target_environment(cx) != environment
                {
                    return;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(trace.clone()));
                cx.emit(Notice {
                    title: "Copied trace ID".to_owned(),
                    description: None,
                    error: false,
                });
            }));
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id(format!("diagnostics-{kind}-trace-id-{index}"))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family("monospace")
                    .text_size(px(10.))
                    .text_color(theme.muted_foreground)
                    .child(short)
                    .tooltip(tooltip(trace_id.to_owned())),
            )
            .child(copy)
            .into_any_element()
    }

    fn latest_failures(
        &mut self,
        data: Option<&TraceDiagnostics>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = data
            .map(|data| {
                data.latest_failures
                    .iter()
                    .map(|failure| {
                        let key = format!("latest:{}:{}", failure.trace_id, failure.span_id);
                        let cause =
                            self.expandable_text(key, &failure.cause, "Show full error", cx);
                        table_row(
                            &[220., 300., 100., 100.],
                            vec![
                                table_cell(220., name_cell(&failure.name, cx), cx),
                                table_cell(300., cause, cx),
                                table_cell(
                                    100.,
                                    mono_cell(settings_diagnostics::format_duration(
                                        failure.duration_ms,
                                    )),
                                    cx,
                                ),
                                table_cell(
                                    100.,
                                    muted_mono_cell(relative_time(&failure.ended_at), cx),
                                    cx,
                                ),
                            ],
                            cx,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        table_section(
            "Latest Failures",
            "diagnostics-latest-failures",
            &["Span", "Cause", "Duration", "Ended"],
            &[220., 300., 100., 100.],
            rows,
            empty_label(
                self.initial_loading(),
                "Loading failures...",
                "No failed spans found.",
            ),
            cx,
        )
    }

    fn common_failures(
        &mut self,
        data: Option<&TraceDiagnostics>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = data
            .map(|data| {
                data.common_failures
                    .iter()
                    .map(|failure| {
                        let key = format!(
                            "common:{}:{}:{}",
                            failure.name, failure.trace_id, failure.span_id
                        );
                        let cause =
                            self.expandable_text(key, &failure.cause, "Show full error", cx);
                        table_row(
                            &[220., 70., 340., 130.],
                            vec![
                                table_cell(220., name_cell(&failure.name, cx), cx),
                                table_cell(
                                    70.,
                                    mono_cell(crate::diff::format_count(failure.count)),
                                    cx,
                                ),
                                table_cell(340., cause, cx),
                                table_cell(
                                    130.,
                                    muted_mono_cell(relative_time(&failure.last_seen_at), cx),
                                    cx,
                                ),
                            ],
                            cx,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        table_section(
            "Most Common Failures",
            "diagnostics-common-failures",
            &["Span", "Count", "Cause", "Last Seen"],
            &[220., 70., 340., 130.],
            rows,
            empty_label(
                self.initial_loading(),
                "Loading failure groups...",
                "No repeated failures found.",
            ),
            cx,
        )
    }

    fn slowest_spans(&self, data: Option<&TraceDiagnostics>, cx: &mut Context<Self>) -> AnyElement {
        let rows = data
            .map(|data| {
                data.slowest_spans
                    .iter()
                    .enumerate()
                    .map(|(index, span)| {
                        table_row(
                            &[360., 120., 140., 280.],
                            vec![
                                table_cell(360., name_cell(&span.name, cx), cx),
                                table_cell(
                                    120.,
                                    mono_cell(settings_diagnostics::format_duration(
                                        span.duration_ms,
                                    )),
                                    cx,
                                ),
                                table_cell(
                                    140.,
                                    muted_mono_cell(relative_time(&span.ended_at), cx),
                                    cx,
                                ),
                                table_cell(
                                    280.,
                                    self.trace_cell(&span.trace_id, "slowest", index, cx),
                                    cx,
                                ),
                            ],
                            cx,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        table_section(
            "Slowest Spans",
            "diagnostics-slowest-spans",
            &["Span", "Duration", "Ended", "Trace"],
            &[360., 120., 140., 280.],
            rows,
            empty_label(
                self.initial_loading(),
                "Loading slow spans...",
                "No spans found.",
            ),
            cx,
        )
    }

    fn span_logs(&mut self, data: Option<&TraceDiagnostics>, cx: &mut Context<Self>) -> AnyElement {
        let rows = data
            .map(|data| {
                data.latest_warning_and_error_logs
                    .iter()
                    .enumerate()
                    .map(|(index, event)| {
                        let key = format!(
                            "log:{}:{}:{}:{index}",
                            event.trace_id, event.span_id, event.seen_at
                        );
                        let message =
                            self.expandable_text(key, &event.message, "Show full message", cx);
                        table_row(
                            &[130., 90., 200., 280., 220.],
                            vec![
                                table_cell(
                                    130.,
                                    muted_mono_cell(relative_time(&event.seen_at), cx),
                                    cx,
                                ),
                                table_cell(90., level_cell(&event.level, cx), cx),
                                table_cell(200., name_cell(&event.span_name, cx), cx),
                                table_cell(280., message, cx),
                                table_cell(
                                    220.,
                                    self.trace_cell(&event.trace_id, "log", index, cx),
                                    cx,
                                ),
                            ],
                            cx,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        table_section(
            "Span Logs",
            "diagnostics-span-logs",
            &["Time", "Level", "Span", "Message", "Trace"],
            &[130., 90., 200., 280., 220.],
            rows,
            empty_label(
                self.initial_loading(),
                "Loading recent logs...",
                "No warnings or errors found.",
            ),
            cx,
        )
    }

    fn top_spans(&self, data: Option<&TraceDiagnostics>, cx: &mut Context<Self>) -> AnyElement {
        let rows = data
            .map(|data| {
                data.top_spans_by_count
                    .iter()
                    .map(|span| {
                        table_row(
                            &[365., 99., 99., 99., 98.],
                            vec![
                                table_cell(365., name_cell(&span.name, cx), cx),
                                table_cell(
                                    99.,
                                    mono_cell(crate::diff::format_count(span.count)),
                                    cx,
                                ),
                                table_cell(
                                    99.,
                                    mono_cell(crate::diff::format_count(span.failure_count)),
                                    cx,
                                ),
                                table_cell(
                                    99.,
                                    mono_cell(settings_diagnostics::format_duration(
                                        span.average_duration_ms,
                                    )),
                                    cx,
                                ),
                                table_cell(
                                    98.,
                                    mono_cell(settings_diagnostics::format_duration(
                                        span.max_duration_ms,
                                    )),
                                    cx,
                                ),
                            ],
                            cx,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        table_section(
            "Top Span Names",
            "diagnostics-top-spans",
            &["Span", "Count", "Failures", "Average", "Max"],
            &[365., 99., 99., 99., 98.],
            rows,
            empty_label(
                self.initial_loading(),
                "Loading span names...",
                "No spans found.",
            ),
            cx,
        )
    }

    fn trace_sections(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let data = self.current_data().cloned();
        let data = data.as_ref();
        vec![
            self.trace_section(cx),
            self.latest_failures(data, cx),
            self.common_failures(data, cx),
            self.slowest_spans(data, cx),
            self.span_logs(data, cx),
            self.top_spans(data, cx),
        ]
    }
}

impl Render for DiagnosticsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let access = self.access(cx);
        if access != Access::Allowed {
            let message = match access {
                Access::NoEnvironment => "Connect an environment to see diagnostics.",
                Access::Disconnected => "This environment is not connected.",
                Access::Checking => "Checking diagnostics access…",
                Access::Denied => "This connection does not have access to diagnostics and usage.",
                Access::Allowed => unreachable!(),
            };
            return v_flex()
                .w_full()
                .child(note_row(message, false, cx))
                .into_any_element();
        }
        v_flex()
            .w_full()
            .gap_8()
            .children(self.trace_sections(cx))
            .into_any_element()
    }
}

fn relative_time(value: &str) -> String {
    crate::settings_scheduled_tasks::relative_label(Some(value), DiagnosticsPanel::now_ms())
}

fn empty_label(initial_loading: bool, loading: &'static str, empty: &'static str) -> String {
    if initial_loading {
        loading.to_owned()
    } else {
        empty.to_owned()
    }
}

fn name_cell(name: &str, cx: &App) -> AnyElement {
    div()
        .truncate()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(Tokens::of(cx).foreground)
        .child(name.to_owned())
        .into_any_element()
}

fn mono_cell(text: String) -> AnyElement {
    div()
        .font_family("monospace")
        .text_xs()
        .child(text)
        .into_any_element()
}

fn muted_mono_cell(text: String, cx: &App) -> AnyElement {
    div()
        .font_family("monospace")
        .text_xs()
        .text_color(Tokens::of(cx).muted_foreground)
        .child(text)
        .into_any_element()
}

fn level_cell(level: &str, cx: &App) -> AnyElement {
    let theme = Tokens::of(cx);
    div()
        .rounded(px(4.))
        .bg(theme.muted)
        .px(px(6.))
        .py(px(2.))
        .font_family("monospace")
        .text_size(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.foreground.opacity(0.8))
        .child(level.to_uppercase())
        .into_any_element()
}

fn table_cell(width: f32, content: AnyElement, _cx: &App) -> AnyElement {
    div()
        .w(px(width))
        .flex_shrink_0()
        .min_w_0()
        .px_4()
        .py_3()
        .text_xs()
        .child(content)
        .into_any_element()
}

fn table_row(widths: &[f32], cells: Vec<AnyElement>, cx: &App) -> AnyElement {
    debug_assert_eq!(widths.len(), cells.len());
    let theme = Tokens::of(cx);
    h_flex()
        .w(px(widths.iter().sum()))
        .items_start()
        .border_b_1()
        .border_color(theme.border.opacity(0.5))
        .hover(|style| style.bg(theme.muted.opacity(0.15)))
        .children(cells)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn table_section(
    title: &'static str,
    id: &'static str,
    headers: &[&str],
    widths: &[f32],
    rows: Vec<AnyElement>,
    empty: String,
    cx: &mut Context<DiagnosticsPanel>,
) -> AnyElement {
    let theme = Tokens::of(cx);
    let min_width = widths.iter().sum::<f32>();
    let header = h_flex()
        .w(px(min_width))
        .border_b_1()
        .border_color(theme.border.opacity(0.6))
        .children(headers.iter().zip(widths).map(|(header, width)| {
            div()
                .w(px(*width))
                .flex_shrink_0()
                .min_w_0()
                .px_4()
                .py(px(10.))
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground.opacity(0.7))
                .child(header.to_uppercase())
                .into_any_element()
        }));
    let body = if rows.is_empty() {
        div()
            .w(px(min_width))
            .child(note_row(empty, false, cx))
            .into_any_element()
    } else {
        v_flex().w(px(min_width)).children(rows).into_any_element()
    };
    let table = div()
        .id(ElementId::from(id))
        .debug_selector(move || id.to_owned())
        .w_full()
        .overflow_x_scroll()
        .child(v_flex().w(px(min_width)).child(header).child(body));
    section(title, group(vec![table.into_any_element()], cx)).into_any_element()
}

fn error_row(message: String, color: gpui::Hsla) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap_2()
        .text_xs()
        .line_height(px(16.))
        .text_color(color)
        .child(
            Icon::new(Icons::TriangleAlert)
                .size(px(14.))
                .flex_shrink_0(),
        )
        .child(div().min_w_0().child(message))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::MachineKind;
    use crate::settings_labs::{Environment, ScopeData, ScopeSearch};
    use gpui::TestAppContext;
    use serde_json::Value;

    fn environment(id: &str, permission: PermissionState) -> Environment {
        Environment {
            id: id.to_owned(),
            label: id.to_owned(),
            address: String::new(),
            display_url: String::new(),
            machine: MachineKind::Desktop,
            connected: true,
            writable: true,
            permission,
        }
    }

    fn scope(environments: Vec<Environment>) -> ScopeData {
        ScopeData {
            ready: true,
            environments,
            projects: Vec::new(),
        }
    }

    fn payload(count: u64) -> Value {
        json!({
            "traceFilePath": "/tmp/server.trace.ndjson",
            "scannedFilePaths": ["/tmp/server.trace.ndjson"],
            "readAt": "2026-05-05T10:00:00.000Z",
            "recordCount": count,
            "parseErrorCount": 0,
            "firstSpanAt": {"_tag": "None"},
            "lastSpanAt": {"_tag": "None"},
            "failureCount": 0,
            "interruptionCount": 0,
            "slowSpanThresholdMs": 1000,
            "slowSpanCount": 0,
            "logLevelCounts": {},
            "topSpansByCount": [],
            "slowestSpans": [],
            "commonFailures": [],
            "latestFailures": [],
            "latestWarningAndErrorLogs": [],
            "partialFailure": {"_tag": "None"},
            "error": {"_tag": "None"}
        })
    }

    fn rich_payload() -> Value {
        json!({
            "traceFilePath": "/tmp/server.trace.ndjson",
            "scannedFilePaths": ["/tmp/server.trace.ndjson"],
            "readAt": "2026-05-05T10:00:00.000Z",
            "recordCount": 4,
            "parseErrorCount": 1,
            "firstSpanAt": {"_tag": "None"},
            "lastSpanAt": {"_tag": "None"},
            "failureCount": 1,
            "interruptionCount": 0,
            "slowSpanThresholdMs": 1000,
            "slowSpanCount": 1,
            "logLevelCounts": {"Error": 1},
            "topSpansByCount": [{
                "name": "orchestration.dispatch",
                "count": 2,
                "failureCount": 1,
                "totalDurationMs": 1750.0,
                "averageDurationMs": 875.0,
                "maxDurationMs": 1500.0
            }],
            "slowestSpans": [{
                "name": "orchestration.dispatch",
                "durationMs": 1500.0,
                "endedAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789012345678901234567890123456789",
                "spanId": "span-a"
            }],
            "commonFailures": [{
                "name": "orchestration.dispatch",
                "cause": "Provider crashed",
                "count": 1,
                "lastSeenAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789012345678901234567890123456789",
                "spanId": "span-a"
            }],
            "latestFailures": [{
                "name": "orchestration.dispatch",
                "cause": "Provider crashed",
                "durationMs": 1500.0,
                "endedAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789012345678901234567890123456789",
                "spanId": "span-a"
            }],
            "latestWarningAndErrorLogs": [{
                "spanName": "orchestration.dispatch",
                "level": "Error",
                "message": "provider failed",
                "seenAt": "2026-05-05T09:59:58.500Z",
                "traceId": "0123456789012345678901234567890123456789",
                "spanId": "span-a"
            }],
            "partialFailure": {"_tag": "None"},
            "error": {"_tag": "None"}
        })
    }

    fn panel<'a>(
        cx: &'a mut TestAppContext,
        data: ScopeData,
        search: ScopeSearch,
    ) -> (
        Entity<DiagnosticsPanel>,
        async_channel::Receiver<Action>,
        &'a mut gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let scope = cx.new(|cx| {
                let mut bar = ScopeBar::new(window, cx);
                bar.set_data(data, cx);
                bar.set_search_for_test(search, cx);
                bar
            });
            DiagnosticsPanel::new(actions.clone(), scope, cx)
        });
        (panel, calls, cx)
    }

    fn next_call(calls: &async_channel::Receiver<Action>) -> (u64, Call, Value) {
        match calls.try_recv().expect("diagnostics RPC") {
            Action::Call {
                token,
                call,
                payload,
            } => (token, call, payload),
            other => panic!("unexpected action: {other:?}"),
        }
    }

    #[gpui::test]
    fn reads_the_selected_environment_with_the_trace_rpc(cx: &mut TestAppContext) {
        let (panel, calls, cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));

        let (token, call, payload) = next_call(&calls);
        assert!(settings_diagnostics::owns(token));
        assert_eq!(call, Call::GetTraceDiagnostics);
        assert_eq!(payload, json!({}));
        assert!(calls.try_recv().is_err());
    }

    #[gpui::test]
    fn denied_diagnostics_access_never_sends_the_rpc(cx: &mut TestAppContext) {
        let (panel, calls, cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::OrchestrationRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));

        assert!(calls.try_recv().is_err());
        let (access, loading) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (panel.access(cx), panel.loading())
        });
        assert_eq!(access, Access::Denied);
        assert!(!loading);
    }

    #[gpui::test]
    fn drops_a_trace_response_after_access_is_revoked(cx: &mut TestAppContext) {
        let (panel, calls, cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (token, _, _) = next_call(&calls);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_environment_permission(
                        "primary",
                        PermissionState::granted(ScopeRequirement::OrchestrationRead),
                        cx,
                    );
                });
                panel.on_call(token, CallEvent::Done(rich_payload()), cx);
                assert!(panel.current_data().is_none());
            });
        });
    }

    #[gpui::test]
    fn a_late_permission_grant_starts_the_read(cx: &mut TestAppContext) {
        let (panel, calls, cx) = panel(
            cx,
            scope(vec![environment("primary", PermissionState::Unknown)]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        assert!(calls.try_recv().is_err());
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).access(cx)),
            Access::Checking
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_environment_permission(
                        "primary",
                        PermissionState::granted(ScopeRequirement::DiagnosticsRead),
                        cx,
                    );
                });
            });
        });

        let (_, call, _) = next_call(&calls);
        assert_eq!(call, Call::GetTraceDiagnostics);
    }

    #[gpui::test]
    fn refresh_retains_the_last_success_until_the_new_result_arrives(cx: &mut TestAppContext) {
        let (panel, calls, cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (first, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(first, CallEvent::Done(payload(42)), cx)
            })
        });
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).data.as_ref().map(|data| data.record_count)),
            Some(42)
        );

        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.refresh(cx)));
        let (second, _, _) = next_call(&calls);
        let (retained, loading) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.data.as_ref().map(|data| data.record_count),
                panel.loading(),
            )
        });
        assert_eq!(retained, Some(42));
        assert!(loading);

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(second, CallEvent::Done(payload(43)), cx)
            })
        });
        let (updated, loading) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.data.as_ref().map(|data| data.record_count),
                panel.loading(),
            )
        });
        assert_eq!(updated, Some(43));
        assert!(!loading);
    }

    #[gpui::test]
    fn renders_trace_tables_and_handles_copy_and_log_expansion(cx: &mut TestAppContext) {
        let (panel, calls, cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (token, _, _) = next_call(&calls);
        let mut payload = rich_payload();
        payload["latestWarningAndErrorLogs"][0]["message"] =
            json!("Provider failed\nFixture error details");
        cx.simulate_resize(gpui::size(px(1400.), px(1800.)));
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(token, CallEvent::Done(payload), cx)
            })
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx);
        });
        cx.run_until_parked();

        for id in [
            "diagnostics-latest-failures",
            "diagnostics-common-failures",
            "diagnostics-slowest-spans",
            "diagnostics-span-logs",
            "diagnostics-top-spans",
            "diagnostics-copy-slowest-trace-0",
            "diagnostics-copy-log-trace-0",
            "diagnostics-refresh-trace",
        ] {
            assert!(cx.debug_bounds(id).is_some(), "missing {id}");
        }

        let copy = cx
            .debug_bounds("diagnostics-copy-slowest-trace-0")
            .unwrap()
            .center();
        cx.simulate_click(copy, gpui::Modifiers::default());
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
                .as_deref(),
            Some("0123456789012345678901234567890123456789")
        );

        const LOG: &str =
            "log:0123456789012345678901234567890123456789:span-a:2026-05-05T09:59:58.500Z:0";
        let expand = cx
            .debug_bounds(LOG)
            .expect("expandable log is painted")
            .center();
        cx.simulate_click(expand, gpui::Modifiers::default());
        assert!(cx.update(|_, cx| panel.read(cx).expanded.contains(LOG)));
    }

    #[gpui::test]
    fn failed_refresh_keeps_the_previous_result_and_reports_the_error(cx: &mut TestAppContext) {
        let (panel, calls, cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (first, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(first, CallEvent::Done(payload(7)), cx)
            })
        });
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.refresh(cx)));
        let (second, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(second, CallEvent::Failed("Connection lost".to_owned()), cx)
            })
        });

        let (retained, error) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (
                panel.data.as_ref().map(|data| data.record_count),
                panel.error.clone(),
            )
        });
        assert_eq!(retained, Some(7));
        assert_eq!(error.as_deref(), Some("Connection lost"));
    }

    #[gpui::test]
    fn switching_environment_drops_the_previous_trace_data(cx: &mut TestAppContext) {
        let (panel, calls, cx) = panel(
            cx,
            scope(vec![
                environment(
                    "primary",
                    PermissionState::granted(ScopeRequirement::DiagnosticsRead),
                ),
                environment(
                    "linked",
                    PermissionState::granted(ScopeRequirement::DiagnosticsRead),
                ),
            ]),
            ScopeSearch {
                project: None,
                machine: Some("primary".to_owned()),
            },
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_active(true, cx)));
        let (first, _, _) = next_call(&calls);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.on_call(first, CallEvent::Done(payload(9)), cx)
            })
        });
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).data.as_ref().map(|data| data.record_count)),
            Some(9)
        );

        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.scope.update(cx, |scope, cx| {
                    scope.set_scope(
                        ScopeSearch {
                            project: None,
                            machine: Some("linked".to_owned()),
                        },
                        cx,
                    );
                });
            });
        });

        let (data, environment) = cx.update(|_, cx| {
            let panel = panel.read(cx);
            (panel.data.is_none(), panel.environment.clone())
        });
        assert!(data);
        assert_eq!(environment.as_deref(), Some("linked"));
    }

    #[gpui::test]
    fn expansion_toggles_one_key_at_a_time(cx: &mut TestAppContext) {
        let (panel, _calls, cx) = panel(
            cx,
            scope(vec![environment(
                "primary",
                PermissionState::granted(ScopeRequirement::DiagnosticsRead),
            )]),
            ScopeSearch::default(),
        );
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| panel.toggle_expanded("message"));
        });
        assert!(cx.update(|_, cx| panel.read(cx).expanded.contains("message")));
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| panel.toggle_expanded("message"));
        });
        assert!(!cx.update(|_, cx| panel.read(cx).expanded.contains("message")));
    }
}
