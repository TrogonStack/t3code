//! The web's `pull-request` right panel surface (`PullRequestDetailPanel.tsx`): the detail of one
//! pull request, read through the window's connection. A failed read shows
//! `PullRequestsUnavailableState`.

use super::right_panel::DiffList;
use super::*;
use crate::diff::PullRequestDiff;
use crate::pull_request::{self, CheckStatus, Detail, Reference};
use crate::settings_diffs::DiffSettings;
use crate::shell::timestamp_ms;
use crate::status::CallEvent;
use gpui_component::Disableable as _;
use serde_json::Value;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Call tokens, above every other range.
pub const TOKEN_BASE: u64 = 1 << 48;

/// What the detail read has produced for one pull request.
enum Load {
    Loading,
    /// `refreshing` while a retry is on its way, like `refreshing={detailQuery.isPending}`.
    Failed {
        message: String,
        refreshing: bool,
    },
    Loaded(Value),
}

enum DiffLoad {
    Loading,
    Failed {
        message: String,
        refreshing: bool,
    },
    Loaded {
        diff: Rc<PullRequestDiff>,
        more: DiffPage,
    },
}

enum DiffPage {
    Ready,
    Loading,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Overview,
    Code,
}

/// The pull request on screen, with the link the host's own page opens at.
#[derive(Clone)]
struct Shown {
    reference: Reference,
    url: Option<String>,
}

pub struct PullRequestPanel {
    actions: ActionSender,
    loads: HashMap<String, Load>,
    tokens: HashMap<u64, String>,
    diff_loads: HashMap<String, DiffLoad>,
    diff_tokens: HashMap<u64, String>,
    next_token: u64,
    shown: Option<Shown>,
    code_view: Option<Entity<DiffList>>,
    settings: DiffSettings,
    settings_modified: Option<SystemTime>,
    settings_loaded: bool,
    tab: Tab,
}

impl PullRequestPanel {
    pub fn new(actions: ActionSender) -> Self {
        Self {
            actions,
            loads: HashMap::new(),
            tokens: HashMap::new(),
            diff_loads: HashMap::new(),
            diff_tokens: HashMap::new(),
            next_token: TOKEN_BASE,
            shown: None,
            code_view: None,
            settings: DiffSettings::load(),
            settings_modified: DiffSettings::modified(),
            settings_loaded: true,
            tab: Tab::Overview,
        }
    }

