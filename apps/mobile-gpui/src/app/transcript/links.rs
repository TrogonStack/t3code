use gpui::{Image, ImageFormat};
use regex::Regex;
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, LazyLock},
};

include!(concat!(env!("OUT_DIR"), "/file_icons.rs"));

const VIDEO: [&str; 7] = ["avi", "m4v", "mkv", "mov", "mp4", "ogv", "webm"];
const ROOTS: &str = "Users|home|tmp|var|etc|opt|mnt|Volumes|private|root|usr|bin|sbin|lib|lib64|srv|dev|proc|sys|run|boot|media|workspace|workspaces";
const NAMED: &str = "Makefile|makefile|GNUmakefile|Dockerfile|Containerfile|Justfile|justfile|Rakefile|Gemfile|Procfile|Brewfile|Caddyfile|Vagrantfile|Jenkinsfile|Podfile|Fastfile|BUILD|WORKSPACE|LICENSE|LICENCE|COPYING|NOTICE|AUTHORS|CONTRIBUTORS|CHANGELOG|README|CODEOWNERS";
const NAME: &str = r"[\p{L}\p{M}\p{N}._$+()\[\]-]";
const PART: &str = r"[\p{L}\p{M}\p{N}._$+@()\[\]-]";

static POSITION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r":(\d+)(?::(\d+)|-(\d+))?$").unwrap());
static HASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^#L(\d+)(?:C(\d+)|-L?(\d+))?$").unwrap());
static SCHEME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9+.-]*:(.*)$").unwrap());
static ONLY_POSITION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d+(?::\d+|-\d+)?$").unwrap());
static DRIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z]:[\\/]").unwrap());
static ELIDED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[\\/])(?:\.{3,}|…)(?:[\\/]|$)").unwrap());
static ROOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("^/(?:{ROOTS})/")).unwrap());
static FILE_SHAPED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"(?:\.[A-Za-z0-9_-]+|(?:^|[\\/])(?:{NAMED}))$")).unwrap()
});
static RELATIVE: LazyLock<Regex> = LazyLock::new(|| {
    let name = r"[\p{L}\p{M}\p{N}_-]+(?::\d+(?::\d+|-\d+)?)?";
    Regex::new(&format!(
        r"^(?:(?:{PART}+(?: +{PART}+)*/)+(?:{PART}+(?: +{PART}+)*(?::\d+(?::\d+|-\d+)?)?)?|{NAME}+(?: +{NAME}+)*\.{name})$"
    ))
    .unwrap()
});
static INLINE: LazyLock<Regex> = LazyLock::new(|| {
    let position = r"(?::\d+(?::\d+|-\d+)?|#[Ll]\d+(?:[Cc]\d+|-[Ll]?\d+)?)";
    Regex::new(&format!(
        r"^(?:(?:\.{{1,2}}[\\/]|~[\\/]|/(?:{ROOTS})/|[A-Za-z]:[\\/])[^\s`]+|(?:{PART}+[\\/])+(?:{PART}+\.[A-Za-z0-9_-]+|(?:{NAMED})){position}?|{NAME}+\.[A-Za-z0-9_-]+{position})$"
    ))
    .unwrap()
});

#[derive(Clone)]
pub(super) struct Mark {
    pub image: Arc<Image>,
}

#[derive(Clone)]
pub(super) struct File {
    pub path: String,
    pub label: String,
    pub icon: &'static str,
    pub line: Option<u32>,
}

