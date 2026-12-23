use super::Value;

pub fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

pub fn clip(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let end = text.floor_char_boundary(limit);
    format!("{}\n…", text.get(..end).unwrap_or_default())
}

/// Whitespace collapsed and cut to `limit` characters.
pub fn one_line(text: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    for word in text.split_whitespace() {
        if count > 0 {
            out.push(' ');
            count += 1;
        }
        for c in word.chars() {
            if count >= limit {
                out.push('…');
                return out;
            }
            out.push(c);
            count += 1;
        }
    }
    out
}

pub fn title_case(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Labels some providers end with "complete" read better without it.
pub fn clean(text: &str) -> &str {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    for end in [" completed", " complete"] {
        if lower.len() == text.len() && lower.ends_with(end) {
            return text.get(..text.len() - end.len()).unwrap_or(text).trim();
        }
    }
    text
}

pub fn lines(value: &Value, by: &str) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(rows) => rows
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(by),
        _ => String::new(),
    }
}

pub fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// Whether the text is one JSON value, or several apart by lines.
pub fn is_json(text: &str) -> bool {
    let parses = |text: &str| serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok();
    let text = text.trim();
    if text.is_empty() {
        return false;
    }
    let nested = |part: &str| part.starts_with(['{', '[']) && parses(part);
    parses(text)
        || text.contains("\n\n") && text.split("\n\n").all(parses)
        || text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .all(nested)
}

pub fn failure_text(output: &str) -> bool {
    static HINT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)file not found|no files found|enoent|no such file|commandnotfoundexception|command not found|is not recognized as the name of a cmdlet|a parameter cannot be found that matches parameter name|cannot find path[^\n]*because it does not exist|the term '[^\n]*is not recognized|exit(?:ed)? with exit code [1-9]\d*\b|exit code[ :\t]+[1-9]\d*\b").unwrap()
    });
    let end = output.floor_char_boundary(32_768);
    HINT.is_match(output.get(..end).unwrap_or_default())
}

/// Up to eight distinct file paths a tool call names, whatever the provider calls the field.
pub fn paths(item: &Value) -> Vec<String> {
    fn walk(value: &Value, depth: usize, out: &mut Vec<String>) {
        if depth > 4 || out.len() >= 8 {
            return;
        }
        if let Value::Array(rows) = value {
            rows.iter().for_each(|row| walk(row, depth + 1, out));
            return;
        }
        for key in [
            "path",
            "filePath",
            "file_path",
            "relativePath",
            "filename",
            "fileName",
            "newPath",
            "oldPath",
        ] {
            if let Some(path) = value[key].as_str().map(str::trim)
                && !path.is_empty()
                && out.len() < 8
                && !out.iter().any(|seen| seen == path)
            {
                out.push(path.to_owned());
            }
        }
        for key in [
            "locations",
            "item",
            "input",
            "result",
            "rawInput",
            "data",
            "changes",
        ] {
            if value[key].is_object() || value[key].is_array() {
                walk(&value[key], depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(path) = item["viewedImagePath"].as_str() {
        out.push(path.to_owned());
    }
    walk(item, 0, &mut out);
    out
}