    /// Shows `reference`, reading it the first time.
    pub fn show(&mut self, reference: Reference, url: Option<String>, cx: &mut Context<Self>) {
        let key = reference.key();
        self.refresh_settings();
        self.code_view(cx);
        let same = self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.reference == reference);
        if !same {
            self.shown = Some(Shown {
                reference: reference.clone(),
                url,
            });
            cx.notify();
        }
        if !self.loads.contains_key(&key) {
            self.request(&reference);
            cx.notify();
        }
        if !self.diff_loads.contains_key(&key) {
            self.request_diff(&reference);
            cx.notify();
        }
    }

    fn refresh_settings(&mut self) {
        let modified = DiffSettings::modified();
        if self.settings_loaded && self.settings_modified == modified {
            return;
        }
        self.settings = DiffSettings::load();
        self.settings_modified = modified;
        self.settings_loaded = true;
    }

    /// A reconnect drops what the old connection answered.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.loads.clear();
        self.tokens.clear();
        self.diff_loads.clear();
        self.diff_tokens.clear();
        if let Some(shown) = &self.shown {
            let reference = shown.reference.clone();
            self.request(&reference);
            self.request_diff(&reference);
        }
        cx.notify();
    }

    fn code_view(&mut self, cx: &mut Context<Self>) -> Entity<DiffList> {
        if self.code_view.is_none() {
            self.code_view = Some(cx.new(|_| DiffList::new()));
        }
        self.code_view.clone().expect("code view")
    }

    fn request(&mut self, reference: &Reference) {
        let key = reference.key();
        self.tokens.retain(|_, pending| *pending != key);
        self.next_token += 1;
        let token = self.next_token;
        self.tokens.insert(token, key.clone());
        let previous = self.loads.remove(&key);
        self.loads.insert(
            key.clone(),
            match previous {
                Some(Load::Failed { message, .. }) => Load::Failed {
                    message,
                    refreshing: true,
                },
                Some(loaded @ Load::Loaded(_)) => loaded,
                _ => Load::Loading,
            },
        );
        let action = Action::Call {
            token,
            call: Call::PullRequestsDetail,
            payload: reference.fresh_payload(),
        };
        if self.actions.try_send(action).is_err() {
            self.tokens.remove(&token);
            self.loads.insert(
                key,
                Load::Failed {
                    message: "Could not send the request".to_owned(),
                    refreshing: false,
                },
            );
            eprintln!("[pull-request] could not send the request");
        }
    }

    fn request_diff(&mut self, reference: &Reference) {
        let key = reference.key();
        self.diff_tokens.retain(|_, pending| *pending != key);
        let previous = self.diff_loads.remove(&key);
        self.diff_loads.insert(
            key.clone(),
            match previous {
                Some(DiffLoad::Failed { message, .. }) => DiffLoad::Failed {
                    message,
                    refreshing: true,
                },
                _ => DiffLoad::Loading,
            },
        );
        if let Err(message) = self.send_diff(reference, None) {
            self.diff_loads.insert(
                key,
                DiffLoad::Failed {
                    message,
                    refreshing: false,
                },
            );
        }
    }

    fn send_diff(&mut self, reference: &Reference, cursor: Option<String>) -> Result<(), String> {
        self.next_token += 1;
        let token = self.next_token;
        let mut payload = reference.payload();
        if let Some(cursor) = cursor {
            payload["cursor"] = Value::String(cursor);
        }
        self.actions
            .try_send(Action::Call {
                token,
                call: Call::PullRequestsDiff,
                payload,
            })
            .map_err(|_| "Could not send the request".to_owned())?;
        self.diff_tokens.insert(token, reference.key());
        Ok(())
    }

    fn load_more_diff(&mut self, reference: &Reference, cx: &mut Context<Self>) {
        let key = reference.key();
        let Some(DiffLoad::Loaded { diff, more }) = self.diff_loads.get_mut(&key) else {
            return;
        };
        if matches!(more, DiffPage::Loading) {
            return;
        }
        let Some(cursor) = diff.next_cursor.clone() else {
            return;
        };
        *more = DiffPage::Loading;
        if let Err(message) = self.send_diff(reference, Some(cursor))
            && let Some(DiffLoad::Loaded { more, .. }) = self.diff_loads.get_mut(&key)
        {
            *more = DiffPage::Failed(message);
        }
        cx.notify();
    }

    pub fn on_call(&mut self, token: u64, event: CallEvent, cx: &mut Context<Self>) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        if let Some(key) = self.tokens.remove(&token) {
            let load = match event {
                CallEvent::Done(value) => Load::Loaded(value),
                CallEvent::Failed(message) => Load::Failed {
                    message,
                    refreshing: false,
                },
                CallEvent::Progress(_) => return,
            };
            self.loads.insert(key, load);
        } else if let Some(key) = self.diff_tokens.remove(&token) {
            let result = match event {
                CallEvent::Done(value) => PullRequestDiff::decode(&value)
                    .ok_or_else(|| "The server sent a diff this app cannot read.".to_owned()),
                CallEvent::Failed(message) => Err(message),
                CallEvent::Progress(_) => return,
            };
            let load = match (self.diff_loads.remove(&key), result) {
                (Some(DiffLoad::Loaded { mut diff, .. }), Ok(page)) => {
                    Rc::make_mut(&mut diff).append_page(page);
                    DiffLoad::Loaded {
                        diff,
                        more: DiffPage::Ready,
                    }
                }
                (Some(DiffLoad::Loaded { diff, .. }), Err(message)) => DiffLoad::Loaded {
                    diff,
                    more: DiffPage::Failed(message),
                },
                (_, Ok(diff)) => DiffLoad::Loaded {
                    diff: Rc::new(diff),
                    more: DiffPage::Ready,
                },
                (_, Err(message)) => DiffLoad::Failed {
                    message,
                    refreshing: false,
                },
            };
            self.diff_loads.insert(key, load);
        } else {
            return;
        }
        cx.notify();
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        let Some(reference) = self.shown.as_ref().map(|shown| shown.reference.clone()) else {
            return;
        };
        self.request(&reference);
        cx.notify();
    }

    fn retry_diff(&mut self, cx: &mut Context<Self>) {
        let Some(reference) = self.shown.as_ref().map(|shown| shown.reference.clone()) else {
            return;
        };
        self.request_diff(&reference);
        cx.notify();
    }

    fn section(title: &'static str, cx: &App) -> gpui::Div {
        div()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .child(title)
    }

    /// `PullRequestDetailPanel`'s summary: the header, labels, reviewers, checks and description.
    /// The web's Timeline and Guide tabs, its actions and its composers are not here.
    fn detail(detail: &Detail, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, foreground, dark) = (theme.muted_foreground, theme.foreground, theme.is_dark());
        let state = detail.badge_state();
        let tone = pr_color(state, dark).unwrap_or(muted);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as i64);
        let updated = timestamp_ms(&detail.updated_at)
            .map(|then| format!("updated {}", pull_request::relative_age(then, now)));
        let author = detail.author.as_ref().map(|author| author.login.clone());
        let meta = [author, updated].into_iter().flatten().collect::<Vec<_>>();
        let url = detail.url.clone();
        let header = v_flex()
            .gap_2()
            .px_4()
            .pt_1()
            .pb_4()
            .child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_base()
                            .font_weight(FontWeight::MEDIUM)
                            .child(detail.title.clone()),
                    )
                    .child(
                        ghost_icon_button(
                            "pull-request-open-host",
                            Icon::new(Icons::ExternalLink).size_4(),
                            pull_request::open_label(&detail.url).into(),
                            true,
                            cx,
                        )
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x_2()
                    .text_xs()
                    .text_color(muted)
                    .child(
                        h_flex()
                            .gap_1()
                            .text_color(tone)
                            .child(Icon::new(pr_state_icon(state)).size(px(14.)))
                            .child(detail.state_label()),
                    )
                    .child(meta.join(" \u{b7} ")),
            )
            .children(detail.conflict().map(|text| {
                h_flex()
                    .gap_1()
                    .text_xs()
                    .text_color(gpui::rgb(0xef4444))
                    .child(Icon::new(Icons::CircleAlert).size(px(14.)))
                    .child(text)
            }))
            .child(
                h_flex()
                    .mt_2()
                    .gap_2()
                    .text_xs()
                    .text_color(muted)
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_1()
                            .gap_1p5()
                            .font_family(theme.mono_font_family.clone())
                            .child(div().truncate().child(detail.base_branch.clone()))
                            .child("\u{2190}")
                            .child(div().truncate().child(detail.head_branch.clone())),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_2()
                            .child(format!("{} files", detail.changed_files))
                            .child(super::right_panel::stat(detail.additions, detail.deletions)),
                    ),
            );
        let labels = (!detail.labels.is_empty()).then(|| {
            v_flex().gap_1().child(Self::section("Labels", cx)).child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .children(detail.labels.iter().map(|label| {
                        let color = label
                            .color
                            .as_deref()
                            .and_then(|hex| {
                                u32::from_str_radix(hex.trim_start_matches('#'), 16).ok()
                            })
                            .map(|hex| Hsla::from(gpui::rgb(hex)));
                        div()
                            .max_w(px(160.))
                            .truncate()
                            .px_1p5()
                            .rounded_full()
                            .border_1()
                            .border_color(color.map_or(theme.border, |color| color.opacity(0.5)))
                            .bg(color.map_or(foreground.opacity(0.06), |color| color.opacity(0.15)))
                            .text_xs()
                            .child(label.name.clone())
                    })),
            )
        });
        let reviewers = (!detail.reviewers.is_empty()).then(|| {
            v_flex()
                .gap_1()
                .child(Self::section("Reviewers", cx))
                .child(
                    div().text_xs().child(
                        detail
                            .reviewers
                            .iter()
                            .map(|reviewer| reviewer.login.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                )
        });
        let checks = (!detail.checks.is_empty()).then(|| {
            v_flex()
                .gap_1()
                .child(Self::section("Checks", cx))
                .children(detail.checks.iter().enumerate().map(|(index, check)| {
                    let (icon, tone) = match check.status {
                        CheckStatus::Success => (Icons::CircleCheck, gpui::rgb(0x059669).into()),
                        CheckStatus::Failure | CheckStatus::Cancelled => {
                            (Icons::X, gpui::rgb(0xef4444).into())
                        }
                        CheckStatus::Pending | CheckStatus::ActionRequired => {
                            (Icons::LoaderCircle, gpui::rgb(0xf59e0b).into())
                        }
                        CheckStatus::Skipped | CheckStatus::Neutral => (Icons::CircleDashed, muted),
                    };
                    let url = check.url.clone();
                    h_flex()
                        .id(("pull-request-check", index))
                        .gap_2()
                        .text_xs()
                        .when(url.is_some(), |row| row.cursor_pointer())
                        .child(
                            Icon::new(icon)
                                .size(px(14.))
                                .flex_shrink_0()
                                .text_color(tone),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .child(check.name.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(muted)
                                .child(check.status.label()),
                        )
                        .on_click(move |_, _, cx| {
                            if let Some(url) = &url {
                                cx.open_url(url);
                            }
                        })
                }))
        });
        let description = (!detail.body.trim().is_empty()).then(|| {
            v_flex()
                .gap_1()
                .child(Self::section("Description", cx))
                .child(div().text_sm().child(detail.body.clone()))
        });
        v_flex()
            .id("pull-request-detail")
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pt_3()
            .child(header)
            .child(
                v_flex()
                    .gap_4()
                    .px_4()
                    .pb_4()
                    .children(labels)
                    .children(reviewers)
                    .children(checks)
                    .children(description),
            )
    }

    fn code(&mut self, shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let key = shown.reference.key();
        match self.diff_loads.get(&key) {
            None | Some(DiffLoad::Loading) => {
                Self::note("Loading changed files...", cx).into_any_element()
            }
            Some(DiffLoad::Failed {
                message,
                refreshing,
            }) => {
                let message = message.clone();
                let refreshing = *refreshing;
                let retry = cx.listener(|this, _, _, cx| this.retry_diff(cx));
                let open = shown.url.clone();
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .p_6()
                    .text_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Could not load changed files"),
                    )
                    .child(
                        div()
                            .max_w(px(384.))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(message),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .justify_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("pull-request-diff-retry")
                                    .debug_selector(|| "pull-request-diff-retry".to_owned())
                                    .child(
                                        Button::new("pull-request-diff-retry-button")
                                            .label(if refreshing { "Retrying..." } else { "Retry" })
                                            .icon(Icon::new(Icons::RefreshCw))
                                            .outline()
                                            .small()
                                            .disabled(refreshing)
                                            .on_click(retry),
                                    ),
                            )
                            .when_some(open, |row, url| {
                                row.child(
                                    div()
                                        .id("pull-request-diff-open")
                                        .debug_selector(|| "pull-request-diff-open".to_owned())
                                        .child(
                                            Button::new("pull-request-diff-open-button")
                                                .label(pull_request::open_label(&url))
                                                .icon(Icon::new(Icons::ExternalLink))
                                                .outline()
                                                .small()
                                                .on_click(move |_, _, cx| cx.open_url(&url)),
                                        ),
                                )
                            }),
                    )
                    .into_any_element()
            }
            Some(DiffLoad::Loaded { diff, more }) => {
                let diff = diff.clone();
                let has_more = diff.next_cursor.is_some();
                let (label, pending, error) = match more {
                    DiffPage::Ready => ("Load more files", false, None),
                    DiffPage::Loading => ("Loading more files...", true, None),
                    DiffPage::Failed(message) => ("Retry", false, Some(message.clone())),
                };
                let code_view = self.code_view(cx);
                let (ordinary, generated) = (
                    self.settings.files_collapsed,
                    self.settings.generated_files_collapsed,
                );
                code_view.update(cx, |view, cx| {
                    view.show_pull_request(diff, key, ordinary, generated, cx)
                });
                if !has_more {
                    return code_view.into_any_element();
                }
                let open = shown.url.clone();
                let reference = shown.reference.clone();
                v_flex()
                    .size_full()
                    .min_h_0()
                    .child(
                        h_flex()
                            .items_center()
                            .flex_wrap()
                            .flex_shrink_0()
                            .gap_2()
                            .px_3()
                            .py_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                div()
                                    .debug_selector(|| "pull-request-diff-more".to_owned())
                                    .child(
                                        Button::new("pull-request-diff-more-button")
                                            .label(label)
                                            .outline()
                                            .small()
                                            .disabled(pending)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.load_more_diff(&reference, cx)
                                            })),
                                    ),
                            )
                            .when_some(error, |row, error| row.child(div().child(error)))
                            .when_some(open, |row, url| {
                                row.child(
                                    Button::new("pull-request-diff-more-open")
                                        .label(pull_request::open_label(&url))
                                        .icon(Icon::new(Icons::ExternalLink))
                                        .outline()
                                        .small()
                                        .on_click(move |_, _, cx| cx.open_url(&url)),
                                )
                            }),
                    )
                    .child(div().flex_1().min_h_0().child(code_view))
                    .into_any_element()
            }
        }
    }

    fn tab_button(
        &self,
        tab: Tab,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let selected = self.tab == tab;
        let (foreground, muted) = {
            let theme = cx.theme();
            (theme.foreground, theme.muted_foreground)
        };
        h_flex()
            .id(id)
            .debug_selector(move || id.to_owned())
            .h_7()
            .px_2()
            .items_center()
            .rounded(px(6.))
            .cursor_pointer()
            .text_xs()
            .text_color(if selected { foreground } else { muted })
            .when(selected, |tab| tab.bg(foreground.opacity(0.06)))
            .hover(move |style| style.bg(foreground.opacity(0.06)))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tab = tab;
                cx.notify();
            }))
    }

    fn note(text: &'static str, cx: &App) -> gpui::Div {
        div()
            .p_3()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(text)
    }

    fn unavailable(
        &self,
        shown: &Shown,
        message: &str,
        refreshing: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let host = shown
            .reference
            .host
            .as_deref()
            .filter(|host| !host.is_empty())
            .or(shown.url.as_deref())
            .unwrap_or("");
        let failure = pull_request::detail_failure(message, shown.reference.number, host);
        let retry = cx.listener(|this, _, _, cx| this.retry(cx));
        unavailable_view(failure, shown.url.clone(), refreshing, retry, cx)
    }
}

