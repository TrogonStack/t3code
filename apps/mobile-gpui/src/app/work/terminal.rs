//! What a terminal would show for a command's raw output, after `packages/shared/src/terminalOutput.ts`.

use gpui::{HighlightStyle, SharedString, rgb};
use std::ops::Range;

/// Lines above this many from the end no longer move, whatever the cursor does.
const WINDOW: usize = 64;
const MAX_CHARS: usize = 64 * 1024;
const MAX_ESCAPE: usize = 64;
const MAX_SPANS: usize = 2000;

const DARK: [u32; 16] = [
    0x3b4048, 0xf47067, 0x57ab5a, 0xc69026, 0x539bf5, 0xb083f0, 0x39c5cf, 0xadbac7, 0x768390,
    0xff938a, 0x6bc46d, 0xdaaa3f, 0x6cb6ff, 0xdcbdfb, 0x56d4dd, 0xcdd9e5,
];
const LIGHT: [u32; 16] = [
    0x24292f, 0xcf222e, 0x116329, 0x7d4e00, 0x0550ae, 0x8250df, 0x1b7c83, 0x6e7781, 0x57606a,
    0xa40e26, 0x1a7f37, 0x633c01, 0x0969da, 0x6639ba, 0x3192aa, 0x8c959f,
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Color {
    Palette(u8),
    Rgb(u32),
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Pen {
    front: Option<Color>,
    back: Option<Color>,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    inverse: bool,
    strike: bool,
}

type Cell = (char, Pen);
pub type Shown = (SharedString, Vec<(Range<usize>, HighlightStyle)>);

#[derive(Default)]
pub struct Screen {
    lines: Vec<Vec<Cell>>,
    row: usize,
    col: usize,
    pen: Pen,
    saved: Option<(usize, usize, Pen)>,
    /// An escape sequence whose end has not arrived yet.
    pending: String,
    pub truncated: bool,
}

enum Escape {
    Control(char, Vec<u16>),
    Save,
    Restore,
    Up,
    Ignored,
}

/// The escape sequence at the start of `text` and its length, or None while it is incomplete.
fn escape(text: &str) -> Option<(Escape, usize)> {
    let mut chars = text.char_indices().skip(1);
    let (at, kind) = chars.next()?;
    let after = at + kind.len_utf8();
    Some(match kind {
        '[' => {
            let (end, last) = chars.find(|(_, c)| !matches!(c, ' '..='?'))?;
            if !matches!(last, '@'..='~') {
                return Some((Escape::Ignored, end));
            }
            let inside = text.get(after..end)?;
            let plain = inside
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b';' | b':'));
            if !plain {
                return Some((Escape::Ignored, end + 1));
            }
            let numbers = inside
                .split([';', ':'])
                .map(|number| number.parse().unwrap_or(0))
                .collect();
            (Escape::Control(last, numbers), end + 1)
        }
        ']' | 'P' | '^' | '_' | 'X' => {
            let (end, last) = chars.find(|(_, c)| matches!(c, '\u{7}' | '\u{1b}' | '\n'))?;
            match last {
                '\u{7}' => (Escape::Ignored, end + 1),
                '\u{1b}' if text.get(end + 1..)?.starts_with('\\') => (Escape::Ignored, end + 2),
                '\u{1b}' if text.len() == end + 1 => return None,
                _ => (Escape::Ignored, end),
            }
        }
        '7' => (Escape::Save, after),
        '8' => (Escape::Restore, after),
        'M' => (Escape::Up, after),
        ' '..='/' => {
            let (end, last) = chars.next()?;
            (Escape::Ignored, end + last.len_utf8())
        }
        '\n' | '\u{1b}' => (Escape::Ignored, at),
        _ => (Escape::Ignored, after),
    })
}

