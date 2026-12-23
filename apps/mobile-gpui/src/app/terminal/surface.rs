//! Draws a terminal's cells, and measures how many of them fit.
use crate::terminal::Grid;
use crate::terminal_screen::{Palette, Row, Style};
use crate::terminal_session::CursorShape;
use alacritty_terminal::vte::ansi::Rgb;
use gpui::{
    App, Bounds, Font, FontStyle, FontWeight, Hsla, Pixels, SharedString, StrikethroughStyle,
    TextAlign, TextRun, UnderlineStyle, Window, fill, point, px, rgb, size,
};
use unicode_width::UnicodeWidthChar;

/// The most the server takes for one viewer.
const MOST: Grid = Grid {
    cols: 400,
    rows: 200,
};

fn hex(color: Rgb) -> u32 {
    u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b)
}

pub(super) fn color(hex: u32) -> Rgb {
    let [_, r, g, b] = hex.to_be_bytes();
    Rgb { r, g, b }
}

#[derive(Clone, PartialEq)]
pub(super) struct Look {
    pub font: Font,
    pub size: f32,
    pub palette: Palette,
    pub cursor: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cell {
    pub width: f32,
    pub height: f32,
}

impl Look {
    pub fn cell(&self, window: &Window) -> Cell {
        let text = window.text_system();
        let font = text.resolve_font(&self.font);
        let size = px(self.size);
        let wide = text
            .advance(font, size, 'M')
            .map_or(self.size * 0.6, |advance| f32::from(advance.width));
        let high = f32::from(text.ascent(font, size)) + f32::from(text.descent(font, size)).abs();
        let scale = window.scale_factor().max(1.);
        // A hair less, so a size that is whole already does not round up to the next one.
        let whole = |length: f32| ((length * scale - 0.01).ceil() / scale).max(1.);
        Cell {
            width: whole(wide),
            height: whole(high),
        }
    }
}

impl Cell {
    pub fn fit(self, area: gpui::Size<Pixels>) -> Option<Grid> {
        let count = |length: Pixels, cell: f32, most: usize| {
            let count = (f32::from(length) / cell).floor();
            (count >= 1.).then_some((count as usize).min(most))
        };
        Some(Grid {
            cols: count(area.width, self.width, MOST.cols)?,
            rows: count(area.height, self.height, MOST.rows)?,
        })
    }
}

/// Text that starts at its own column. One wide character ends the even spacing.
struct Chunk {
    column: usize,
    text: SharedString,
    runs: Vec<TextRun>,
}

struct Fill {
    column: usize,
    columns: usize,
    color: u32,
}

#[derive(Default)]
struct Line {
    fills: Vec<Fill>,
    chunks: Vec<Chunk>,
}

struct Cursor {
    row: usize,
    column: usize,
    columns: usize,
    shape: CursorShape,
    under: Option<SharedString>,
}

/// The cells ready to draw. Built once for each change of the terminal.
pub(super) struct Painted {
    pub look: Look,
    lines: Vec<Line>,
    cursor: Option<Cursor>,
}

fn width(c: char) -> usize {
    c.width().unwrap_or(0)
}

fn run(look: &Look, style: &Style, len: usize) -> TextRun {
    let ink: Hsla = rgb(hex(style.foreground)).into();
    TextRun {
        len,
        font: Font {
            weight: if style.bold {
                FontWeight::BOLD
            } else {
                look.font.weight
            },
            style: if style.italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            ..look.font.clone()
        },
        color: ink,
        background_color: None,
        underline: style.underline.then_some(UnderlineStyle {
            color: Some(ink),
            thickness: px(1.),
            wavy: false,
        }),
        strikethrough: style.strikethrough.then_some(StrikethroughStyle {
            color: Some(ink),
            thickness: px(1.),
        }),
    }
}

fn line(row: &Row, look: &Look) -> Line {
    let mut line = Line::default();
    let (mut start, mut column) = (0, 0);
    let mut open: Option<(usize, String, Vec<TextRun>)> = None;
    let close = |(column, text, runs): (usize, String, Vec<TextRun>)| Chunk {
        column,
        text: text.into(),
        runs,
    };
    for span in &row.spans {
        let text = row.text.get(start..start + span.len).unwrap_or_default();
        start += span.len;
        let from = column;
        let style = run(look, &span.style, 0);
        let mut fresh = true;
        for c in text.chars() {
            let wide = width(c);
            if wide > 1 {
                line.chunks.extend(open.take().map(close));
            }
            let (_, text, runs) = open.get_or_insert_with(|| (column, String::new(), vec![]));
            text.push(c);
            match runs.last_mut() {
                Some(run) if !fresh => run.len += c.len_utf8(),
                _ => runs.push(TextRun {
                    len: c.len_utf8(),
                    ..style.clone()
                }),
            }
            fresh = false;
            if wide > 1 {
                line.chunks.extend(open.take().map(close));
            }
            column += wide;
        }
        if let Some(background) = span.style.background {
            line.fills.push(Fill {
                column: from,
                columns: column - from,
                color: hex(background),
            });
        }
    }
    line.chunks.extend(open.take().map(close));
    line
}

impl Painted {
    pub fn new(
        look: Look,
        (rows, cursor): (Vec<Row>, Option<(usize, usize)>),
        shape: CursorShape,
    ) -> Self {
        let cursor = cursor.map(|(row, column)| {
            let mut at = 0;
            let under = rows.get(row).and_then(|row| {
                row.text.chars().find(|c| {
                    let here = at + width(*c) > column;
                    if !here {
                        at += width(*c);
                    }
                    here
                })
            });
            Cursor {
                row,
                column: if under.is_some() { at } else { column },
                columns: under.map_or(1, width).max(1),
                shape,
                under: under
                    .filter(|c| !c.is_whitespace())
                    .map(|c| c.to_string().into()),
            }
        });
        Self {
            lines: rows.iter().map(|row| line(row, &look)).collect(),
            cursor,
            look,
        }
    }

    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let cell = self.look.cell(window);
        let (size_, step) = (px(self.look.size), Some(px(cell.width)));
        let high = px(cell.height);
        let at = |row: usize, column: usize| {
            bounds.origin + point(px(column as f32 * cell.width), px(row as f32 * cell.height))
        };
        for (row, line) in self.lines.iter().enumerate() {
            for part in &line.fills {
                let area = size(px(part.columns as f32 * cell.width), high);
                window.paint_quad(fill(
                    Bounds::new(at(row, part.column), area),
                    rgb(part.color),
                ));
            }
            for chunk in &line.chunks {
                let text =
                    window
                        .text_system()
                        .shape_line(chunk.text.clone(), size_, &chunk.runs, step);
                let origin = at(row, chunk.column);
                let _ = text.paint(origin, high, TextAlign::Left, None, window, cx);
            }
        }
        let Some(cursor) = &self.cursor else { return };
        let origin = at(cursor.row, cursor.column);
        let wide = px(cursor.columns as f32 * cell.width);
        let area = match cursor.shape {
            CursorShape::Block => Bounds::new(origin, size(wide, high)),
            CursorShape::Bar => Bounds::new(origin, size(px(1.), high)),
            CursorShape::Underline => {
                Bounds::new(origin + point(px(0.), high - px(1.)), size(wide, px(1.)))
            }
        };
        window.paint_quad(fill(area, rgb(self.look.cursor)));
        if let (CursorShape::Block, Some(under)) = (cursor.shape, &cursor.under) {
            let ink = TextRun {
                len: under.len(),
                font: self.look.font.clone(),
                color: rgb(hex(self.look.palette.background)).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let text = window
                .text_system()
                .shape_line(under.clone(), size_, &[ink], None);
            let _ = text.paint(origin, high, TextAlign::Left, None, window, cx);
        }
    }
}
