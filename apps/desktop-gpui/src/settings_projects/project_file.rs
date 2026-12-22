use serde_json::Value;

/// The action icons (`ProjectScriptIcon`), in the editor's order, with their labels.
pub const SCRIPT_ICONS: [(&str, &str); 6] = [
    ("play", "Play"),
    ("test", "Test"),
    ("lint", "Lint"),
    ("configure", "Configure"),
    ("build", "Build"),
    ("debug", "Debug"),
];

pub(super) fn parse_project_file(contents: &str) -> Option<Value> {
    use regex::{Captures, Regex};
    use std::sync::LazyLock;

    // Match string literals first so comments and trailing commas in commands stay intact.
    static COMMENTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"("(?:[^"\\]|\\.)*")|//[^\r\n]*|/\*[\s\S]*?\*/"#).unwrap());
    static TRAILING_COMMAS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"("(?:[^"\\]|\\.)*")|([\[{][\t\r\n ]*,)|,([\t\r\n ]*[}\]])"#).unwrap()
    });
    let json = COMMENTS.replace_all(
        contents.trim_start_matches('\u{feff}'),
        |captures: &Captures| {
            captures
                .get(1)
                .map_or(" ", |literal| literal.as_str())
                .to_owned()
        },
    );
    let json = TRAILING_COMMAS.replace_all(&json, |captures: &Captures| {
        captures
            .get(1)
            .or_else(|| captures.get(2))
            .or_else(|| captures.get(3))
            .unwrap()
            .as_str()
            .to_owned()
    });
    let file: Value = serde_json::from_str(&json).ok()?;
    let fields = file.as_object()?;
    let optional = |name, validate: fn(&Value) -> bool| fields.get(name).is_none_or(validate);
    let valid = optional("$schema", Value::is_string)
        && optional("iconPath", |value| valid_project_file_text(value, 512))
        && optional("defaultThreadEnvMode", |value| {
            matches!(value.as_str(), Some("local" | "worktree"))
        })
        && optional("worktreeSubmodules", |value| {
            matches!(value.as_str(), Some("recursive" | "top-level" | "none"))
        })
        && optional("ignoreRepositories", |value| {
            value
                .as_array()
                .is_some_and(|paths| paths.iter().all(Value::is_string))
        })
        && optional("worktreeLayout", |value| {
            valid_project_file_text(&value["create"], 4096)
                && value
                    .get("remove")
                    .is_none_or(|value| valid_project_file_text(value, 4096))
        })
        && optional("worktreeSparsePatternsPath", |value| {
            valid_project_file_text(value, 512)
        })
        && optional("scripts", |value| {
            value.as_array().is_some_and(|scripts| {
                scripts.len() <= 50 && scripts.iter().all(valid_project_file_script)
            })
        });
    valid.then_some(file)
}

fn valid_project_file_text(value: &Value, max_length: usize) -> bool {
    value.as_str().is_some_and(|text| {
        !text
            .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            .is_empty()
            && text.encode_utf16().count() <= max_length
    })
}

fn valid_project_file_script(value: &Value) -> bool {
    valid_project_file_text(&value["name"], usize::MAX)
        && valid_project_file_text(&value["command"], usize::MAX)
        && value
            .get("icon")
            .is_none_or(|icon| SCRIPT_ICONS.iter().any(|(id, _)| icon.as_str() == Some(id)))
        && value
            .get("previewUrl")
            .is_none_or(|url| valid_project_file_text(url, usize::MAX))
        && [
            "runOnWorktreeCreate",
            "runOnSettle",
            "stopOnSettle",
            "closeOnSuccess",
            "async",
            "autoOpenPreview",
        ]
        .into_iter()
        .all(|key| value.get(key).is_none_or(Value::is_boolean))
}

/// `defaultThreadEnvMode` from a settled, valid, complete file. Missing, truncated, and invalid
/// files have no workspace tier.
pub fn project_file_workspace(result: &Value) -> Option<String> {
    if result["exists"].as_bool() == Some(false) || result["truncated"].as_bool() == Some(true) {
        return None;
    }
    let file = parse_project_file(result.get("contents")?.as_str()?)?;
    match file.get("defaultThreadEnvMode").and_then(Value::as_str) {
        Some("local") => Some("local".to_owned()),
        Some("worktree") => Some("worktree".to_owned()),
        _ => None,
    }
}
