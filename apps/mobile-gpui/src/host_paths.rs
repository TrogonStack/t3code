//! Folder paths on another machine, typed and browsed as in `projects.ts` and `path.ts`.
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

fn drive(path: &str) -> bool {
    let mut chars = path.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.next() == Some(':')
        && chars.next().is_none_or(|c| matches!(c, '/' | '\\'))
}

pub fn windows(path: &str) -> bool {
    drive(path) || path.starts_with(r"\\")
}

pub fn relative(path: &str) -> bool {
    matches!(path, "." | "..")
        || [r"./", r"../", r".\", r"..\"]
            .iter()
            .any(|start| path.starts_with(start))
}

fn separator(path: &str) -> char {
    if windows(path) || (!path.starts_with('/') && path.contains('\\')) {
        '\\'
    } else {
        '/'
    }
}

fn divides(path: &str) -> impl Fn(char) -> bool + use<> {
    let unix = path.starts_with('/');
    move |c| c == '/' || (!unix && c == '\\')
}

/// The part of the path a listing answers for, up to and with its last separator.
fn directory(path: &str) -> &str {
    path.rfind(divides(path)).map_or(path, |at| &path[..=at])
}

fn collapse(path: &str, on_windows: bool) -> String {
    if !on_windows && path.starts_with("//") {
        format!("/{}", path.trim_start_matches('/'))
    } else {
        path.to_owned()
    }
}

struct Absolute {
    root: String,
    separator: char,
    segments: Vec<String>,
}

fn split(path: &str) -> Option<Absolute> {
    let segments = |rest: &str, either: bool| -> Vec<String> {
        rest.split(|c| c == '/' || (either && c == '\\'))
            .filter(|segment| !segment.is_empty())
            .map(String::from)
            .collect()
    };
    if drive(path) {
        return Some(Absolute {
            root: format!(r"{}\", &path[..2]),
            separator: '\\',
            segments: segments(&path[2..], true),
        });
    }
    let shared = path.starts_with(r"\\");
    if shared || path.starts_with("//") {
        let separator = if shared { '\\' } else { '/' };
        let mut parts = segments(path, shared).into_iter();
        let (server, share) = (parts.next()?, parts.next()?);
        return Some(Absolute {
            root: format!("{separator}{separator}{server}{separator}{share}{separator}"),
            separator,
            segments: parts.collect(),
        });
    }
    path.starts_with('/').then(|| Absolute {
        root: "/".into(),
        separator: '/',
        segments: segments(path, false),
    })
}

fn normalize(path: &str) -> String {
    let path = path.trim();
    if drive(path) && path.len() <= 3 {
        return format!(r"{}\", &path[..2]);
    }
    match path.trim_end_matches(divides(path)) {
        "" => path.to_owned(),
        kept => kept.to_owned(),
    }
}

fn parent(path: &str) -> Option<String> {
    let path = normalize(path);
    if let Some(mut absolute) = split(&path) {
        absolute.segments.pop()?;
        let mut up = absolute.root;
        for segment in absolute.segments {
            up.push_str(&segment);
            up.push(absolute.separator);
        }
        return Some(up);
    }
    let at = path.rfind(divides(&path))?;
    Some(path[..=at].to_owned())
}

fn ends_open(path: &str) -> bool {
    path.ends_with(divides(path))
}

/// What a typed path asks the folder list for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// Empty while the text names no folder to look in.
    pub directory: String,
    pub filter: String,
    pub parent: Option<String>,
}

pub fn query(typed: &str, on_windows: bool) -> Query {
    let path = if typed.len() == 2 && drive(typed) {
        format!(r"{typed}\")
    } else {
        collapse(typed, on_windows)
    };
    let browses = (relative(&path) && !matches!(path.as_str(), "." | ".."))
        || path.starts_with('/')
        || path.starts_with("~/")
        || (on_windows && windows(&path));
    if !browses {
        return Query::default();
    }
    let directory = directory(&path).to_owned();
    let open = ends_open(&path);
    Query {
        parent: open.then(|| parent(&directory)).flatten(),
        filter: if open {
            String::new()
        } else {
            path[directory.len()..].to_owned()
        },
        directory,
    }
}

pub fn inside(directory: &str, name: &str) -> String {
    format!("{directory}{name}{}", separator(directory))
}

fn open_folder(path: &str) -> String {
    let path = path.trim();
    if path.is_empty() || ends_open(path) {
        path.to_owned()
    } else {
        format!("{path}{}", separator(path))
    }
}

/// The folder the browser starts in, given the one the environment adds projects to.
pub fn start(base: &str) -> String {
    let base = base.trim();
    if base.is_empty() || relative(base) {
        "~/".into()
    } else if base.starts_with(['~', '/']) || windows(base) {
        open_folder(base)
    } else {
        open_folder(&format!("~/{base}"))
    }
}

/// The path to send, or the wording for why it cannot be used.
pub fn resolve(typed: &str, on_windows: bool) -> Result<String, &'static str> {
    let path = collapse(typed.trim(), on_windows);
    if path.is_empty() {
        return Err("Enter a project path.");
    }
    if windows(&path) && !on_windows {
        return Err("Windows-style paths are only supported on Windows environments.");
    }
    if relative(&path) {
        return Err("Relative paths require an active project in this environment.");
    }
    let path = normalize(&path);
    let home = path.strip_prefix("~/");
    let absolute = match home {
        Some(rest) => Some(Absolute {
            root: "~/".into(),
            separator: '/',
            segments: rest
                .split('/')
                .filter(|segment| !segment.is_empty())
                .map(String::from)
                .collect(),
        }),
        None => split(&path),
    };
    let Some(absolute) = absolute.filter(|path| {
        path.segments
            .iter()
            .any(|segment| matches!(segment.as_str(), "." | ".."))
    }) else {
        return Ok(path);
    };
    let mut kept: Vec<String> = Vec::new();
    for segment in absolute.segments {
        match segment.as_str() {
            "." => {}
            ".." if kept.last().is_some_and(|last| last != "..") => {
                kept.pop();
            }
            ".." if home.is_none() => {}
            _ => kept.push(segment),
        }
    }
    Ok(normalize(&format!(
        "{}{}",
        absolute.root,
        kept.join(&absolute.separator.to_string())
    )))
}

fn is_folder(path: &str) -> bool {
    path.starts_with('/') || path.starts_with("~/") || windows(path)
}

/// What the folder box holds after an edit. Finder and Explorer copy a path quoted or escaped for
/// a shell, and a whole path pasted after the text already there replaces it.
pub fn pasted(previous: &str, next: &str) -> String {
    static QUOTED_AT_END: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            r#"(?:'((?:[^']|'\\'')+)'|"([a-zA-Z]:[^"]*|\\\\[^"]*)"|"((?:[^"\\]|\\[\s\S])+)")\s*$"#,
        )
        .ok()
    });
    static ESCAPE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r#"\\([\s'"\\()\[\]{}<>|&;$`!*?#~^=])"#).ok());
    static QUOTED_ESCAPE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r#"\\(["\\$`])"#).ok());
    let plain = |escape: &Option<Regex>, text: &str| match escape {
        Some(escape) => escape.replace_all(text, "$1").into_owned(),
        None => text.to_owned(),
    };

    let typing = match next.strip_prefix(previous) {
        Some(added) => added.chars().count() == 1,
        None => previous.starts_with(next),
    };
    if typing {
        return next.to_owned();
    }
    let quoted = QUOTED_AT_END
        .as_ref()
        .and_then(|quoted| quoted.captures(next))
        .filter(|found| {
            found
                .get(0)
                .is_some_and(|all| previous.starts_with(next[..all.start()].trim_end()))
        });
    if let Some(found) = quoted {
        let path = if let Some(single) = found.get(1) {
            single.as_str().replace(r"'\''", "'")
        } else if let Some(drive) = found.get(2) {
            drive.as_str().to_owned()
        } else {
            plain(
                &QUOTED_ESCAPE,
                found.get(3).map_or("", |path| path.as_str()),
            )
        };
        if is_folder(&path) {
            return path;
        }
    }
    let path = next
        .strip_prefix(previous)
        .filter(|_| previous.ends_with(['/', '\\']))
        .unwrap_or(next);
    if !is_folder(path) {
        next.to_owned()
    } else if windows(path) {
        path.to_owned()
    } else {
        plain(&ESCAPE, path)
    }
}

