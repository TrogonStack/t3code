//! The Customize dialog's interactive sample sidebar. It renders synthetic threads through the
//! same layout resolver as the real sidebar, so visibility, folding, forms, and height all follow
//! the user's draft before they leave the dialog.

use crate::localization::settings_text as tr;
use crate::sidebar_row_layout::{
    self, Form as RowForm, ItemId as RowItem, Layout as RowLayout, Line as RowLine,
    Token as RowToken,
};
use crate::ui::settings::Tokens;
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, Render, SharedString, Styled, Window, div,
    prelude::*, px,
};
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName;

const MIN_WIDTH: f32 = 208.;
const MAX_WIDTH: f32 = 520.;

#[derive(Clone)]
struct Sample {
    title: String,
    project: String,
    branch: Option<String>,
    environment: bool,
    remote: bool,
    terminals: usize,
    issues: Vec<String>,
    subagents: usize,
    pull_request: bool,
    provider: bool,
    unread: bool,
}

impl Sample {
    fn has_content(&self, item: RowItem) -> bool {
        match item {
            RowItem::Title | RowItem::ProjectIcon | RowItem::ProjectName | RowItem::Time => true,
            RowItem::Environment => self.environment,
            RowItem::Branch => self.branch.is_some(),
            RowItem::Terminals => self.terminals > 0,
            RowItem::PullRequest => self.pull_request,
            RowItem::Issues => !self.issues.is_empty(),
            RowItem::Agents => self.provider,
            RowItem::Subagents => self.subagents > 0,
            RowItem::Spacer => false,
        }
    }
}

pub struct SidebarRowPreview {
    multiple_environments: bool,
    seed: usize,
    selected: Option<usize>,
    width: f32,
    width_drag: Option<(f32, f32)>,
}

impl SidebarRowPreview {
    pub fn new() -> Self {
        Self {
            multiple_environments: false,
            seed: 0,
            selected: None,
            width: 320.,
            width_drag: None,
        }
    }