pub(super) fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let escaped = (byte == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(escaped.unwrap_or(byte));
        at += if escaped.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

fn basename(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}

fn windows(path: &str) -> bool {
    DRIVE.is_match(path) || path.starts_with("\\\\")
}

fn prefixed(path: &str) -> bool {
    ["~/", "./", "../"].iter().any(|p| path.starts_with(p))
}

fn looks_like_file(path: &str, position: bool) -> bool {
    if windows(path) || prefixed(path) {
        return true;
    }
    if path.starts_with('/') {
        return ROOTED.is_match(path) || position || FILE_SHAPED.is_match(path);
    }
    NAMED.split('|').any(|name| name == path)
        || RELATIVE.is_match(path)
        || path.contains('\\') && RELATIVE.is_match(&path.replace('\\', "/"))
}

/// The file a markdown destination names, or None when it opens elsewhere.
pub(super) fn file(destination: &str) -> Option<File> {
    let href = destination.trim_matches([' ', '\t', '\r', '\n']);
    let href = href
        .strip_prefix('<')
        .and_then(|href| href.strip_suffix('>'))
        .unwrap_or(href);
    if href.is_empty() || href.starts_with('#') || href.starts_with("//") {
        return None;
    }
    let href = href
        .strip_prefix("sandbox:")
        .filter(|path| path.starts_with('/') || windows(path))
        .unwrap_or(href);
    let local = href
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"));
    let (path, hash) = if local {
        let url = url::Url::parse(href).ok()?;
        let hash = url.fragment().map(|hash| format!("#{hash}"));
        (url.path().to_owned(), hash.unwrap_or_default())
    } else {
        if !windows(href)
            && let Some(rest) = SCHEME.captures(href).and_then(|found| found.get(1))
            && !ONLY_POSITION.is_match(rest.as_str())
        {
            return None;
        }
        let (path, hash) = href.split_at(href.find('#').unwrap_or(href.len()));
        (
            path.split('?').next().unwrap_or_default().to_owned(),
            hash.to_owned(),
        )
    };
    let path = decode(&path);
    let path = path
        .strip_prefix('/')
        .filter(|path| DRIVE.is_match(path))
        .unwrap_or(&path);
    let suffix = POSITION.captures(path);
    let bare = suffix
        .as_ref()
        .and_then(|found| path.get(..found.get(0)?.start()))
        .unwrap_or(path);
    if bare.is_empty()
        || ELIDED.is_match(bare)
        || !local && !looks_like_file(bare, suffix.is_some())
    {
        return None;
    }
    let position = suffix.or_else(|| HASH.captures(&hash));
    let number = |group: usize| -> Option<u32> {
        let value = position.as_ref()?.get(group)?.as_str().parse().ok()?;
        (value > 0).then_some(value)
    };
    let name = basename(bare);
    let label = match (number(1), number(2), number(3)) {
        (Some(line), _, Some(end)) if end > line => format!("{name} · L{line}–{end}"),
        (Some(line), Some(column), _) => format!("{name} · L{line}:C{column}"),
        (Some(line), ..) => format!("{name} · L{line}"),
        _ => name.to_owned(),
    };
    Some(File {
        path: bare.to_owned(),
        label,
        icon: icon(name),
        line: number(1),
    })
}

pub(super) fn inline_file(code: &str) -> Option<File> {
    let scheme = code
        .split_whitespace()
        .next()
        .is_some_and(|word| word.contains("://"));
    (!scheme && INLINE.is_match(code))
        .then(|| file(code))
        .flatten()
}

pub(super) fn icon(path: &str) -> &'static str {
    let name = POSITION.replace(basename(path), "").to_lowercase();
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    if extension.is_some_and(|extension| VIDEO.contains(&extension)) {
        return "video";
    }
    if let Some(icon) = icon_by_name(&name) {
        return icon;
    }
    if name.starts_with("tsconfig.") && name.ends_with(".json") {
        return "typescript";
    }
    name.match_indices('.')
        .find_map(|(at, _)| icon_by_extension(name.get(at + 1..)?))
        .unwrap_or("default")
}

pub(super) fn file_mark(icon: &str) -> Option<Mark> {
    static IMAGES: LazyLock<HashMap<&'static str, Arc<Image>>> = LazyLock::new(|| {
        FILE_ICONS
            .iter()
            .map(|(name, bytes)| {
                let image = Image::from_bytes(ImageFormat::Png, bytes.to_vec());
                (*name, Arc::new(image))
            })
            .collect()
    });
    let image = IMAGES.get(icon).or_else(|| IMAGES.get("default"))?.clone();
    Some(Mark { image })
}

fn tint(png: &[u8], color: u32) -> Option<Arc<Image>> {
    let mut raster = image::load_from_memory(png).ok()?.into_rgba8();
    let [_, red, green, blue] = color.to_be_bytes();
    for pixel in raster.pixels_mut() {
        pixel.0 = [red, green, blue, pixel.0[3]];
    }
    let mut out = std::io::Cursor::new(Vec::new());
    raster
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()
        .map(|()| Arc::new(Image::from_bytes(ImageFormat::Png, out.into_inner())))
}