fn score(name: &str, wanted: &str) -> Option<usize> {
    let (length, asked) = (name.chars().count(), wanted.chars().count());
    let penalty = length.saturating_sub(asked).min(64);
    if name == wanted {
        return Some(0);
    }
    if name.starts_with(wanted) {
        return Some(1000 + penalty);
    }
    let at = |byte: usize| name[..byte].chars().count();
    let boundary = [' ', '-', '_', '.']
        .iter()
        .filter_map(|mark| name.find(&format!("{mark}{wanted}")))
        .min();
    if let Some(found) = boundary {
        return Some(2000 + (at(found) + 1) * 2 + penalty);
    }
    if let Some(found) = name.find(wanted) {
        return Some(3000 + at(found) * 2 + penalty);
    }
    let mut left = wanted.chars().peekable();
    let (mut first, mut last, mut gaps) = (None, 0, 0);
    for (index, c) in name.chars().enumerate() {
        if left.next_if_eq(&c).is_none() {
            continue;
        }
        if first.is_none() {
            first = Some(index);
        } else {
            gaps += index - last - 1;
        }
        last = index;
        if left.peek().is_none() {
            let first = first?;
            let span = last - first + 1 - asked;
            return Some(4000 + first * 2 + gaps * 3 + span + penalty);
        }
    }
    None
}

