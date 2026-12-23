/// Where a file that a message links to lives: on the host, and inside the thread's folder.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Place {
    pub full: Option<String>,
    pub relative: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum Kind {
    Image,
    Video,
}

pub(in crate::app) fn windows(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with("\\\\")
        || (bytes.len() > 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
}

fn absolute(path: &str) -> bool {
    path.starts_with('/') || windows(path)
}

fn normalize(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = vec![];
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn home(root: &str) -> Option<String> {
    let first = |rest: &str, separators: &[char]| {
        rest.split(separators)
            .next()
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
    };
    for prefix in ["/Users/", "/home/"] {
        if let Some(rest) = root.strip_prefix(prefix) {
            return Some(format!("{prefix}{}", first(rest, &['/'])?));
        }
    }
    if root == "/root" || root.starts_with("/root/") {
        return Some("/root".into());
    }
    let (drive, rest) = root.split_at_checked(3)?;
    let users = rest.get(..6)?;
    (windows(root)
        && (users.eq_ignore_ascii_case("users\\") || users.eq_ignore_ascii_case("users/")))
    .then(|| {
        Some(format!(
            "{drive}{users}{}",
            first(rest.get(6..)?, &['/', '\\'])?
        ))
    })
    .flatten()
}

fn join(root: &str, path: &str) -> String {
    let separator = if windows(root) { "\\" } else { "/" };
    let root = root.trim_end_matches(['/', '\\']);
    format!("{root}{separator}{}", path.trim_start_matches(['/', '\\']))
}

fn inside(root: &str, path: &str) -> Option<String> {
    let slashes = |path: &str| path.replace('\\', "/");
    let (root, path) = if windows(root) {
        (slashes(root), slashes(path))
    } else {
        (root.to_owned(), path.to_owned())
    };
    let folder = format!("{}/", root.trim_end_matches('/'));
    let head = path.get(..folder.len())?;
    let within = if windows(&root) {
        head.eq_ignore_ascii_case(&folder)
    } else {
        head == folder
    };
    let rest = within.then(|| path.get(folder.len()..)).flatten()?;
    let climbs = rest.split('/').any(|part| part == "..");
    (!climbs).then(|| normalize(rest)).flatten()
}

impl Place {
    pub fn find(root: Option<&str>, path: &str) -> Option<Self> {
        let root = root.filter(|root| !root.is_empty());
        let path = match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
            Some(rest) => join(&home(root?)?, rest),
            None if absolute(path) => path.to_owned(),
            None => normalize(path)?,
        };
        Some(if absolute(&path) {
            Self {
                relative: root.and_then(|root| inside(root, &path)),
                full: Some(path),
            }
        } else {
            Self {
                full: root.map(|root| join(root, &path)),
                relative: Some(path),
            }
        })
    }

    pub fn shown(&self) -> &str {
        self.full
            .as_deref()
            .or(self.relative.as_deref())
            .unwrap_or_default()
    }

    /// The full path as the host's own shell would write it.
    pub fn copied(&self) -> Option<String> {
        let full = self.full.as_deref()?;
        Some(if windows(full) {
            full.replace('/', "\\")
        } else {
            full.to_owned()
        })
    }
}

fn extension(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

/// What the photo library can take.
pub(in crate::app) fn library(path: &str) -> Option<Kind> {
    match extension(path).as_str() {
        "png" | "jpg" | "jpeg" | "jfif" | "gif" | "webp" | "heic" | "heif" => Some(Kind::Image),
        "mp4" | "m4v" | "mov" => Some(Kind::Video),
        _ => None,
    }
}

/// Kinds of file the server hands out for viewing.
pub(in crate::app) fn previewable(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "avif"
            | "bmp"
            | "gif"
            | "ico"
            | "heic"
            | "heif"
            | "jfif"
            | "jpeg"
            | "jpg"
            | "png"
            | "svg"
            | "tif"
            | "tiff"
            | "webp"
            | "avi"
            | "m4v"
            | "mkv"
            | "mov"
            | "mp4"
            | "ogv"
            | "webm"
            | "mp3"
            | "wav"
            | "ogg"
            | "oga"
            | "flac"
            | "aac"
            | "m4a"
            | "opus"
            | "aiff"
            | "weba"
            | "htm"
            | "html"
            | "pdf"
            | "ttf"
            | "otf"
            | "woff"
            | "woff2"
            | "zip"
            | "jar"
            | "tar"
            | "gz"
            | "tgz"
            | "dmg"
            | "sqlite"
            | "sqlite3"
            | "db"
            | "docx"
            | "xlsx"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
            | "rtf"
            | "epub"
            | "ipynb"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linked_file_is_placed_on_the_host_and_in_the_folder() {
        let place = |root, path| {
            Place::find(root, path).map(|place| {
                (
                    place.full.unwrap_or_default(),
                    place.relative.unwrap_or_default(),
                )
            })
        };
        let both = |full: &str, relative: &str| Some((full.to_owned(), relative.to_owned()));
        let root = Some("/Users/ada/app");
        assert_eq!(
            place(root, "./src/../a.rs"),
            both("/Users/ada/app/a.rs", "a.rs")
        );
        assert_eq!(
            place(root, "/Users/ada/app/b.rs"),
            both("/Users/ada/app/b.rs", "b.rs")
        );
        assert_eq!(
            place(root, "/Users/ada/apple/b.rs"),
            both("/Users/ada/apple/b.rs", "")
        );
        assert_eq!(
            place(root, "/Users/ada/app/../b.rs"),
            both("/Users/ada/app/../b.rs", "")
        );
        assert_eq!(place(root, "~/notes.md"), both("/Users/ada/notes.md", ""));
        assert_eq!(place(root, "../b.rs"), None);
        assert_eq!(place(None, "b.rs"), both("", "b.rs"));
        assert_eq!(place(None, "~/b.rs"), None);
        let root = Some("C:\\Users\\Ada\\app");
        assert_eq!(
            place(root, "c:/users/ada/APP/b.rs"),
            both("c:/users/ada/APP/b.rs", "b.rs")
        );
        assert_eq!(place(root, "~/b.rs"), both("C:\\Users\\Ada\\b.rs", ""));
        assert_eq!(
            place(root, "src/b.rs"),
            both("C:\\Users\\Ada\\app\\src/b.rs", "src/b.rs")
        );
    }
}
