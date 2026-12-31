use super::{HAIRLINE, Look};
use crate::app::{
    App,
    appearance::tint,
    draft::syntax::Source,
    link_menu::{Target, on_hold_first},
};
use gpui::{ClipboardItem, Context, Div, SharedString, Stateful, div, prelude::*, px, rgb};
use std::{cell::Cell, rc::Rc};

const WRAP_GLYPH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round"><path d="M4 6h16M4 10h10M4 14h16M4 18h10"/></svg>"#;
const PADDING: f32 = 12. + HAIRLINE;
const LABEL: f32 = 14.;

pub(super) struct Fence {
    pub language: String,
    pub source: String,
    pub syntax: Source,
    pub wrap: Rc<Cell<Option<bool>>>,
    pub seat: u32,
}

fn language_name(tag: &str) -> String {
    let tag = tag.trim().to_lowercase();
    let name = match tag.as_str() {
        "cc" | "cpp" | "cxx" => "C++",
        "cs" | "csharp" => "C#",
        "css" => "CSS",
        "go" | "golang" => "Go",
        "graphql" => "GraphQL",
        "html" => "HTML",
        "javascript" | "js" => "JavaScript",
        "json" => "JSON",
        "jsx" => "JSX",
        "md" => "Markdown",
        "objc" | "objectivec" => "Objective-C",
        "php" => "PHP",
        "py" => "Python",
        "rb" => "Ruby",
        "rs" => "Rust",
        "scss" => "SCSS",
        "sh" => "Shell",
        "sql" => "SQL",
        "toml" => "TOML",
        "ts" | "typescript" => "TypeScript",
        "tsx" => "TSX",
        "xml" => "XML",
        "yaml" | "yml" => "YAML",
        _ => {
            let mut rest = tag.chars();
            return rest.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(rest).collect()
            });
        }
    };
    name.to_owned()
}

fn button(id: &'static str, selector: &'static str, side: f32, label: String) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || selector.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex_none()
        .size(px(side))
        .flex()
        .items_center()
        .justify_center()
}

pub(super) fn view(
    fence: &Fence,
    look: &Look,
    app: &App,
    row: &SharedString,
    cx: &Context<App>,
) -> Div {
    let prefs = &app.settings.prefs.appearance;
    let wrapped = fence.wrap.get().unwrap_or(prefs.wrap_code());
    let color = look.code_text;
    let size = look.code_size;
    let header = PADDING + LABEL;
    let glyph = (size * 1.3).round();
    let wrap = fence.wrap.clone();
    let wrap_row = row.clone();
    let copy = fence.source.clone();
    let code = div()
        .p(px(PADDING))
        .font_family(look.mono)
        .text_size(px(size))
        .line_height(px(look.line_height))
        .when(!wrapped, |d| d.whitespace_nowrap())
        .child(
            fence
                .syntax
                .fence(&fence.language, fence.source.clone(), look.light, cx),
        );
    let held = Target::Code {
        language: fence.language.clone(),
        source: fence.source.clone(),
    };
    let owner = cx.weak_entity();
    let block = div()
        .min_w_0()
        .rounded(px(8.))
        .border(px(HAIRLINE))
        .border_color(look.border)
        .overflow_hidden()
        .bg(look.fence)
        .text_color(rgb(color))
        .child(
            div()
                .flex()
                .items_center()
                .h(px(header + PADDING / 2.))
                .pl(px(PADDING))
                .pr(px((PADDING - (header - glyph) / 2.).max(0.)))
                .border_b(px(1.))
                .border_color(tint(color, 0.2))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(size * 0.85))
                        .line_height(px(LABEL))
                        .text_color(tint(color, 0.6))
                        .font_weight(crate::MEDIUM)
                        .child(language_name(&fence.language)),
                )
                .child(
                    button(
                        "wrap",
                        "wrap-code",
                        header,
                        app.local(if wrapped {
                            "Disable line wrap"
                        } else {
                            "Wrap lines"
                        }),
                    )
                    .opacity(if wrapped { 1. } else { 0.6 })
                    .child(crate::icons::symbol(
                        "text.alignleft",
                        glyph,
                        false,
                        color,
                        WRAP_GLYPH,
                    ))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        wrap.set(Some(!wrapped));
                        app.remeasure_row(&wrap_row);
                        cx.notify();
                    })),
                )
                .child(
                    button("copy", "copy-code", header, app.local("Copy code"))
                        .opacity(0.6)
                        .child(crate::icons::copy(glyph, color))
                        .on_click(move |_, _, cx| {
                            cx.write_clipboard(
                                gpui::ClipboardKind::Standard,
                                ClipboardItem::new_string(copy.clone()),
                            )
                        }),
                ),
        )
        .child(if wrapped {
            code.pt(px(PADDING / 2.)).into_any_element()
        } else {
            div()
                .id("source")
                .overflow_x_scroll()
                .child(code.pt(px(PADDING / 2.)))
                .into_any_element()
        });
    on_hold_first(block, move |bounds, window, cx| {
        owner
            .update(cx, |app, cx| app.hold(held.clone(), bounds, window, cx))
            .unwrap_or(false)
    })
}

#[cfg(test)]
#[test]
fn languages_are_shown_by_name() {
    for (tag, name) in [
        ("ts", "TypeScript"),
        ("Rust", "Rust"),
        ("zsh", "Zsh"),
        ("elixir", "Elixir"),
        ("", ""),
    ] {
        assert_eq!(language_name(tag), name);
    }
}