/// The folders matching what was typed, best match first. Hidden ones need a typed dot.
pub fn rank<'a>(names: &'a [String], filter: &str) -> Vec<&'a str> {
    let clean = |text: &str| text.nfc().collect::<String>().to_lowercase();
    let wanted = clean(filter);
    let mut found: Vec<_> = names
        .iter()
        .filter(|name| filter.starts_with('.') || !name.starts_with('.'))
        .filter_map(|name| {
            let score = if wanted.is_empty() {
                0
            } else {
                score(&clean(name), &wanted)?
            };
            Some((score, name.as_str()))
        })
        .collect();
    found.sort_by_key(|(score, _)| *score);
    found.into_iter().map(|(_, name)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browsing_follows_the_typed_path_up_and_down() {
        let typed = query("~/code/ap", false);
        assert_eq!(
            (typed.directory.as_str(), typed.filter.as_str()),
            ("~/code/", "ap")
        );
        assert_eq!(typed.parent, None);
        assert_eq!(query("~/code/", false).parent.as_deref(), Some("~/"));
        assert_eq!(query("/", false).parent, None);
        assert_eq!(query("//srv/a/", false).parent.as_deref(), Some("/srv/"));
        assert_eq!(
            query(r"C:\Users\me\", true).parent.as_deref(),
            Some(r"C:\Users\")
        );
        assert_eq!(query("C:", true).directory, r"C:\");
        assert_eq!(query("projects", false), Query::default());
        assert_eq!(inside(r"C:\Users\", "me"), r"C:\Users\me\");
        assert_eq!(start("work"), "~/work/");

        assert_eq!(resolve(" /a/b/../c/ ", false).as_deref(), Ok("/a/c"));
        assert_eq!(resolve("~/../x", false).as_deref(), Ok("~/../x"));
        assert!(resolve(r"C:\x", false).is_err());
        assert!(resolve("./x", false).is_err());
    }

    #[test]
    fn folders_rank_by_match_and_keep_hidden_ones_back() {
        let names = ["my-app", "snapper", "app", ".apps", "apple", "zebra"].map(String::from);
        assert_eq!(rank(&names, "app"), ["app", "apple", "my-app", "snapper"]);
        assert_eq!(rank(&names, ".a"), [".apps"]);
        assert_eq!(
            rank(&names, ""),
            ["my-app", "snapper", "app", "apple", "zebra"]
        );
    }

    #[test]
    fn a_pasted_path_replaces_the_box_and_a_typed_one_stays() {
        for (previous, next, kept) in [
            ("", "'/Users/me/Monarch Money'", "/Users/me/Monarch Money"),
            ("", r"/Users/me/Bob\'s\ Stuff", "/Users/me/Bob's Stuff"),
            ("", r#""C:\Users\me\My Code""#, r"C:\Users\me\My Code"),
            ("~/", "~/'/Users/me/My Code'", "/Users/me/My Code"),
            ("/Users/me", "/Users/me/", "/Users/me/"),
            ("/Users/me/", "/Users/me", "/Users/me"),
            ("", r"C:\Users\me\code", r"C:\Users\me\code"),
        ] {
            assert_eq!(pasted(previous, next), kept);
        }
        let typed = "'/Users/me/My Code'";
        let held = typed.chars().fold(String::new(), |held, c| {
            pasted(&held, &format!("{held}{c}"))
        });
        assert_eq!(held, typed);
    }
}
