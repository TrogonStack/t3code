use crate::composer_context::refs;

/// The longest text that a link may carry.
const LONGEST: usize = 8000;

/// Characters that a model reads and a person who reviews the text does not see.
fn hidden(c: char) -> bool {
    matches!(c as u32,
        0..=8 | 0xB | 0xC | 0xE..=0x1F | 0x7F..=0x9F | 0xAD | 0x34F | 0x61C | 0x115F | 0x1160
        | 0x17B4 | 0x17B5 | 0x180B..=0x180F | 0x200B | 0x200C | 0x200E | 0x200F
        | 0x202A..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0D | 0xFEFF | 0xFFA0
        | 0xFFF0..=0xFFFB | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

fn emoji(c: Option<&char>) -> bool {
    c.is_some_and(|c| matches!(*c as u32, 0x1F000..=0x1FAFF | 0x2190..=0x2BFF | 0xFE0F))
}

/// A link that opens a new thread with this text in its composer.
pub(super) fn link(text: &str) -> Option<String> {
    let mut plain = String::with_capacity(text.len());
    let mut end = 0;
    for found in refs(text) {
        plain.push_str(&text[end..found.range.start]);
        plain.push_str(found.label);
        end = found.range.end;
    }
    plain.push_str(&text[end..]);
    if plain.encode_utf16().count() > LONGEST {
        return None;
    }
    let seen: Vec<char> = plain
        .replace("\r\n", "\n")
        .replace(['\r', '\u{2028}', '\u{2029}'], "\n")
        .chars()
        .filter(|c| !hidden(*c))
        .collect();
    let joins = |at: usize| {
        at.checked_sub(1)
            .is_some_and(|before| emoji(seen.get(before)))
            && emoji(seen.get(at + 1))
    };
    let prompt: String = seen
        .iter()
        .enumerate()
        .filter(|(at, c)| **c != '\u{200D}' || joins(*at))
        .map(|(_, c)| *c)
        .collect();
    let prompt = prompt.trim_end();
    let blank = prompt.len() - prompt.trim_start().len();
    let start = prompt[..blank].rfind('\n').map_or(0, |at| at + 1);
    let prompt = &prompt[start..];
    (!prompt.is_empty())
        .then(|| url::Url::parse_with_params("https://app.t3.codes/new", [("prompt", prompt)]))?
        .ok()
        .map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_link_carries_only_what_its_reader_sees() {
        let link = |text: &str| super::link(text);
        assert_eq!(
            link("\n\n  a b\u{200B}\r\nc\u{E0041}  \n").as_deref(),
            Some("https://app.t3.codes/new?prompt=++a+b%0Ac")
        );
        assert_eq!(
            link("\u{1F469}\u{200D}\u{1F4BB}a\u{200D}b"),
            link("\u{1F469}\u{200D}\u{1F4BB}ab")
        );
        assert_ne!(
            link("\u{1F469}\u{200D}\u{1F4BB}"),
            link("\u{1F469}\u{1F4BB}")
        );
        assert_eq!(link("\u{200B}\n"), None);
        assert_eq!(link(&"a".repeat(LONGEST + 1)), None);
    }
}
