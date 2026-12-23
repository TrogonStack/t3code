//! Names short enough for a chip beside the provider's icon.

const FAMILIES: [&str; 6] = ["Claude ", "GPT-", "GPT ", "Gemini ", "Muse ", "Grok "];
/// Words for a variant inside a family. Without the family's icon they name nothing.
const VARIANTS: [&str; 29] = [
    "pro",
    "flash",
    "mini",
    "max",
    "lite",
    "nano",
    "ultra",
    "plus",
    "fast",
    "turbo",
    "preview",
    "latest",
    "thinking",
    "reasoning",
    "build",
    "code",
    "image",
    "vision",
    "audio",
    "live",
    "custom",
    "tools",
    "exp",
    "experimental",
    "chat",
    "tts",
    "stt",
    "non",
    "transcribe",
];

pub fn short(name: &str, driver: &str) -> Option<String> {
    let bare = without_vendor(name);
    let short = without_family(bare, driver)
        .unwrap_or_else(|| if names_model(bare) { bare } else { name }.to_owned());
    (short != name).then_some(short)
}

fn without_vendor(name: &str) -> &str {
    let Some((vendor, rest)) = name.split_once(": ") else {
        return name;
    };
    let known = vendor.starts_with(|c: char| c.is_ascii_uppercase())
        && vendor.len() <= 25
        && vendor
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.&- ".contains(c));
    if known && rest.starts_with(|c: char| !c.is_whitespace()) {
        rest
    } else {
        name
    }
}

fn without_family(name: &str, driver: &str) -> Option<String> {
    let (family, rest) = FAMILIES
        .iter()
        .find_map(|family| Some((*family, name.strip_prefix(family)?.trim())))?;
    let native = match driver {
        "codex" => family.starts_with("GPT"),
        "claudeAgent" => family == "Claude ",
        "antigravity" => family == "Gemini ",
        "cursor" => family == "Grok ",
        "muse" => family == "Muse ",
        _ => false,
    };
    let keeps = if native {
        !words(rest).is_empty()
    } else {
        names_model(rest)
    };
    keeps.then(|| {
        if rest.contains(char::is_whitespace) {
            rest.to_owned()
        } else {
            rest.replace('-', " ")
        }
    })
}

fn names_model(text: &str) -> bool {
    words(text)
        .iter()
        .any(|word| !VARIANTS.contains(&word.to_lowercase().as_str()))
}

fn words(text: &str) -> Vec<String> {
    let mut plain = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('(') {
        let Some((_, after)) = after.split_once(')') else {
            break;
        };
        plain.push_str(before);
        plain.push(' ');
        rest = after;
    }
    plain.push_str(rest);
    plain
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|word| !word.is_empty() && !is_version(word))
        .map(str::to_owned)
        .collect()
}

fn is_version(word: &str) -> bool {
    let word = word.strip_prefix(['v', 'V']).unwrap_or(word);
    let word = word
        .strip_suffix(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(word);
    word.split('.')
        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::short;

    #[test]
    fn a_family_is_dropped_only_where_the_icon_or_the_rest_says_it() {
        for (name, driver, expected) in [
            ("Claude Opus 4.8", "claudeAgent", Some("Opus 4.8")),
            ("Claude Opus 4.8", "opencode", Some("Opus 4.8")),
            ("GPT-5.6-Codex", "codex", Some("5.6 Codex")),
            ("GPT-5.6", "codex", None),
            ("Gemini 3 Pro", "opencode", None),
            ("Gemini 3 Pro", "antigravity", Some("3 Pro")),
            ("OpenAI: GPT-5.6", "opencode", Some("GPT-5.6")),
            ("Grok Code", "cursor", Some("Code")),
            ("Grok Code", "opencode", None),
            ("Z.AI: GLM 5 (free)", "opencode", Some("GLM 5 (free)")),
            ("Big Pickle", "opencode", None),
        ] {
            assert_eq!(short(name, driver).as_deref(), expected, "{name} {driver}");
        }
    }
}