/// The mark of something a chip refers to, in the color of the chip.
pub(super) fn chip_mark(look: &str, name: &str, color: u32) -> Option<Mark> {
    macro_rules! icon {
        ($name:literal) => {
            (
                $name,
                include_bytes!(concat!(
                    "../../../../mobile/assets/context-chip-icons/",
                    $name,
                    ".png"
                ))
                .as_slice(),
            )
        };
    }
    let (name, png) = match look {
        "file" | "mention" | "response" => return file_mark(icon(name)),
        "video" => icon!("film"),
        "terminal" => icon!("terminal"),
        "element" | "preview-annotation" => icon!("mouse-pointer-click"),
        "review-comment" | "citation" => icon!("message-circle"),
        "pull-request" | "pull-request-open" => icon!("git-pull-request-arrow"),
        "pull-request-draft" => icon!("git-pull-request-draft"),
        "pull-request-closed" => icon!("git-pull-request-closed"),
        "pull-request-merged" => icon!("git-merge"),
        "skill" => icon!("skill"),
        "thread" => icon!("messages-square"),
        "environment" => icon!("server"),
        "missing" => icon!("circle-dashed"),
        _ => icon!("image"),
    };
    tinted(name, png, Some(color))
}

fn tinted(name: &'static str, png: &[u8], color: Option<u32>) -> Option<Mark> {
    type Key = (&'static str, Option<u32>);
    thread_local! {
        static MARKS: RefCell<HashMap<Key, Arc<Image>>> = RefCell::default();
    }
    MARKS.with_borrow_mut(|marks| {
        if let Some(image) = marks.get(&(name, color)) {
            return Some(Mark {
                image: image.clone(),
            });
        }
        let image = match color {
            Some(color) => tint(png, color)?,
            None => Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec())),
        };
        marks.insert((name, color), image.clone());
        Some(Mark { image })
    })
}

/// The mark of a known code host, in the color of the link when the mark has none of its own.
pub(super) fn host_mark(host: &str, color: u32) -> Option<Mark> {
    macro_rules! icon {
        ($name:literal) => {
            include_bytes!(concat!(
                "../../../../mobile/assets/link-icons/",
                $name,
                ".png"
            ))
        };
    }
    let host = host.to_lowercase();
    let on = |domain: &str| {
        host.strip_suffix(domain)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    let (name, png, plain): (_, &[u8], _) = if on("github.com") {
        ("github", icon!("github"), true)
    } else if on("gitlab.com") {
        ("gitlab", icon!("gitlab"), false)
    } else if on("bitbucket.org") {
        ("bitbucket", icon!("bitbucket"), false)
    } else if on("codeberg.org") {
        ("forgejo", icon!("forgejo"), false)
    } else if on("git.cafe") {
        ("gitcafe", icon!("gitcafe"), false)
    } else {
        return None;
    };
    tinted(name, png, plain.then_some(color))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_that_name_a_file_get_its_name_position_and_icon() {
        for (href, expected) in [
            ("src/math.ts:12", Some(("math.ts · L12", "typescript"))),
            (
                "/Users/a/app/main.rs#L4-L9",
                Some(("main.rs · L4–9", "rust")),
            ),
            (
                "./a%20b/read%20me.md:3:7",
                Some(("read me.md · L3:C7", "markdown")),
            ),
            ("file:///tmp/test", Some(("test", "default"))),
            (
                "sandbox:/mnt/data/report.csv",
                Some(("report.csv", "table")),
            ),
            ("C:\\work\\app.py", Some(("app.py", "python"))),
            ("Makefile:3", Some(("Makefile · L3", "default"))),
            (
                "tsconfig.app.json",
                Some(("tsconfig.app.json", "typescript")),
            ),
            ("demo.mp4", Some(("demo.mp4", "video"))),
            ("https://example.com/a.ts", None),
            ("mailto:me@example.com", None),
            ("me@example.com", None),
            ("#section", None),
            ("//host/a.ts", None),
            ("src/.../main.rs", None),
            ("/settings/profile", None),
        ] {
            let found = file(href);
            assert_eq!(
                found.as_ref().map(|file| (file.label.as_str(), file.icon)),
                expected,
                "{href}"
            );
        }
    }

    #[test]
    fn inline_code_is_a_file_only_with_a_path_or_a_line() {
        for (code, expected) in [
            ("src/math.ts", true),
            ("math.ts:12", true),
            ("math.ts", false),
            ("docs/README", true),
            ("cargo test", false),
            ("a/b", false),
            ("~/notes.md", true),
            ("https://a.dev/b.ts", false),
        ] {
            assert_eq!(inline_file(code).is_some(), expected, "{code}");
        }
    }

    #[test]
    fn every_icon_has_an_image() {
        for (name, _) in FILE_ICONS {
            assert!(file_mark(name).is_some());
        }
        assert!(host_mark("github.com", 0x38bdf8).is_some());
        assert!(host_mark("gist.github.com", 0x38bdf8).is_some());
        assert!(host_mark("notgithub.com", 0x38bdf8).is_none());
    }
}