    pub fn element(&mut self, layout: &RowLayout, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let samples = samples(self.seed);
        let controls = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(div().child(tr("Preview")))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(self.environment_button(false, cx))
                    .child(self.environment_button(true, cx))
                    .child(
                        div()
                            .id("sidebar-preview-randomize")
                            .debug_selector(|| "sidebar-preview-randomize".to_owned())
                            .px_2()
                            .py_1()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.accent))
                            .child(tr("Randomize"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.seed = this.seed.wrapping_add(1);
                                this.selected = None;
                                cx.notify();
                            })),
                    ),
            );
        let mut rows = v_flex().gap_px().p_1();
        for (index, sample) in samples.iter().enumerate() {
            rows = rows.child(self.row(index, sample, layout, cx));
        }
        let width = self.width;
        let preview = h_flex()
            .w_full()
            .max_h(px(384.))
            .justify_center()
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border.opacity(0.6))
            .bg(theme.muted.opacity(0.45))
            .p_3()
            .child(
                div()
                    .relative()
                    .w(px(width))
                    .max_w_full()
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .bg(theme.sidebar)
                    .child(rows)
                    .child(self.width_handle(cx)),
            );
        v_flex()
            .w_full()
            .gap_2()
            .child(controls)
            .child(preview)
            .into_any_element()
    }

    fn environment_button(&self, multiple: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let selected = self.multiple_environments == multiple;
        let label = if multiple {
            tr("Multiple environments")
        } else {
            tr("One environment")
        };
        div()
            .id(if multiple {
                "sidebar-preview-multiple-environments"
            } else {
                "sidebar-preview-one-environment"
            })
            .debug_selector(|| {
                if multiple {
                    "sidebar-preview-multiple-environments".to_owned()
                } else {
                    "sidebar-preview-one-environment".to_owned()
                }
            })
            .px_2()
            .py_1()
            .rounded(px(4.))
            .cursor_pointer()
            .text_color(if selected {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .when(selected, |button| button.bg(theme.accent))
            .hover(|style| style.bg(theme.accent))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.multiple_environments = multiple;
                cx.notify();
            }))
            .into_any_element()
    }

    fn row(
        &self,
        index: usize,
        sample: &Sample,
        layout: &RowLayout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Tokens::of(cx);
        let lines = sidebar_row_layout::resolve_lines(layout, |token| sample.has_content(token.id));
        let title_line = lines.title_line(layout);
        let title_wrapped = layout
            .line(title_line)
            .iter()
            .any(|token| token.id == RowItem::Title && token.form == Some(RowForm::Wrap));
        let selected = self.selected == Some(index);
        let mut rendered_lines = v_flex().gap_px();
        for line in RowLine::VISIBLE {
            let Some(tokens) = lines.line(line) else {
                continue;
            };
            let height = sidebar_row_layout::line_height(line, title_line)
                + if title_wrapped && line == title_line {
                    20.
                } else {
                    0.
                };
            let mut row = h_flex()
                .h(px(height))
                .w_full()
                .flex_shrink_0()
                .items_center()
                .gap(px(6.));
            for token in tokens {
                if let Some(token) = self.token(sample, token, cx) {
                    row = row.child(token);
                }
            }
            rendered_lines = rendered_lines.child(row);
        }
        let card_height = sidebar_row_layout::card_height(layout, &lines);
        div()
            .id(SharedString::from(format!("sidebar-preview-row-{index}")))
            .debug_selector({
                let id = format!("sidebar-preview-row-{index}");
                move || id.clone()
            })
            .w_full()
            .h(px(card_height + 4.))
            .py(px(2.))
            .cursor_pointer()
            .child(
                v_flex()
                    .h(px(card_height))
                    .w_full()
                    .overflow_hidden()
                    .px(px(10.))
                    .py_2()
                    .rounded_md()
                    .when(selected, |card| card.bg(theme.accent))
                    .when(!selected, |card| card.hover(|style| style.bg(theme.muted)))
                    .child(rendered_lines),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = (this.selected != Some(index)).then_some(index);
                cx.notify();
            }))
            .into_any_element()
    }

    fn token(
        &self,
        sample: &Sample,
        token: &RowToken,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = Tokens::of(cx);
        let muted = theme.muted_foreground;
        let text = |value: String| {
            div()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(muted)
                .child(value)
                .into_any_element()
        };
        let icon = |icon: IconName, value: String| {
            h_flex()
                .gap_1()
                .flex_shrink_0()
                .items_center()
                .text_xs()
                .text_color(muted)
                .child(Icon::new(icon).size(px(14.)))
                .child(value)
                .into_any_element()
        };
        match token.id {
            RowItem::Title => {
                let title = div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(sample.title.clone());
                Some(if token.form == Some(RowForm::Wrap) {
                    title.line_clamp(2).h(px(40.)).into_any_element()
                } else {
                    title.truncate().into_any_element()
                })
            }
            RowItem::ProjectIcon => Some(
                div()
                    .size(px(16.))
                    .flex_shrink_0()
                    .rounded(px(3.))
                    .bg(theme.accent)
                    .child(Icon::new(IconName::Folder).size(px(12.)).text_color(muted))
                    .into_any_element(),
            ),
            RowItem::ProjectName => Some(text(sample.project.clone())),
            RowItem::Environment => {
                if !sample.environment {
                    return None;
                }
                let label = if sample.remote && self.multiple_environments {
                    "Studio Mac"
                } else {
                    "This Mac"
                };
                Some(if token.form == Some(RowForm::Compact) {
                    icon(IconName::Laptop, String::new())
                } else {
                    icon(IconName::Laptop, label.to_owned())
                })
            }
            RowItem::Branch => {
                let branch = sample.branch.clone()?;
                Some(if token.form == Some(RowForm::Compact) {
                    icon(IconName::GitBranch, String::new())
                } else {
                    icon(IconName::GitBranch, branch)
                })
            }
            RowItem::Terminals => (sample.terminals > 0)
                .then(|| icon(IconName::Terminal, sample.terminals.to_string())),
            RowItem::PullRequest => sample
                .pull_request
                .then(|| icon(IconName::GitPullRequest, "42".to_owned())),
            RowItem::Issues => {
                let first = sample.issues.first()?;
                let label = if sample.issues.len() == 1 {
                    first.trim_start_matches('#').to_owned()
                } else {
                    format!("+{}", sample.issues.len())
                };
                Some(icon(IconName::Ticket, label))
            }
            RowItem::Agents => sample.provider.then(|| icon(IconName::Cpu, String::new())),
            RowItem::Subagents => {
                (sample.subagents > 0).then(|| icon(IconName::Bot, sample.subagents.to_string()))
            }
            RowItem::Time => Some(if sample.unread {
                let done = {
                    let label = crate::localization::key("3289313a9cc92802");
                    if label.is_empty() { tr("Done") } else { label }
                };
                h_flex()
                    .gap_1()
                    .flex_shrink_0()
                    .items_center()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(gpui::rgb(0x3fb950))
                    .child(Icon::new(IconName::Check).size(px(14.)))
                    .child(done)
                    .into_any_element()
            } else {
                text("2m".to_owned())
            }),
            RowItem::Spacer => Some(div().flex_1().min_w_0().into_any_element()),
        }
    }

    fn width_handle(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let view = cx.entity();
        div()
            .id("sidebar-preview-width")
            .debug_selector(|| "sidebar-preview-width".to_owned())
            .absolute()
            .top_0()
            .right(px(-6.))
            .h_full()
            .w(px(12.))
            .cursor_col_resize()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(5.))
                    .w(px(2.))
                    .rounded_full()
                    .bg(theme.border),
            )
            .on_drag(PreviewWidthDrag, move |_, _, _, cx| {
                view.update(cx, |this, _| this.width_drag = None);
                cx.new(|_| PreviewWidthDrag)
            })
            .on_drag_move(cx.listener(
                |this, event: &gpui::DragMoveEvent<PreviewWidthDrag>, _, cx| {
                    let Some((start_x, width)) = this.width_drag else {
                        this.width_drag = Some((f32::from(event.event.position.x), this.width));
                        return;
                    };
                    let delta = f32::from(event.event.position.x) - start_x;
                    this.width = (width + delta * 2.).clamp(MIN_WIDTH, MAX_WIDTH);
                    cx.notify();
                },
            ))
            .into_any_element()
    }
}