/// `PullRequestsUnavailableState`: an icon card, the title and reason, and the buttons.
pub(super) fn unavailable_view(
    failure: pull_request::Unavailable,
    open: Option<String>,
    refreshing: bool,
    on_retry: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    let label = pull_request::open_label(open.as_deref().unwrap_or(""));
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_6()
        .p_6()
        .text_center()
        .child(
            div()
                .size(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .shadow_sm()
                .child(Icon::new(Icons::GitPullRequestArrow).size(px(18.))),
        )
        .child(
            v_flex()
                .max_w(px(384.))
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::MEDIUM)
                        .child(failure.title),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(failure.error),
                ),
        )
        .child(
            h_flex()
                .flex_wrap()
                .justify_center()
                .gap_2()
                .child(
                    Button::new("pull-request-retry")
                        .label("Retry")
                        .icon(Icon::new(Icons::RefreshCw))
                        .outline()
                        .small()
                        .disabled(refreshing)
                        .on_click(on_retry),
                )
                .when_some(open, |row, url| {
                    row.child(
                        Button::new("pull-request-open")
                            .label(label)
                            .icon(Icon::new(Icons::ExternalLink))
                            .outline()
                            .small()
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    )
                }),
        )
}

impl Render for PullRequestPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(shown) = self.shown.clone() else {
            return div().into_any_element();
        };
        let detail = match self.loads.get(&shown.reference.key()) {
            None | Some(Load::Loading) => {
                return Self::note("Loading pull request...", cx).into_any_element();
            }
            Some(Load::Failed {
                message,
                refreshing,
            }) => {
                return self
                    .unavailable(&shown, message, *refreshing, cx)
                    .into_any_element();
            }
            Some(Load::Loaded(value)) => match Detail::decode(value) {
                Some(detail) => detail,
                None => {
                    return Self::note("Could not read this pull request.", cx).into_any_element();
                }
            },
        };
        let strip = h_flex()
            .h_9()
            .flex_shrink_0()
            .px_3()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(self.tab_button(Tab::Overview, "pull-request-tab-overview", "Overview", cx))
            .child(self.tab_button(Tab::Code, "pull-request-tab-code", "Code", cx));
        let body = match self.tab {
            Tab::Overview => Self::detail(&detail, cx).into_any_element(),
            Tab::Code => self.code(&shown, cx),
        };
        v_flex()
            .size_full()
            .min_h_0()
            .child(strip)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::{Action, Call};
    use crate::settings_diffs::DiffSettings;
    use serde_json::json;

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked();
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        draw(cx);
        let point = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"))
            .center();
        cx.simulate_click(point, gpui::Modifiers::default());
        cx.run_until_parked();
        draw(cx);
    }

    fn reference(number: u64) -> Reference {
        Reference {
            project_id: "project-1".to_owned(),
            host: Some("github.com".to_owned()),
            repository: "owner/repo".to_owned(),
            number,
        }
    }

    fn detail_json() -> Value {
        json!({
            "title": "Add a native file view",
            "url": "https://github.com/owner/repo/pull/1",
            "state": "open",
            "headBranch": "feature",
            "baseBranch": "main",
        })
    }

    fn diff_json() -> Value {
        json!({
            "patch": "diff --git a/gen.ts b/gen.ts\n--- a/gen.ts\n+++ b/gen.ts\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/src/main.rs b/src/main.rs\n--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1 +1 @@\n-old\n+new\n",
            "truncated": false,
            "nextCursor": null,
            "generatedPaths": ["gen.ts"],
        })
    }

    fn take_call(calls: &async_channel::Receiver<Action>, expected: Call) -> (u64, Value) {
        loop {
            match calls.try_recv() {
                Ok(Action::Call {
                    token,
                    call,
                    payload,
                }) if call == expected => return (token, payload),
                Ok(_) => continue,
                Err(_) => panic!("no {expected:?} call"),
            }
        }
    }

    fn show(
        panel: &Entity<PullRequestPanel>,
        cx: &mut gpui::VisualTestContext,
        reference: Reference,
    ) {
        cx.update(|_, cx| {
            panel.update(cx, |this, cx| {
                this.show(
                    reference,
                    Some("https://github.com/owner/repo/pull/1".to_owned()),
                    cx,
                );
                this.settings = DiffSettings {
                    files_collapsed: false,
                    generated_files_collapsed: true,
                    ..DiffSettings::default()
                };
            });
        });
    }

    #[gpui::test]
    fn generated_files_start_collapsed_and_expand_on_click(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = cx.add_window_view(|_, _| PullRequestPanel::new(actions));
        let reference = reference(1);
        let scope = reference.key();
        show(&panel, cx, reference);
        let (detail_token, _) = take_call(&calls, Call::PullRequestsDetail);
        let (diff_token, payload) = take_call(&calls, Call::PullRequestsDiff);
        assert_eq!(payload["projectId"], "project-1");
        assert_eq!(payload["repository"], "owner/repo");
        assert_eq!(payload["number"], 1);
        assert!(payload.get("cursor").is_none());
        let mut first_page = diff_json();
        first_page["nextCursor"] = json!("page-2");
        cx.update(|_, cx| {
            panel.update(cx, |this, cx| {
                this.on_call(detail_token, CallEvent::Done(detail_json()), cx);
                this.on_call(diff_token, CallEvent::Done(first_page), cx);
            });
        });

        click(cx, "pull-request-tab-code");
        let code_view = cx.update(|_, cx| panel.read(cx).code_view.clone().expect("code view"));
        assert_eq!(
            cx.update(|_, cx| code_view.read(cx).collapsed_for_test(&scope, "gen.ts")),
            Some(true)
        );
        assert_eq!(
            cx.update(|_, cx| code_view.read(cx).collapsed_for_test(&scope, "src/main.rs")),
            Some(false)
        );

        click(cx, "pull-request-file-0");
        assert_eq!(
            cx.update(|_, cx| code_view.read(cx).collapsed_for_test(&scope, "gen.ts")),
            Some(false)
        );

        click(cx, "pull-request-tab-overview");
        click(cx, "pull-request-tab-code");
        assert_eq!(
            cx.update(|_, cx| code_view.read(cx).collapsed_for_test(&scope, "gen.ts")),
            Some(false)
        );

        click(cx, "pull-request-diff-more");
        let (page_token, payload) = take_call(&calls, Call::PullRequestsDiff);
        assert_eq!(payload["cursor"], "page-2");
        click(cx, "pull-request-diff-more");
        assert!(calls.try_recv().is_err());
        cx.update(|_, cx| {
            panel.update(cx, |this, cx| {
                this.on_call(page_token, CallEvent::Failed("Disconnected".to_owned()), cx);
            });
        });
        assert_eq!(
            cx.update(|_, cx| code_view.read(cx).collapsed_for_test(&scope, "gen.ts")),
            Some(false)
        );
        click(cx, "pull-request-diff-more");
        let (retry_token, payload) = take_call(&calls, Call::PullRequestsDiff);
        assert_eq!(payload["cursor"], "page-2");
        cx.update(|_, cx| {
            panel.update(cx, |this, cx| {
                this.on_call(
                    retry_token,
                    CallEvent::Done(json!({
                        "patch": "",
                        "nextCursor": null,
                        "truncated": true,
                        "omittedFileStats": [{"path": "second.gen.ts", "additions": 3, "deletions": 1}],
                        "generatedPaths": ["second.gen.ts"]
                    })),
                    cx,
                );
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("pull-request-diff-more").is_none());
        assert_eq!(
            cx.update(|_, cx| code_view.read(cx).collapsed_for_test(&scope, "gen.ts")),
            Some(false)
        );
        assert_eq!(
            cx.update(|_, cx| code_view
                .read(cx)
                .collapsed_for_test(&scope, "second.gen.ts")),
            Some(true)
        );

        let diff = Rc::new(PullRequestDiff::decode(&diff_json()).expect("diff"));
        code_view.update(cx, |view, cx| {
            view.show_pull_request(diff.clone(), "other-scope".to_owned(), false, true, cx);
        });
        assert_eq!(
            cx.update(|_, cx| code_view
                .read(cx)
                .collapsed_for_test("other-scope", "gen.ts")),
            Some(true)
        );
        code_view.update(cx, |view, cx| {
            view.show_pull_request(diff, scope.clone(), false, true, cx);
        });
        assert_eq!(
            cx.update(|_, cx| code_view.read(cx).collapsed_for_test(&scope, "gen.ts")),
            Some(false)
        );
    }

    #[gpui::test]
    fn diff_errors_keep_retry_and_open_on_host_available(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, calls) = async_channel::unbounded();
        let (panel, ref mut cx) = cx.add_window_view(|_, _| PullRequestPanel::new(actions));
        show(&panel, cx, reference(1));
        let (detail_token, _) = take_call(&calls, Call::PullRequestsDetail);
        let (diff_token, _) = take_call(&calls, Call::PullRequestsDiff);
        cx.update(|_, cx| {
            panel.update(cx, |this, cx| {
                this.on_call(detail_token, CallEvent::Done(detail_json()), cx);
                this.on_call(
                    diff_token,
                    CallEvent::Failed("The environment is not connected.".to_owned()),
                    cx,
                );
            });
        });

        click(cx, "pull-request-tab-code");
        assert!(cx.debug_bounds("pull-request-diff-retry").is_some());
        assert!(cx.debug_bounds("pull-request-diff-open").is_some());
        click(cx, "pull-request-diff-retry");
        let (_, payload) = take_call(&calls, Call::PullRequestsDiff);
        assert_eq!(payload["number"], 1);
    }
}
