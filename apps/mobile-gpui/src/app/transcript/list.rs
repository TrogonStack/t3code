use super::{Ink, Marker};
use gpui::{
    App, BorderStyle, Bounds, Font, IntoElement, PathBuilder, PathStyle, Pixels, StrokeOptions,
    Styled, TextAlign, TextRun, Window, canvas, point, px, quad, rgb, size, transparent_black,
};

const GAP: f32 = 12.;
const LEVEL: f32 = 24.;
const BULLET: f32 = 3.;
const DOT: f32 = 6.;
const DEEPEST: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    pub depth: usize,
    pub kind: Marker,
    pub widest: u64,
}

fn number_font(mut font: Font) -> Font {
    font.weight = crate::MEDIUM;
    font
}

impl Place {
    /// Where the text of an item starts.
    pub fn indent(&self, font: &Font, text_size: f32, cx: &App) -> f32 {
        let marker = match self.kind {
            Marker::Bullet => BULLET,
            Marker::Task(_) => check_side(text_size),
            Marker::Number(_) => {
                let text = cx.text_system();
                let id = text.resolve_font(&number_font(font.clone()));
                format!("{}.", self.widest.max(99))
                    .chars()
                    .filter_map(|c| text.advance(id, px(text_size), c).ok())
                    .map(|advance| f32::from(advance.width))
                    .sum()
            }
        };
        marker + GAP + self.depth.min(DEEPEST) as f32 * LEVEL
    }

    /// Draws the marker beside a first line of `height`, `indent` wide.
    pub fn marker(self, marker: Marker, indent: f32, height: f32, ink: Ink) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                self.paint(marker, bounds, ink, window, cx);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .w(px(indent))
        .h(px(height))
    }

    fn paint(
        self,
        marker: Marker,
        bounds: Bounds<Pixels>,
        ink: Ink,
        window: &mut Window,
        cx: &mut App,
    ) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let font = style.font();
        let anchor = bounds.right() - px(GAP);
        let run = |len, font| TextRun {
            len,
            font,
            color: rgb(ink.text).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        if let Marker::Number(number) = marker {
            let label = format!("{number}.");
            let runs = [run(label.len(), number_font(font))];
            let label = window
                .text_system()
                .shape_line(label.into(), font_size, &runs, None);
            let origin = point(anchor - label.width, bounds.top());
            let _ = label.paint(
                origin,
                bounds.size.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            return;
        }
        let id = window.text_system().resolve_font(&font);
        let capital = window.text_system().cap_height(id, font_size);
        let small = window.text_system().x_height(id, font_size);
        let line = window
            .text_system()
            .shape_line("x".into(), font_size, &[run(1, font)], None);
        let baseline =
            bounds.top() + (bounds.size.height - line.ascent - line.descent) / 2. + line.ascent;
        if let Marker::Task(done) = marker {
            let side = px(check_side(f32::from(font_size)));
            let area = Bounds::new(
                point(anchor - side, baseline - capital / 2. - side / 2.),
                size(side, side),
            );
            check(area, done, ink, window);
            return;
        }
        let area = Bounds::centered_at(
            point(anchor, baseline - (small + capital) / 4.),
            size(px(DOT), px(DOT)),
        );
        let color = rgb(ink.text);
        window.paint_quad(match self.depth {
            0 => quad(area, px(DOT / 2.), color, px(0.), color, BorderStyle::Solid),
            1 => quad(
                area,
                px(DOT / 2.),
                transparent_black(),
                px(1.),
                color,
                BorderStyle::Solid,
            ),
            _ => quad(area, px(0.), color, px(0.), color, BorderStyle::Solid),
        });
    }
}

fn check_side(text_size: f32) -> f32 {
    (text_size * 0.9).round()
}

fn check(area: Bounds<Pixels>, done: bool, ink: Ink, window: &mut Window) {
    let side = area.size.width;
    if !done {
        let line = (side * 0.09).max(px(1.));
        let color = rgb(ink.text);
        window.paint_quad(quad(
            area,
            px(3.),
            transparent_black(),
            line,
            color,
            BorderStyle::Solid,
        ));
        return;
    }
    let color = rgb(ink.link);
    window.paint_quad(quad(area, px(3.), color, px(0.), color, BorderStyle::Solid));
    let inset = side * 0.22;
    let width = (side * 0.12).max(px(1.5));
    let stroke = StrokeOptions {
        line_width: f32::from(width),
        line_cap: gpui::LineCap::Round,
        line_join: gpui::LineJoin::Round,
        ..StrokeOptions::default()
    };
    let mut path = PathBuilder::stroke(width).with_style(PathStyle::Stroke(stroke));
    path.move_to(point(area.left() + inset, area.center().y));
    path.line_to(point(area.center().x - side * 0.05, area.bottom() - inset));
    path.line_to(point(area.right() - inset, area.top() + inset));
    if let Ok(path) = path.build() {
        window.paint_path(path, rgb(0xffffff));
    }
}
