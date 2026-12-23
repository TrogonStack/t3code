use super::App;
use gpui::{Context, FontStyle, FontWeight, HighlightStyle, StyledText, rgb};
use std::{cell::RefCell, ops::Range, rc::Rc, sync::Mutex};

include!(concat!(env!("OUT_DIR"), "/source_styles.rs"));

unsafe extern "C" {
    fn t3_highlights_tokenize(
        source: *const u8,
        len: usize,
        language: u8,
        result: *mut *const u32,
    ) -> i64;
}

fn lexer(path: &str) -> u8 {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let ext = name.rsplit('.').next().unwrap_or_default();
    match ext {
        "luau" => language("lua"),
        "xsl" | "xslt" => language("xml"),
        "cu" | "cuh" => language("cuda"),
        "nasm" => language("asm"),
        _ => language(ext),
    }
}

fn records(id: u8, text: &str) -> Vec<u32> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut ptr = std::ptr::null();
    // The shared mobile lexer owns one buffer. Copy it before another worker reuses it.
    unsafe {
        let count = t3_highlights_tokenize(text.as_ptr(), text.len(), id, &mut ptr);
        if count <= 0 || ptr.is_null() {
            return vec![];
        }
        std::slice::from_raw_parts(ptr, count as usize).to_owned()
    }
}

pub(in crate::app) type Span = (Range<usize>, usize);

/// The colors mobile's native markdown fences use, by lexer token.
fn fence_color(token: usize, light: bool) -> Option<u32> {
    let (on_light, on_dark) = match token {
        1..=3 | 6 | 7 | 24 | 29 | 30 | 42 | 43 | 66 => (0x0550ae, 0x79c0ff),
        4 | 5 => (0x6e7781, 0x8b949e),
        8 | 23 | 55..=57 | 61 | 68 | 70 => (0x953800, 0xffa657),
        14..=16 => (0x8250df, 0xd2a8ff),
        17..=20 | 27 | 63 => (0xcf222e, 0xff7b72),
        44..=48 | 65 => (0x0a3069, 0xa5d6ff),
        41 | 49 | 51 | 67 => (0x116329, 0x7ee787),
        _ => return None,
    };
    Some(if light { on_light } else { on_dark })
}

/// Fences mobile's markdown view colors itself; every other language takes the editor theme.
fn native_fence(language: &str) -> bool {
    matches!(
        language,
        "bash"
            | "c"
            | "css"
            | "go"
            | "golang"
            | "html"
            | "java"
            | "javascript"
            | "js"
            | "json"
            | "jsx"
            | "markdown"
            | "md"
            | "py"
            | "python"
            | "rs"
            | "rust"
            | "sh"
            | "shell"
            | "ts"
            | "tsx"
            | "typescript"
            | "yaml"
            | "yml"
            | "zsh"
    )
}

fn spans(id: u8, text: &str) -> Vec<Span> {
    let mut spans = vec![];
    let words = records(id, text);
    let mut chars = text.chars();
    let (mut offset, mut utf16, mut line_start, mut line_span) = (0, 0, 0, 0);
    for pair in words.as_chunks::<2>().0 {
        let end = pair[0] as usize;
        let start = offset;
        while utf16 < end {
            let Some(ch) = chars.next() else {
                return spans;
            };
            utf16 += ch.len_utf16();
            offset += ch.len_utf8();
        }
        if pair[1] == u32::MAX {
            line_start = utf16;
            line_span = spans.len();
        } else if end.saturating_sub(line_start) > 1000 {
            // Mobile keeps long minified lines plain.
            spans.truncate(line_span);
        } else if offset > start && utf16 == end {
            spans.push((start..offset, pair[1] as usize));
        }
    }
    spans
}

/// The lexer tokens of a file's text. Slow for a long text, so call it off the main thread.
pub(in crate::app) fn tokens(path: &str, text: &str) -> Vec<Span> {
    match lexer(path) {
        0 => vec![],
        _ if text.is_empty() => vec![],
        id => spans(id, text),
    }
}

#[derive(Default)]
pub(in crate::app) struct Source(RefCell<Option<Cache>>);

struct Cache {
    lexer: u8,
    text: String,
    spans: Rc<RefCell<Vec<Span>>>,
    _worker: gpui::Task<()>,
}

/// The color of a token, and flags for italic (1) and bold (2).
pub(in crate::app) fn paint(token: usize, light: bool) -> Option<(u32, u8)> {
    let theme = if light { LIGHT } else { DARK };
    theme.get(token).copied()
}

pub(in crate::app) fn token_style(token: usize, light: bool) -> Option<HighlightStyle> {
    let (color, flags) = paint(token, light)?;
    Some(HighlightStyle {
        color: Some(rgb(color).into()),
        font_style: (flags & 1 != 0).then_some(FontStyle::Italic),
        font_weight: (flags & 2 != 0).then_some(FontWeight::BOLD),
        ..Default::default()
    })
}

impl Source {
    pub(in crate::app) fn highlight(
        &self,
        path: &str,
        text: String,
        light: bool,
        cx: &Context<App>,
    ) -> StyledText {
        self.styled(path, text, cx, |token| token_style(token, light))
    }

    pub(in crate::app) fn fence(
        &self,
        language: &str,
        text: String,
        light: bool,
        cx: &Context<App>,
    ) -> StyledText {
        let language = language.trim().to_lowercase();
        if !native_fence(&language) {
            return self.highlight(&language, text, light, cx);
        }
        self.styled(&language, text, cx, |token| {
            Some(HighlightStyle {
                color: Some(rgb(fence_color(token, light)?).into()),
                ..Default::default()
            })
        })
    }

    fn styled(
        &self,
        path: &str,
        text: String,
        cx: &Context<App>,
        style: impl Fn(usize) -> Option<HighlightStyle>,
    ) -> StyledText {
        let id = lexer(path);
        if id == 0 || text.is_empty() {
            return StyledText::new(text);
        }
        let mut cache = self.0.borrow_mut();
        if let Some(entry) = cache.as_ref().filter(|e| e.lexer == id && e.text == text) {
            return StyledText::new(text).with_highlights(
                entry
                    .spans
                    .borrow()
                    .iter()
                    .filter_map(|(range, token)| Some((range.clone(), style(*token)?))),
            );
        }
        let source = text.clone();
        let output = Rc::new(RefCell::new(Vec::new()));
        let slot = output.clone();
        let worker = cx.spawn(async move |this, cx| {
            let runs = cx
                .background_executor()
                .spawn(async move { spans(id, &source) })
                .await;
            *slot.borrow_mut() = runs;
            let _ = this.update(cx, |_, cx| cx.notify());
        });
        *cache = Some(Cache {
            lexer: id,
            text: text.clone(),
            spans: output,
            _worker: worker,
        });
        StyledText::new(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_token_ranges_follow_utf16_and_skip_minified_lines() {
        let rust = lexer("demo.RS");
        assert_eq!(rust, language("rust"));
        assert_ne!(rust, 0);
        assert_eq!(lexer("demo.tsx"), language("tsx"));
        assert_eq!(lexer("a.unknownext"), 0);
        let text = format!("let value = \"😀\";\n{}\nfn café() {{}}", "x".repeat(1001));
        let runs = spans(rust, &text);
        assert!(runs.iter().all(|(r, token)| text.get(r.clone()).is_some()
            && *token < DARK.len()
            && *token < LIGHT.len()));
        assert!(
            runs.iter()
                .any(|(r, token)| text[r.clone()].trim() == "fn" && *token == 19)
        );
        assert!(!runs.iter().any(|(r, _)| text[r.clone()].contains("xxx")));
    }
}
