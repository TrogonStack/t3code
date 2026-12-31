//! What a ZIP archive on the phone holds, as a tree of folders and files.
use super::tree::compare_names;
use crate::compose::new_id;
use crate::net::uploads::Picked;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;
use zip::ZipArchive;
use zip::read::ZipFile;
use zip::result::ZipError;

const ENTRIES: usize = 2048;
const PATH: usize = 1024;
const TOTAL: u64 = 50 * 1024 * 1024;
const RATIO: u64 = 200;
/// Larger files are only saved, never shown.
pub(super) const PREVIEW: u64 = 10 * 1024 * 1024;

const NOT_A_ZIP: &str = "This is not a readable ZIP archive.";
const DAMAGED: &str = "This ZIP directory is damaged.";
const TOO_MANY: &str = "This archive contains more than 2,048 entries.";
const LONG_PATH: &str = "An archive path is too long to preview.";
const TOO_LARGE: &str = "The expanded archive exceeds the preview size or compression ratio limit.";
const ENCRYPTION: &str = "This file uses encryption that the preview cannot open.";

#[derive(Debug, PartialEq, Clone, Copy)]
pub(super) enum Fault {
    Locked,
    WrongPassword,
    /// What to tell the user, when there is more to say than that it is broken.
    Broken(Option<&'static str>),
}

impl From<ZipError> for Fault {
    fn from(error: ZipError) -> Self {
        match error {
            ZipError::InvalidPassword => Self::WrongPassword,
            ZipError::InvalidArchive(_) | ZipError::FileNotFound => Self::Broken(Some(NOT_A_ZIP)),
            _ => Self::Broken(None),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) path: String,
    pub(super) size: u64,
    index: usize,
    encrypted: bool,
}

/// An opened archive. It keeps the file on the phone and the password for its entries.
pub(super) struct Archive {
    file: Arc<Picked>,
    password: Option<String>,
    tree: Vec<Node>,
    pub(super) files: usize,
}

struct Node {
    path: String,
    label: String,
    files: usize,
    kind: NodeKind,
}

enum NodeKind {
    Folder(Vec<Node>),
    File { entry: Entry, folded: String },
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    files: Vec<Entry>,
}

#[derive(Clone)]
pub(super) struct Row {
    pub(super) path: String,
    pub(super) label: String,
    pub(super) depth: usize,
    pub(super) kind: RowKind,
}

#[derive(Clone)]
pub(super) enum RowKind {
    Folder { files: usize, open: bool },
    File(Entry),
}

fn reader(path: &Path) -> Result<ZipArchive<BufReader<File>>, Fault> {
    let file = File::open(path).map_err(|_| Fault::Broken(None))?;
    Ok(ZipArchive::new(BufReader::new(file))?)
}

fn unlocked<'a>(
    zip: &'a mut ZipArchive<BufReader<File>>,
    entry: &Entry,
    password: Option<&str>,
) -> Result<ZipFile<'a, BufReader<File>>, Fault> {
    if !entry.encrypted {
        return Ok(zip.by_index(entry.index)?);
    }
    let password = password.ok_or(Fault::Locked)?;
    zip.by_index_decrypt(entry.index, password.as_bytes())
        .map_err(|error| match error {
            ZipError::UnsupportedArchive(_) | ZipError::CompressionMethodNotSupported(_) => {
                Fault::Broken(Some(ENCRYPTION))
            }
            error => error.into(),
        })
}

/// Reads all of an entry, which never expands past the size its directory tells.
fn copy(mut from: impl Read, size: u64, to: &mut impl Write) -> Result<(), Fault> {
    let copied = std::io::copy(&mut (&mut from).take(size + 1), to);
    match copied {
        Ok(copied) if copied == size => Ok(()),
        _ => Err(Fault::Broken(None)),
    }
}