impl Pen {
    fn apply(&mut self, numbers: &[u16]) {
        let mut rest = numbers.iter().copied();
        while let Some(number) = rest.next() {
            match number {
                0 => *self = Self::default(),
                1 => self.bold = true,
                2 => self.dim = true,
                3 => self.italic = true,
                4 => self.underline = true,
                7 => self.inverse = true,
                9 => self.strike = true,
                22 => (self.bold, self.dim) = (false, false),
                23 => self.italic = false,
                24 => self.underline = false,
                27 => self.inverse = false,
                29 => self.strike = false,
                30..=37 => self.front = Some(Color::Palette((number - 30) as u8)),
                90..=97 => self.front = Some(Color::Palette((number - 82) as u8)),
                40..=47 => self.back = Some(Color::Palette((number - 40) as u8)),
                100..=107 => self.back = Some(Color::Palette((number - 92) as u8)),
                39 => self.front = None,
                49 => self.back = None,
                38 | 48 | 58 => {
                    let mut byte = || rest.next().map(|value| value.min(255) as u8);
                    let color = match byte() {
                        Some(5) => byte().map(Color::Palette),
                        Some(2) => {
                            let (r, g, b) = (byte(), byte(), byte());
                            r.zip(g)
                                .zip(b)
                                .map(|((r, g), b)| Color::Rgb(u32::from_be_bytes([0, r, g, b])))
                        }
                        _ => None,
                    };
                    match number {
                        38 if color.is_some() => self.front = color,
                        48 if color.is_some() => self.back = color,
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    fn style(self, palette: &[u32; 16]) -> HighlightStyle {
        let resolve = |color: Color| match color {
            Color::Rgb(color) => color,
            Color::Palette(index @ 0..=15) => palette[usize::from(index)],
            Color::Palette(index @ 232..) => (u32::from(index - 232) * 10 + 8) * 0x010101,
            Color::Palette(index) => {
                let index = u32::from(index - 16);
                let channel = |value: u32| if value == 0 { 0 } else { 55 + value * 40 };
                channel(index / 36) << 16 | channel(index / 6 % 6) << 8 | channel(index % 6)
            }
        };
        let (mut front, mut back) = (self.front.map(resolve), self.back.map(resolve));
        if self.inverse {
            (front, back) = (back, Some(front.unwrap_or(palette[7])));
        }
        // Badges like "PASS" on green assume a terminal's own palette, so keep their text readable.
        if let Some(back) = back
            && front.is_none_or(|front| contrast(front, back) < 3.)
        {
            front = Some(if luminance(back) > 0.3 {
                0x1f2328
            } else {
                0xffffff
            });
        }
        HighlightStyle {
            color: front.map(|color| rgb(color).into()),
            background_color: back.map(|color| rgb(color).into()),
            font_weight: self.bold.then_some(gpui::FontWeight::SEMIBOLD),
            font_style: self.italic.then_some(gpui::FontStyle::Italic),
            underline: self.underline.then(|| gpui::UnderlineStyle {
                thickness: gpui::px(1.),
                ..Default::default()
            }),
            strikethrough: self.strike.then(|| gpui::StrikethroughStyle {
                thickness: gpui::px(1.),
                ..Default::default()
            }),
            fade_out: self.dim.then_some(0.35),
        }
    }
}

fn luminance(color: u32) -> f32 {
    let [_, r, g, b] = color.to_be_bytes().map(|value| {
        let scaled = f32::from(value) / 255.;
        if scaled <= 0.03928 {
            scaled / 12.92
        } else {
            ((scaled + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl Screen {
    pub fn feed(&mut self, chunk: &str) {
        let mut input = std::mem::take(&mut self.pending);
        input.push_str(chunk);
        if self.lines.is_empty() {
            self.lines.push(Vec::new());
        }
        let mut rest = input.as_str();
        while let Some(char) = rest.chars().next() {
            if char != '\u{1b}' {
                self.put(char);
                rest = &rest[char.len_utf8()..];
                continue;
            }
            match escape(rest) {
                Some((escape, length)) => {
                    self.act(escape);
                    rest = rest.get(length..).unwrap_or_default();
                }
                None if rest.len() > MAX_ESCAPE => rest = &rest[1..],
                None => {
                    self.pending = rest.to_owned();
                    break;
                }
            }
        }
        self.trim();
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(Vec::is_empty)
    }

    fn top(&self) -> usize {
        self.lines.len().saturating_sub(WINDOW)
    }

    fn put(&mut self, char: char) {
        match char {
            '\n' => {
                self.row += 1;
                self.col = 0;
                if self.row >= self.lines.len() {
                    self.lines.push(Vec::new());
                }
            }
            '\r' => self.col = 0,
            '\u{8}' => self.col = self.col.saturating_sub(1),
            '\t' => self.write('\t'),
            char if char.is_control() => {}
            char => self.write(char),
        }
    }

    fn write(&mut self, char: char) {
        let line = &mut self.lines[self.row];
        if line.len() < self.col {
            line.resize(self.col, (' ', Pen::default()));
        }
        let cell = (char, self.pen);
        match line.get_mut(self.col) {
            Some(place) => *place = cell,
            None => line.push(cell),
        }
        self.col += 1;
    }

    fn act(&mut self, escape: Escape) {
        let (letter, numbers) = match escape {
            Escape::Ignored => return,
            Escape::Save => ('s', Vec::new()),
            Escape::Restore => ('u', Vec::new()),
            Escape::Up => ('A', Vec::new()),
            Escape::Control(letter, numbers) => (letter, numbers),
        };
        let first = usize::from(numbers.first().copied().unwrap_or(0));
        let steps = first.max(1);
        let (top, last) = (self.top(), self.lines.len() - 1);
        match letter {
            'm' => self.pen.apply(&numbers),
            'A' | 'F' => self.row = self.row.saturating_sub(steps).max(top),
            'B' | 'E' => self.row = (self.row + steps).min(last),
            'C' => self.col = (self.col + steps).min(MAX_CHARS / WINDOW),
            'D' => self.col = self.col.saturating_sub(steps),
            'G' => self.col = (steps - 1).min(MAX_CHARS / WINDOW),
            'H' | 'f' => {
                let col = usize::from(numbers.get(1).copied().unwrap_or(1)).max(1);
                self.row = (top + steps - 1).min(last);
                self.col = (col - 1).min(MAX_CHARS / WINDOW);
            }
            'K' => self.erase(first),
            'J' => match first {
                0 => {
                    self.erase(0);
                    self.lines.truncate(self.row + 1);
                }
                1 => {
                    self.lines[top..self.row].fill(Vec::new());
                    self.erase(1);
                }
                2 => self.lines[top..].fill(Vec::new()),
                3 if top > 0 => {
                    self.drop_lines(top);
                    self.truncated = true;
                }
                _ => {}
            },
            's' => self.saved = Some((self.row, self.col, self.pen)),
            'u' => {
                if let Some((row, col, pen)) = self.saved {
                    self.row = row.clamp(top, last);
                    (self.col, self.pen) = (col, pen);
                }
            }
            _ => {}
        }
        if matches!(letter, 'E' | 'F') {
            self.col = 0;
        }
    }

    fn erase(&mut self, part: usize) {
        let line = &mut self.lines[self.row];
        match part {
            0 => line.truncate(self.col),
            1 => {
                let end = (self.col + 1).min(line.len());
                line[..end].fill((' ', Pen::default()));
            }
            2 => line.clear(),
            _ => {}
        }
    }

    fn drop_lines(&mut self, count: usize) {
        self.lines.drain(..count);
        self.row = self.row.saturating_sub(count);
        if let Some((row, ..)) = &mut self.saved {
            *row = row.saturating_sub(count);
        }
    }

    fn trim(&mut self) {
        let mut over = (self.lines.iter().map(|line| line.len() + 1).sum::<usize>())
            .saturating_sub(MAX_CHARS + 1);
        if over == 0 {
            return;
        }
        self.truncated = true;
        let mut whole = 0;
        for line in &self.lines[..self.lines.len() - 1] {
            if over == 0 {
                break;
            }
            over = over.saturating_sub(line.len() + 1);
            whole += 1;
        }
        self.drop_lines(whole.min(self.row));
        if let [line] = self.lines.as_mut_slice() {
            let cut = over.min(line.len());
            line.drain(..cut);
            self.col = self.col.saturating_sub(cut);
        }
    }

    pub fn show(&self, light: bool) -> Shown {
        let palette = if light { &LIGHT } else { &DARK };
        let (mut text, mut spans) = (String::new(), Vec::<(Range<usize>, HighlightStyle)>::new());
        let mut open: Option<(usize, Pen)> = None;
        let mut close = |open: &mut Option<(usize, Pen)>, end: usize| {
            if let Some((start, pen)) = open.take()
                && spans.len() < MAX_SPANS
            {
                spans.push((start..end, pen.style(palette)));
            }
        };
        let end = self
            .lines
            .iter()
            .rposition(|line| !line.is_empty())
            .map_or(0, |last| last + 1);
        for (row, line) in self.lines[..end].iter().enumerate() {
            if row > 0 {
                close(&mut open, text.len());
                text.push('\n');
            }
            for (char, pen) in line {
                if open.is_none_or(|(_, last)| last != *pen) {
                    close(&mut open, text.len());
                    open = (*pen != Pen::default()).then_some((text.len(), *pen));
                }
                text.push(*char);
            }
        }
        close(&mut open, text.len());
        (text.into(), spans)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(chunks: &[&str]) -> String {
        let mut screen = Screen::default();
        for chunk in chunks {
            screen.feed(chunk);
        }
        screen.show(false).0.to_string()
    }

    #[test]
    fn redrawn_lines_replace_what_they_were() {
        assert_eq!(text(&["10%\r50%\r100%\ndone"]), "100%\ndone");
        assert_eq!(
            text(&["one\ntwo\nthree\u{1b}[2A\r\u{1b}[2KONE\u{1b}[1B\rTWO"]),
            "ONE\nTWO\nthree"
        );
        assert_eq!(text(&["abc\u{1b}[", "2Dx\u{1b}[K"]), "ax");
        assert_eq!(text(&["\u{1b}]0;title\u{7}ok\u{1b}[?25l"]), "ok");
        assert_eq!(text(&["a\u{1b}[2J\u{1b}[Hb"]), "b");
    }

    #[test]
    fn colors_cover_their_text_and_stay_readable() {
        let mut screen = Screen::default();
        screen.feed("é \u{1b}[1;31mbad\u{1b}[0m \u{1b}[42mPASS\u{1b}[m\u{1b}[38;5;196mred");
        let (text, spans) = screen.show(false);
        let parts: Vec<_> = spans
            .iter()
            .map(|(range, _)| &text[range.clone()])
            .collect();
        assert_eq!(parts, ["bad", "PASS", "red"]);
        assert_eq!(spans[0].1.color, Some(rgb(DARK[1]).into()));
        assert_eq!(spans[1].1.color, Some(rgb(0x1f2328).into()));
        assert_eq!(spans[2].1.color, Some(rgb(0xff0000).into()));
    }

    #[test]
    fn only_the_end_of_long_output_is_kept() {
        let mut screen = Screen::default();
        for line in 0..20_000 {
            screen.feed(&format!("line {line}\n"));
        }
        assert!(screen.truncated);
        let (text, _) = screen.show(true);
        assert!(text.len() <= MAX_CHARS && text.ends_with("line 19999"));
        let mut line = Screen::default();
        line.feed(&"x".repeat(MAX_CHARS * 2));
        assert_eq!(line.show(true).0.len(), MAX_CHARS);
    }
}
