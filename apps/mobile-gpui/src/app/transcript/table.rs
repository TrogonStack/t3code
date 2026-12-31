use super::{HAIRLINE, Look, Text};
use crate::app::App;
use gpui::{Context, Div, FontWeight, SharedString, div, prelude::*, px};
use pulldown_cmark::Alignment;

const RADIUS: f32 = 8.;

/// Columns take the width of their text; what does not fit scrolls sideways, border and all.
pub(super) fn view(
    rows: &[Vec<Text>],
    align: &[Alignment],
    look: &Look,
    row: &SharedString,
    cx: &Context<App>,
) -> Div {
    let columns = rows.first().map_or(0, Vec::len);
    let grid = div()
        .flex_none()
        .grid()
        .grid_cols_max_content(columns as u16)
        .rounded(px(RADIUS))
        .border(px(HAIRLINE))
        .border_color(look.border)
        .children(rows.iter().enumerate().flat_map(|(r, cells)| {
            (0..columns).map(move |c| {
                let side = align.get(c).copied().unwrap_or(Alignment::None);
                div()
                    .id(("cell", r * columns + c))
                    .debug_selector(move || format!("cell-{r}-{c}"))
                    .min_w(px(60.))
                    .max_w(px(320.))
                    .line_height(px((look.size * 1.194).ceil()))
                    .px(px(10.))
                    .py(px(7.))
                    .border_color(look.border)
                    .when(r > 0, |d| d.border_t(px(HAIRLINE)))
                    .when(c + 1 < columns, |d| d.border_r(px(HAIRLINE)))
                    .when(r == 0, |d| {
                        d.bg(look.fence)
                            .font_weight(FontWeight::BOLD)
                            .when(c == 0, |d| d.rounded_tl(px(RADIUS)))
                            .when(c + 1 == columns, |d| d.rounded_tr(px(RADIUS)))
                    })
                    .map(|d| match side {
                        Alignment::Center => d.text_center(),
                        Alignment::Right => d.text_right(),
                        _ => d,
                    })
                    .when_some(cells.get(c), |d, cell| {
                        d.child(cell.rich(look.ink, row, look.size, cx))
                    })
            })
        }));
    div().child(
        div()
            .id("table")
            .flex()
            .items_start()
            .overflow_x_scroll()
            .child(grid),
    )
}