fn tidy(path: &str) -> String {
    let mut parts: Vec<&str> = vec![];
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

impl Archive {
    pub(super) fn open(file: Arc<Picked>, password: Option<String>) -> Result<Self, Fault> {
        let mut zip = reader(&file.path)?;
        if zip.len() > ENTRIES {
            return Err(Fault::Broken(Some(TOO_MANY)));
        }
        let limit = TOTAL.max(file.size);
        let ratio = file.size.max(1).saturating_mul(RATIO);
        let mut total = 0u64;
        let mut found = HashMap::new();
        for index in 0..zip.len() {
            let raw = zip
                .by_index_raw(index)
                .map_err(|_| Fault::Broken(Some(DAMAGED)))?;
            let path = match std::str::from_utf8(raw.name_raw()) {
                Ok(name) => name,
                Err(_) => raw.name(),
            };
            if path.encode_utf16().count() > PATH {
                return Err(Fault::Broken(Some(LONG_PATH)));
            }
            let path = tidy(path);
            total = total.saturating_add(raw.size());
            if total > limit || total > ratio {
                return Err(Fault::Broken(Some(TOO_LARGE)));
            }
            if path.is_empty() {
                continue;
            }
            let entry = (!raw.is_dir()).then(|| Entry {
                path: path.clone(),
                size: raw.size(),
                index,
                encrypted: raw.encrypted(),
            });
            found.insert(path, entry);
        }
        let locked = |entry: &&Entry| entry.encrypted;
        match &password {
            None if found.values().flatten().any(|entry| entry.encrypted) => {
                return Err(Fault::Locked);
            }
            None => {}
            // Old encryption accepts one wrong password in 256, so only reading everything tells.
            Some(password) => {
                for entry in found.values().flatten().filter(locked) {
                    let from = unlocked(&mut zip, entry, Some(password))?;
                    copy(from, entry.size, &mut std::io::sink())
                        .map_err(|_| Fault::WrongPassword)?;
                }
            }
        }
        let mut root = Folder::default();
        let mut files = 0;
        for (path, entry) in found {
            let (above, _) = path.rsplit_once('/').unwrap_or_default();
            let place = if entry.is_some() { above } else { &path };
            let mut folder = &mut root;
            for part in place.split('/').filter(|part| !part.is_empty()) {
                folder = folder.folders.entry(part.to_owned()).or_default();
            }
            if let Some(entry) = entry {
                files += 1;
                folder.files.push(entry);
            }
        }
        Ok(Self {
            file,
            password,
            tree: root.nodes(""),
            files,
        })
    }

    /// The rows on screen. A query shows every folder on the way to a match.
    pub(super) fn rows(&self, collapsed: &HashSet<String>, query: &str) -> Vec<Row> {
        let mut rows = vec![];
        let query = query.trim().to_lowercase();
        for node in &self.tree {
            node.rows(0, collapsed, &query, &mut rows);
        }
        rows
    }

    /// Unpacks one file to the phone, where it stays until it is dropped.
    pub(super) fn unpack(&self, entry: &Entry) -> Result<Picked, Fault> {
        let mut zip = reader(&self.file.path)?;
        let from = unlocked(&mut zip, entry, self.password.as_deref())?;
        let broken = |_| Fault::Broken(None);
        let id = new_id().map_err(|_| Fault::Broken(None))?;
        let path = std::env::temp_dir().join(id);
        let mut to = File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(broken)?;
        let name = super::name(&entry.path);
        let file = Picked {
            reference: None,
            name: name.to_owned(),
            mime: crate::net::inspect::mime(name).into(),
            path,
            size: entry.size,
            is_pasted_text: false,
        };
        copy(from, entry.size, &mut to)?;
        to.flush().map_err(broken)?;
        Ok(file)
    }
}

impl Folder {
    fn nodes(self, above: &str) -> Vec<Node> {
        let within = |name: &str| match above {
            "" => name.to_owned(),
            above => format!("{above}/{name}"),
        };
        let mut nodes: Vec<Node> = self
            .folders
            .into_iter()
            .map(|(name, folder)| folder.node(within(&name), name))
            .collect();
        nodes.extend(self.files.into_iter().map(|entry| Node {
            path: entry.path.clone(),
            label: super::name(&entry.path).to_owned(),
            files: 1,
            kind: NodeKind::File {
                folded: entry.path.to_lowercase(),
                entry,
            },
        }));
        nodes.sort_by(|a, b| {
            let last = |node: &Node| matches!(node.kind, NodeKind::File { .. });
            last(a)
                .cmp(&last(b))
                .then_with(|| compare_names(&a.label, &b.label))
                .then_with(|| a.path.cmp(&b.path))
        });
        nodes
    }

    /// A folder that only holds another folder shares its row.
    fn node(mut self, mut path: String, mut label: String) -> Node {
        while self.files.is_empty()
            && self.folders.len() == 1
            && let Some((name, only)) = self.folders.pop_first()
        {
            path = format!("{path}/{name}");
            label = format!("{label}/{name}");
            self = only;
        }
        let children = self.nodes(&path);
        Node {
            path,
            label,
            files: children.iter().map(|child| child.files).sum(),
            kind: NodeKind::Folder(children),
        }
    }
}

impl Node {
    fn rows(
        &self,
        depth: usize,
        collapsed: &HashSet<String>,
        query: &str,
        rows: &mut Vec<Row>,
    ) -> bool {
        let row = |kind| Row {
            path: self.path.clone(),
            label: self.label.clone(),
            depth,
            kind,
        };
        match &self.kind {
            NodeKind::File { entry, folded } => {
                let shown = folded.contains(query);
                if shown {
                    rows.push(row(RowKind::File(entry.clone())));
                }
                shown
            }
            NodeKind::Folder(children) => {
                let start = rows.len();
                let open = !query.is_empty() || !collapsed.contains(&self.path);
                rows.push(row(RowKind::Folder {
                    files: self.files,
                    open,
                }));
                let mut shown = query.is_empty();
                for child in children.iter().filter(|_| open) {
                    shown |= child.rows(depth + 1, collapsed, query, rows);
                }
                if !shown {
                    rows.truncate(start);
                }
                shown
            }
        }
    }
}

/// The muted start and the name of a row that may stand for several folders.
pub(super) fn folder_label(label: &str) -> (String, &str) {
    let parts: Vec<&str> = label.split('/').collect();
    match parts.as_slice() {
        [first, .., above, name] if parts.len() > 3 => (format!("{first}/…/{above}/"), name),
        [above @ .., name] if !above.is_empty() => (format!("{}/", above.join("/")), name),
        _ => (String::new(), label),
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum TimeLeft {
    Seconds(u64),
    Minutes(u64),
}

pub(super) fn time_left(received: u64, total: u64, elapsed: u128) -> Option<TimeLeft> {
    if received == 0 || total <= received || elapsed < 1000 {
        return None;
    }
    let left = u128::from(total - received) * elapsed;
    let seconds = left.div_ceil(u128::from(received) * 1000);
    let seconds = u64::try_from(seconds).ok()?;
    Some(if seconds < 60 {
        TimeLeft::Seconds(seconds)
    } else {
        TimeLeft::Minutes(seconds.div_ceil(60))
    })
}

/// The text of a file by its first bytes. None when it is not text.
pub(super) fn decode(bytes: &[u8], truncated: bool) -> Option<String> {
    let wide = |bytes: &[u8], big: bool| {
        let units = bytes.as_chunks().0.iter().map(|pair| {
            if big {
                u16::from_be_bytes(*pair)
            } else {
                u16::from_le_bytes(*pair)
            }
        });
        let text: String = char::decode_utf16(units)
            .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
        (!text.contains('\0')).then_some(text)
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => return wide(rest, false),
        [0xfe, 0xff, rest @ ..] => return wide(rest, true),
        _ => {}
    }
    let sample = &bytes[..bytes.len().min(512)];
    if sample.contains(&0) {
        let nuls = |odd| {
            let mut side = sample.iter().skip(odd).step_by(2);
            sample.len() >= 4 && side.all(|byte| *byte == 0)
        };
        return match (nuls(0), nuls(1)) {
            (true, false) => wide(bytes, true),
            (false, true) => wide(bytes, false),
            _ => None,
        };
    }
    let odd = |(at, byte): (usize, &u8)| match byte {
        9 | 10 | 12 | 13 => false,
        27 => !matches!(sample.get(at + 1), Some(b'[' | b']')),
        byte => *byte < 32 || *byte == 127,
    };
    if sample.iter().enumerate().filter(|at| odd(*at)).count() * 10 > sample.len() {
        return None;
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(error) if truncated && error.error_len().is_none() => {
            String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned()
        }
        Err(_) => bytes.iter().map(|byte| char::from(*byte)).collect(),
    };
    (!text.contains('\0')).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::unstable::write::FileOptionsExt;
    use zip::write::{SimpleFileOptions, ZipWriter};

    fn archive(entries: &[(&str, &str)], lock: Option<&str>) -> Arc<Picked> {
        let path = std::env::temp_dir().join(new_id().unwrap());
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        for (name, text) in entries {
            let mut options = SimpleFileOptions::default();
            if let Some(password) = lock {
                options = options
                    .with_deprecated_encryption(password.as_bytes())
                    .unwrap();
            }
            if name.ends_with('/') {
                zip.add_directory(*name, options).unwrap();
            } else {
                zip.start_file(*name, options).unwrap();
                zip.write_all(text.as_bytes()).unwrap();
            }
        }
        zip.finish().unwrap();
        Arc::new(Picked {
            reference: None,
            name: "a.zip".into(),
            mime: "application/zip".into(),
            size: std::fs::metadata(&path).unwrap().len(),
            path,
            is_pasted_text: false,
        })
    }

    fn shown(archive: &Archive, collapsed: &[&str], query: &str) -> Vec<String> {
        let collapsed = collapsed.iter().map(|path| path.to_string()).collect();
        archive
            .rows(&collapsed, query)
            .iter()
            .map(|row| format!("{}{}", "-".repeat(row.depth), row.label))
            .collect()
    }

    #[test]
    fn lists_folders_first_and_joins_the_ones_that_hold_nothing_else() {
        let entries = [
            ("b10.txt", "x"),
            ("b2.txt", "x"),
            ("src/app/main/One.rs", "x"),
            ("src/app/main/deep/two.rs", "x"),
            ("../escape/./x.md", "x"),
            ("empty/", ""),
        ];
        let archive = Archive::open(archive(&entries, None), None).unwrap();
        assert_eq!(archive.files, 5);
        let all = [
            "empty",
            "escape",
            "-x.md",
            "src/app/main",
            "-deep",
            "--two.rs",
            "-One.rs",
            "b2.txt",
            "b10.txt",
        ];
        assert_eq!(shown(&archive, &[], ""), all);
        let closed = shown(&archive, &["src/app/main", "escape"], "");
        assert_eq!(
            closed,
            ["empty", "escape", "src/app/main", "b2.txt", "b10.txt"]
        );
        let found = shown(&archive, &["src/app/main"], " DEEP/t ");
        assert_eq!(found, ["src/app/main", "-deep", "--two.rs"]);
        assert_eq!(folder_label("a/b/c/d"), ("a/…/c/".into(), "d"));
        assert_eq!(folder_label("a/b/c"), ("a/b/".into(), "c"));
        assert_eq!(folder_label("a"), (String::new(), "a"));
    }

    #[test]
    fn a_locked_archive_opens_only_with_its_password() {
        let file = archive(
            &[("a.txt", "secret text"), ("b.txt", "more")],
            Some("right"),
        );
        let open = |password: Option<&str>| Archive::open(file.clone(), password.map(Into::into));
        assert_eq!(open(None).err(), Some(Fault::Locked));
        for wrong in 0..600 {
            let fault = open(Some(&format!("wrong{wrong}"))).err();
            assert_eq!(fault, Some(Fault::WrongPassword));
        }
        let archive = open(Some("right")).unwrap();
        let rows = archive.rows(&HashSet::new(), "a.txt");
        let Some(RowKind::File(entry)) = rows.first().map(|row| &row.kind) else {
            panic!("no file");
        };
        let unpacked = archive.unpack(entry).unwrap();
        assert_eq!(std::fs::read(&unpacked.path).unwrap(), b"secret text");
    }

    #[test]
    fn refuses_archives_that_expand_too_far_and_files_that_are_none() {
        let bomb = archive(&[("zeros", &"0".repeat(4_000_000))], None);
        let fault = Archive::open(bomb.clone(), None).err();
        assert_eq!(fault, Some(Fault::Broken(Some(TOO_LARGE))));
        std::fs::write(&bomb.path, "no zip").unwrap();
        let fault = Archive::open(bomb, None).err();
        assert_eq!(fault, Some(Fault::Broken(Some(NOT_A_ZIP))));
    }

    #[test]
    fn tells_the_time_left_once_the_speed_is_known() {
        assert_eq!(time_left(0, 100, 5000), None);
        assert_eq!(time_left(50, 100, 999), None);
        assert_eq!(time_left(50, 100, 2001), Some(TimeLeft::Seconds(3)));
        assert_eq!(time_left(1, 100, 1000), Some(TimeLeft::Minutes(2)));
    }

    #[test]
    fn shows_text_in_old_encodings_but_never_binary_files() {
        assert_eq!(
            decode("h\u{e9}".as_bytes(), false).as_deref(),
            Some("h\u{e9}")
        );
        assert_eq!(decode(b"caf\xe9", false).as_deref(), Some("caf\u{e9}"));
        assert_eq!(decode(b"ok\xc3", true).as_deref(), Some("ok"));
        assert_eq!(decode(b"\xff\xfeh\0i\0", false).as_deref(), Some("hi"));
        assert_eq!(decode(b"h\0i\0", false).as_deref(), Some("hi"));
        assert_eq!(decode(b"\x7fELF\0\0\x01", false), None);
        assert_eq!(
            decode(b"\x1b[31mred", false).as_deref(),
            Some("\x1b[31mred")
        );
    }
}
