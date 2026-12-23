use super::{
    sections::{Kind, Section, Template},
    *,
};
use gpui::Focusable;

/// Text the reader opens, told apart by where it starts in the message.
pub(super) struct Fold {
    at: usize,
    summary: Option<String>,
    open: bool,
    body: Rc<[Block]>,
}

impl Fold {
    pub(super) fn body(&self) -> &[Block] {
        &self.body
    }

    pub(super) fn body_mut(&mut self) -> &mut Rc<[Block]> {
        &mut self.body
    }
}

/// The blocks of a reply, whose text starts at `base` in the message.
pub(super) fn reply(markdown: &str, math: bool, base: usize) -> Vec<Block> {
    let Some(sections) = sections::split(markdown) else {
        return parse_with_math(markdown, math);
    };
    let mut blocks = Vec::new();
    for section in sections {
        let content = match section {
            Section::Markdown(text) => {
                blocks.extend(parse_with_math(text, math));
                continue;
            }
            Section::Fold {
                summary,
                body,
                open,
                at,
            } => {
                let start = body.as_ptr() as usize - markdown.as_ptr() as usize;
                let body = if body.trim().is_empty() {
                    Vec::new()
                } else {
                    reply(body, math, base + start)
                };
                Content::Fold(Fold {
                    at: base + at,
                    summary,
                    open,
                    body: body.into(),
                })
            }
            Section::Template(template) => Content::Template(template),
        };
        blocks.push(Block::alone(content));
    }
    blocks
}

pub(super) fn view(
    fold: &Fold,
    app: &mut App,
    row: &SharedString,
    user: bool,
    width: f32,
    cx: &Context<App>,
) -> Div {
    let p = app.settings.prefs.appearance.palette();
    let key = format!("details:{row}:{}", fold.at);
    let open = app.work.open.contains(&key) != fold.open;
    let label = fold.summary.clone();
    let label = label.unwrap_or_else(|| app.local("Details"));
    let body = open.then(|| {
        div()
            .pb(px(10.5))
            .pl(px(17.5))
            .child(message(&fold.body, app, row, user, width - 17.5, cx))
    });
    let id = format!("details-{row}-{}", fold.at);
    let row = row.clone();
    div()
        .border_y(px(1.))
        .border_color(rgb(p.line))
        .child(
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .aria_expanded(open)
                .min_h(px(35.))
                .py(px(7.))
                .flex()
                .items_center()
                .gap(px(7.))
                .child(crate::icons::feed(
                    if open {
                        "chevron.down"
                    } else {
                        "chevron.right"
                    },
                    12.,
                    p.tertiary,
                ))
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .font_weight(crate::MEDIUM)
                        .text_color(rgb(p.text))
                        .child(label),
                )
                .on_click(cx.listener(move |app, _, _, cx| app.toggle(&key, &row, cx))),
        )
        .children(body)
}

pub(super) fn template(
    template: &Template,
    app: &App,
    row: &SharedString,
    cx: &Context<App>,
) -> Div {
    let p = app.settings.prefs.appearance.palette();
    let label = app.local(match template.kind {
        Kind::Document => "Document template",
        Kind::Presentation => "Presentation template",
        Kind::Spreadsheet => "Spreadsheet template",
        Kind::Site => "Site template",
        Kind::GoogleDocs => "Google Doc template",
        Kind::GoogleSlides => "Google Slides template",
        Kind::GoogleSheets => "Google Sheet template",
        Kind::Image => "Image template",
        Kind::Email => "Email template",
        Kind::Slack => "Slack template",
    });
    let hint = app
        .local("Use {name} template")
        .replace("{name}", &template.name);
    let used = template.clone();
    let id = format!("use-{}-{row}", template.skill);
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(10.5))
        .p(px(10.5))
        .rounded(px(14.))
        .border(px(1.))
        .border_color(rgb(p.line))
        .bg(rgb(p.card))
        .child(
            div()
                .size(px(35.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.5))
                .border(px(1.))
                .border_color(rgb(p.line))
                .bg(rgb(p.subtle))
                .child(crate::icons::feed(template.kind.symbol(), 20., p.muted)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(p.text))
                        .child(template.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .text_color(rgb(p.muted))
                        .child(label),
                ),
        )
        .child(
            app.text_button(&id, None, "Use template", false)
                .aria_label(hint)
                .on_click(cx.listener(move |app, _, window, cx| {
                    let text = app.input.read(cx).text();
                    if let Some(text) = used.draft(&text) {
                        app.input
                            .update(cx, |input, cx| input.set_text(&text, window, cx));
                    }
                    app.input.read(cx).focus_handle(cx).focus(window, cx);
                })),
        )
}