#[cfg(test)]
impl SidebarRowPreview {
    pub fn multiple_environments(&self) -> bool {
        self.multiple_environments
    }

    pub fn seed(&self) -> usize {
        self.seed
    }

    pub fn width(&self) -> f32 {
        self.width
    }
}

struct PreviewWidthDrag;

impl Render for PreviewWidthDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn samples(seed: usize) -> Vec<Sample> {
    let variants = [
        (
            "Polish native sidebar rows",
            "t3code",
            Some("yordis/sidebar-polish".to_owned()),
            vec!["#7".to_owned()],
        ),
        (
            "Investigate flaky notification delivery",
            "t3code",
            Some("fix/notifications".to_owned()),
            Vec::new(),
        ),
        (
            "Review the provider migration",
            "infra",
            None,
            vec!["#12".to_owned(), "#18".to_owned()],
        ),
    ];
    (0..3)
        .map(|index| {
            let (title, project, branch, issues) = &variants[(index + seed) % variants.len()];
            Sample {
                title: (*title).to_owned(),
                project: (*project).to_owned(),
                branch: branch.clone(),
                environment: true,
                remote: index == 0,
                terminals: if index == 0 { 2 } else { 0 },
                issues: issues.clone(),
                subagents: if index == 0 { 3 } else { 0 },
                pull_request: index != 1,
                provider: true,
                unread: index == 2,
            }
        })
        .collect()
}
