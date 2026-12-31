use crate::settings_themes::{
    MAX_THEME_FILE_BYTES, ThemeAppearance, ThemeCollection, ThemeDefinition,
};
use crate::vscode_theme::{self, MAX_TOKEN_RULES, parse_jsonc, truncate_theme_name};
use futures_util::stream::{self, StreamExt};
use reqwest::{Client, Method, Url};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::io::{Cursor, Read};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::runtime::Handle;
use zip::ZipArchive;

pub(crate) const MAX_PACKAGE_BYTES: usize = 20 * 1024 * 1024;
const MAX_ENTRIES: usize = 5_000;
const MAX_UNCOMPRESSED_BYTES: usize = 100 * 1024 * 1024;
const MAX_COMPRESSION_RATIO: usize = 200;
const MAX_THEMES: usize = 40;
const MAX_INCLUDE_DEPTH: usize = 8;
const MAX_THEME_READS: usize = MAX_THEMES * MAX_INCLUDE_DEPTH;
const MAX_PATH: usize = 1_024;
const MAX_SEARCH_BYTES: usize = 512 * 1024;
const BASE: &str = "https://open-vsx.org/api/";
const LICENSES: &[&str] = &[
    "0BSD",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "CC0-1.0",
    "ISC",
    "MIT",
    "MPL-2.0",
    "Unlicense",
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Sort {
    #[default]
    Downloads,
    Rating,
    RecentlyUpdated,
    Relevance,
}

impl Sort {
    pub(crate) const ALL: [Self; 4] = [
        Self::Downloads,
        Self::Rating,
        Self::RecentlyUpdated,
        Self::Relevance,
    ];

    fn wire(self) -> &'static str {
        match self {
            Self::Downloads => "downloadCount",
            Self::Rating => "rating",
            Self::RecentlyUpdated => "timestamp",
            Self::Relevance => "relevance",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Downloads => "Downloads",
            Self::Rating => "Rating",
            Self::RecentlyUpdated => "Recently updated",
            Self::Relevance => "Relevance",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Extension {
    identity: PackageIdentity,
    pub(crate) label: String,
    pub(crate) description: String,
    manifest: Url,
    checksum: Url,
    package: Url,
}

#[derive(Clone, Debug)]
struct PackageIdentity {
    publisher: String,
    name: String,
    version: String,
    license: String,
}

impl PackageIdentity {
    fn id(&self) -> String {
        format!("{}.{}", self.publisher, self.name).to_ascii_lowercase()
    }

    fn matches(&self, manifest: &Value) -> bool {
        manifest["publisher"]
            .as_str()
            .is_some_and(|id| id.eq_ignore_ascii_case(&self.publisher))
            && manifest["name"]
                .as_str()
                .is_some_and(|id| id.eq_ignore_ascii_case(&self.name))
            && manifest["version"] == self.version
            && manifest["license"]
                .as_str()
                .is_some_and(|license| license.trim().eq_ignore_ascii_case(&self.license))
    }
}

impl Extension {
    pub(crate) fn id(&self) -> String {
        self.identity.id()
    }

    pub(crate) fn collection_id(&self) -> String {
        collection_id(&self.id())
    }
}

static RUNTIME: OnceLock<Handle> = OnceLock::new();

pub(crate) fn bind_runtime(handle: Handle) {
    let _ = RUNTIME.set(handle);
}

pub(crate) async fn run<T: Send + 'static>(
    task: impl Future<Output = Result<T, String>> + Send + 'static,
) -> Result<T, String> {
    struct AbortOnDrop(tokio::task::AbortHandle);
    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }

    let runtime = RUNTIME.get().ok_or("Open VSX is unavailable.")?;
    let task = runtime.spawn(task);
    let _abort = AbortOnDrop(task.abort_handle());
    task.await
        .map_err(|_| "Open VSX request did not finish.".to_owned())?
}

fn registry_client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() <= 3 && trusted_redirect(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .connect_timeout(Duration::from_secs(5))
            .build()
            .expect("Open VSX client configuration")
    })
}

async fn fetch(method: Method, url: Url, limit: usize) -> Result<Vec<u8>, String> {
    let head = method == Method::HEAD;
    let timeout = if limit == MAX_PACKAGE_BYTES { 30 } else { 10 };
    let mut response = registry_client()
        .request(method, url)
        .timeout(Duration::from_secs(timeout))
        .send()
        .await
        .map_err(|_| "Open VSX is unavailable right now.")?;
    if !response.status().is_success() {
        return Err("Open VSX could not serve that request.".into());
    }
    let length = response
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if length.is_some_and(|length| length > limit as u64) {
        return Err("The Open VSX response exceeds the import limit.".into());
    }
    let mut body = Vec::new();
    if head {
        return Ok(body);
    }
    loop {
        let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "Could not read the Open VSX response.")?
        else {
            break;
        };
        if chunk.len() > limit - body.len() {
            return Err("The Open VSX response exceeds the import limit.".into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn trusted_endpoint(url: &Url) -> bool {
    secure_origin(url) && url.host_str() == Some("open-vsx.org")
}

fn trusted_redirect(url: &Url) -> bool {
    secure_origin(url)
        && matches!(
            url.host_str(),
            Some("open-vsx.org" | "openvsx.eclipsecontent.org")
        )
}

fn secure_origin(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

fn trusted_url(value: &Value) -> Option<Url> {
    let url = Url::parse(value.as_str()?).ok()?;
    trusted_endpoint(&url).then_some(url)
}

fn identity_segment(value: &Value) -> Option<&str> {
    let value = value.as_str()?.trim();
    (!value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    .then_some(value)
}

fn extension(value: &Value) -> Option<Extension> {
    let publisher = identity_segment(&value["namespace"])?.to_owned();
    let name = identity_segment(&value["name"])?.to_owned();
    let version = value["version"].as_str()?.trim();
    let license = value["license"].as_str()?.trim();
    if version.is_empty() || !LICENSES.contains(&license) {
        return None;
    }
    let files = &value["files"];
    let label = value["displayName"]
        .as_str()
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .unwrap_or(&name)
        .chars()
        .take(128)
        .collect();
    Some(Extension {
        identity: PackageIdentity {
            publisher,
            name,
            version: version.to_owned(),
            license: license.to_owned(),
        },
        label,
        description: value["description"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(256)
            .collect(),
        manifest: trusted_url(&files["manifest"])?,
        checksum: trusted_url(&files["sha256"])?,
        package: trusted_url(&files["download"])?,
    })
}

fn parse_response(bytes: Vec<u8>) -> Result<Value, String> {
    let source = std::str::from_utf8(&bytes).map_err(|_| "Open VSX returned unreadable text.")?;
    parse_jsonc(source)
}

fn contributions(manifest: &Value) -> Result<&[Value], String> {
    let themes = manifest["contributes"]["themes"]
        .as_array()
        .filter(|themes| !themes.is_empty())
        .ok_or("That extension contains no color themes.")?;
    if themes.len() > MAX_THEMES {
        return Err("That extension contains too many color themes.".into());
    }
    Ok(themes)
}

pub(crate) async fn search(query: &str, sort: Sort) -> Result<Vec<Extension>, String> {
    search_with(query, sort, fetch).await
}

async fn search_with<F, R>(query: &str, sort: Sort, fetch: F) -> Result<Vec<Extension>, String>
where
    F: Fn(Method, Url, usize) -> R + Copy,
    R: Future<Output = Result<Vec<u8>, String>>,
{
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let base = Url::parse(BASE).expect("Open VSX API");
    let mut url = base.join("-/search").expect("Open VSX search path");
    url.query_pairs_mut()
        .append_pair("query", query)
        .append_pair("category", "Themes")
        .append_pair("sortBy", sort.wire())
        .append_pair("sortOrder", "desc")
        .append_pair("size", "16");
    let value = parse_response(fetch(Method::GET, url, MAX_SEARCH_BYTES).await?)?;
    let results = value["extensions"]
        .as_array()
        .ok_or("Open VSX returned an unreadable search response.")?;
    let mut seen = BTreeSet::new();
    let details = results
        .iter()
        .filter_map(|result| {
            let path = format!(
                "{}/{}",
                identity_segment(&result["namespace"])?,
                identity_segment(&result["name"])?
            );
            seen.insert(path.to_ascii_lowercase())
                .then(|| base.join(&path).expect("validated Open VSX identity"))
        })
        .take(16)
        .collect::<Vec<_>>();
    let has_details = !details.is_empty();
    let results = stream::iter(details.into_iter().map(|url| async move {
        let detail = parse_response(fetch(Method::GET, url, MAX_THEME_FILE_BYTES).await?)?;
        let Some(extension) = extension(&detail) else {
            return Ok::<_, String>(None);
        };
        let (manifest, package) = tokio::join!(
            fetch(
                Method::GET,
                extension.manifest.clone(),
                MAX_THEME_FILE_BYTES
            ),
            fetch(Method::HEAD, extension.package.clone(), MAX_PACKAGE_BYTES),
        );
        let manifest = parse_response(manifest?)?;
        if package.is_err()
            || contributions(&manifest).is_err()
            || !extension.identity.matches(&manifest)
        {
            return Ok(None);
        }
        Ok(Some(extension))
    }))
    .buffered(4)
    .collect::<Vec<_>>()
    .await;
    if has_details && results.iter().all(Result::is_err) {
        return Err("Open VSX theme details are unavailable right now.".into());
    }
    Ok(results
        .into_iter()
        .filter_map(|result| result.ok().flatten())
        .take(8)
        .collect())
}

pub(crate) async fn download(extension: Extension) -> Result<Vec<ThemeDefinition>, String> {
    download_with(extension, fetch).await
}

async fn download_with<F, R>(extension: Extension, fetch: F) -> Result<Vec<ThemeDefinition>, String>
where
    F: Fn(Method, Url, usize) -> R,
    R: Future<Output = Result<Vec<u8>, String>>,
{
    let manifest = parse_response(
        fetch(
            Method::GET,
            extension.manifest.clone(),
            MAX_THEME_FILE_BYTES,
        )
        .await?,
    )?;
    contributions(&manifest)?;
    if !extension.identity.matches(&manifest) {
        return Err("The Open VSX theme manifest changed. Search again to refresh it.".into());
    }
    let (package, checksum) = tokio::try_join!(
        fetch(Method::GET, extension.package.clone(), MAX_PACKAGE_BYTES),
        fetch(Method::GET, extension.checksum.clone(), 256),
    )?;
    let expected = std::str::from_utf8(&checksum)
        .ok()
        .and_then(|text| text.split_whitespace().next());
    let actual = hex::encode(Sha256::digest(&package));
    if !expected.is_some_and(|expected| expected.eq_ignore_ascii_case(&actual)) {
        return Err("That Open VSX theme failed its integrity check.".into());
    }
    convert_package(package, Some(&extension))
}

pub(crate) fn convert_local_package(bytes: Vec<u8>) -> Result<Vec<ThemeDefinition>, String> {
    convert_package(bytes, None)
}

fn collection_id(id: &str) -> String {
    let candidate = format!("open-vsx:{id}");
    if crate::settings_themes::is_theme_collection_id(&candidate) {
        candidate
    } else {
        format!("open-vsx:{}", short_hash(id))
    }
}

fn short_hash(value: &str) -> String {
    hex::encode(&Sha256::digest(value.as_bytes())[..6])
}

fn theme_id(extension: &str, source: &str) -> String {
    format!("ovx-theme-{}", short_hash(&format!("{extension}:{source}")))
}

fn normalize_path(path: &str, relative_to: &str) -> Result<String, String> {
    let path = path.replace('\\', "/");
    if path.len() > MAX_PATH || path.contains('\0') || path.starts_with('/') || path.contains(':') {
        return Err("Theme path is not a safe relative package path.".into());
    }
    let mut segments: Vec<_> = relative_to.split('/').collect();
    segments.pop();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if segments.len() > 1 => {
                segments.pop();
            }
            ".." => return Err("Theme path escapes the extension package.".into()),
            _ => segments.push(part),
        }
    }
    if segments.len() < 2 {
        return Err("Theme path has no file inside the extension.".into());
    }
    Ok(segments.join("/"))
}

const BAD_ZIP: &str = "That extension has an invalid or unsupported ZIP directory.";

// Check the classic central directory before the ZIP reader allocates entries.
fn inspect_directory(bytes: &mut Vec<u8>) -> Result<usize, String> {
    if bytes.len() > MAX_PACKAGE_BYTES || bytes.len() < 22 {
        return Err(BAD_ZIP.into());
    }
    let u16_at = |i| u16::from_le_bytes(bytes[i..i + 2].try_into().expect("two bytes")) as usize;
    let u32_at = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().expect("four bytes")) as usize;
    let end = (bytes.len().saturating_sub(65_557)..=bytes.len() - 22)
        .rev()
        .find(|&i| &bytes[i..i + 4] == b"PK\x05\x06" && i + 22 + u16_at(i + 20) == bytes.len())
        .ok_or(BAD_ZIP)?;
    let count = u16_at(end + 10);
    let mut offset = u32_at(end + 16);
    if count > MAX_ENTRIES
        || count != u16_at(end + 8)
        || u32_at(end + 4) != 0
        || offset.checked_add(u32_at(end + 12)) != Some(end)
    {
        return Err(BAD_ZIP.into());
    }
    let mut total = 0usize;
    for _ in 0..count {
        if offset + 46 > end || &bytes[offset..offset + 4] != b"PK\x01\x02" {
            return Err(BAD_ZIP.into());
        }
        let packed = u32_at(offset + 20);
        let unpacked = u32_at(offset + 24);
        total = total.checked_add(unpacked).ok_or(BAD_ZIP)?;
        if total > MAX_UNCOMPRESSED_BYTES
            || packed > MAX_PACKAGE_BYTES
            || unpacked > packed.saturating_mul(MAX_COMPRESSION_RATIO)
        {
            return Err("That extension expands beyond the safe import limit.".into());
        }
        let name_length = u16_at(offset + 28);
        let local_header = u32_at(offset + 42);
        if name_length > MAX_PATH || local_header >= offset || packed > offset - local_header {
            return Err(BAD_ZIP.into());
        }
        offset += 46 + name_length + u16_at(offset + 30) + u16_at(offset + 32);
    }
    if offset != end {
        return Err(BAD_ZIP.into());
    }
    // Make the validated end record unambiguous to the archive reader.
    bytes.truncate(end + 22);
    bytes[end + 20..end + 22].fill(0);
    Ok(count)
}

struct Package {
    zip: ZipArchive<Cursor<Vec<u8>>>,
    remaining_reads: usize,
}

impl Package {
    fn open(mut bytes: Vec<u8>) -> Result<Self, String> {
        let count = inspect_directory(&mut bytes)?;
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| BAD_ZIP)?;
        if zip.len() != count
            || zip.offset() != 0
            || zip.has_overlapping_files().map_err(|_| BAD_ZIP)?
        {
            return Err(BAD_ZIP.into());
        }
        Ok(Self {
            zip,
            remaining_reads: MAX_THEME_READS,
        })
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>, String> {
        self.remaining_reads = self
            .remaining_reads
            .checked_sub(1)
            .ok_or("That extension references too many theme files.")?;
        let entry = self
            .zip
            .by_name(path)
            .map_err(|_| format!("Could not open {path} in the theme package."))?;
        let size = entry.size();
        if !entry.is_file()
            || entry.is_symlink()
            || entry.encrypted()
            || entry.enclosed_name().is_none()
            || size > MAX_THEME_FILE_BYTES as u64
        {
            return Err("That theme package contains an unsupported or oversized file.".into());
        }
        let mut bytes = Vec::new();
        entry
            .take(MAX_THEME_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Could not read a file in the theme package.")?;
        if bytes.len() as u64 != size {
            return Err("A theme package file did not match its declared size.".into());
        }
        Ok(bytes)
    }

    fn resolve(&mut self, path: String, ancestors: &mut Vec<String>) -> Result<Value, String> {
        if ancestors.len() >= MAX_INCLUDE_DEPTH || ancestors.contains(&path) {
            return Err("Theme includes are cyclic or nested too deeply.".into());
        }
        let mut theme = parse_response(self.read(&path)?)?;
        if !theme.is_object() {
            return Err("That extension contains an invalid theme object.".into());
        }
        if let Some(token_path) = theme["tokenColors"].as_str() {
            let token_path = normalize_path(token_path, &path)?;
            let bytes = self.read(&token_path)?;
            let rules = textmate_rules(&bytes)?;
            if let Some(foreground) = rules
                .iter()
                .rev()
                .find(|rule| rule["scope"].as_str().is_none_or(str::is_empty))
                .and_then(|rule| rule["settings"]["foreground"].as_str())
            {
                if !theme["colors"].is_object() {
                    theme["colors"] = json!({});
                }
                theme["colors"]["editor.foreground"] = json!(foreground);
            }
            theme["tokenColors"] = json!(rules);
        }
        if let Some(include) = theme["include"].as_str() {
            let include = normalize_path(include, &path)?;
            ancestors.push(path);
            let mut base = self.resolve(include, ancestors)?;
            ancestors.pop();
            if let Some(colors) = theme["colors"].as_object() {
                if let Some(base_colors) = base["colors"].as_object_mut() {
                    base_colors.extend(colors.clone());
                } else {
                    base["colors"] = theme["colors"].take();
                }
            }
            let rules = base["tokenColors"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(theme["tokenColors"].as_array().into_iter().flatten())
                .rev()
                .take(MAX_TOKEN_RULES)
                .cloned()
                .collect::<Vec<_>>();
            base["tokenColors"] = json!(rules.into_iter().rev().collect::<Vec<_>>());
            if let Some(object) = theme.as_object_mut() {
                object.remove("colors");
                object.remove("tokenColors");
            }
            base.as_object_mut()
                .expect("resolved theme object")
                .extend(theme.as_object().expect("theme object").clone());
            return Ok(base);
        }
        Ok(theme)
    }
}

fn textmate_rules(bytes: &[u8]) -> Result<Vec<Value>, String> {
    fn field<'a, 'input>(
        dict: roxmltree::Node<'a, 'input>,
        key: &str,
    ) -> Option<roxmltree::Node<'a, 'input>> {
        dict.children()
            .find(|node| node.has_tag_name("key") && node.text() == Some(key))?
            .next_sibling_element()
    }

    let source = std::str::from_utf8(bytes).map_err(|_| "Invalid TextMate theme encoding.")?;
    let document = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            // TextMate files commonly have the plist DOCTYPE. There is no external entity resolver.
            allow_dtd: true,
            nodes_limit: 48_000,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .map_err(|_| "Invalid TextMate theme.")?;
    let root = document.root_element();
    let dict = root
        .first_element_child()
        .filter(|dict| root.has_tag_name("plist") && dict.has_tag_name("dict"))
        .ok_or("Invalid TextMate theme.")?;
    let rules = field(dict, "settings")
        .filter(|value| value.has_tag_name("array"))
        .ok_or("Missing TextMate theme settings.")?;
    Ok(rules
        .children()
        .filter(|rule| rule.has_tag_name("dict"))
        .take(MAX_TOKEN_RULES)
        .filter_map(|rule| {
            let settings = field(rule, "settings").filter(|value| value.has_tag_name("dict"))?;
            let text = |dict, name| {
                field(dict, name)
                    .filter(|value| value.has_tag_name("string"))
                    .and_then(|value| value.text())
            };
            let mut style = serde_json::Map::new();
            for key in ["foreground", "fontStyle"] {
                if let Some(value) = text(settings, key) {
                    style.insert(key.into(), json!(value));
                }
            }
            Some(json!({ "scope": text(rule, "scope"), "settings": style }))
        })
        .collect())
}

fn convert_package(
    bytes: Vec<u8>,
    extension: Option<&Extension>,
) -> Result<Vec<ThemeDefinition>, String> {
    let mut package = Package::open(bytes)?;
    let manifest = parse_response(package.read("extension/package.json")?)?;
    if extension.is_some_and(|extension| !extension.identity.matches(&manifest)) {
        return Err("That extension package does not match the selected Open VSX theme.".into());
    }
    let id = extension.map(Extension::id).unwrap_or_else(|| {
        let publisher = manifest["publisher"].as_str().unwrap_or("local");
        let name = manifest["name"].as_str().unwrap_or("theme");
        format!("{publisher}.{name}").to_ascii_lowercase()
    });
    let name = extension
        .map(|extension| extension.label.as_str())
        .or_else(|| manifest["displayName"].as_str())
        .or_else(|| manifest["name"].as_str())
        .unwrap_or("VS Code theme pack");
    let mut visited = HashMap::new();
    let mut themes = Vec::new();
    for contribution in contributions(&manifest)? {
        let path = normalize_path(
            contribution["path"]
                .as_str()
                .ok_or("A theme path is missing.")?,
            "extension/package.json",
        )?;
        let mut theme = package.resolve(path.clone(), &mut Vec::new())?;
        theme["displayName"] = json!(
            contribution["label"]
                .as_str()
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .unwrap_or(name)
        );
        let kind = match contribution["uiTheme"].as_str() {
            Some("vs") => Some("light"),
            Some("vs-dark") => Some("dark"),
            kind @ Some("hc-black" | "hc-light") => kind,
            _ => None,
        };
        if let Some(kind) = kind {
            theme["type"] = json!(kind);
        }
        let mut theme = vscode_theme::convert(&theme)?;
        let occurrence = visited.entry(path.clone()).or_insert(0usize);
        let source = if *occurrence == 0 {
            path
        } else {
            format!("{path}\0{occurrence}")
        };
        *occurrence += 1;
        theme.id = theme_id(&id, &source);
        themes.push(theme);
    }
    let collection = ThemeCollection {
        id: collection_id(&id),
        label: truncate_theme_name(name),
    };
    let mut labels = BTreeSet::new();
    Ok(pair_themes(&id, themes)
        .into_iter()
        .map(|mut theme| {
            let label = theme.label.clone();
            for index in 2.. {
                if labels.insert(theme.label.to_lowercase()) {
                    break;
                }
                let suffix = format!(" {index}");
                let stem: String = label.chars().take(48 - suffix.len()).collect();
                theme.label = format!("{}{suffix}", stem.trim_end());
            }
            theme.collection = Some(collection.clone());
            theme
        })
        .collect())
}

fn pair_themes(extension: &str, themes: Vec<ThemeDefinition>) -> Vec<ThemeDefinition> {
    static MODE: OnceLock<regex::Regex> = OnceLock::new();
    let mode = MODE
        .get_or_init(|| regex::Regex::new(r"(?i)\b(?:light|dark)\b").expect("appearance regex"));
    let mut groups = HashMap::<String, Vec<usize>>::new();
    for (index, theme) in themes.iter().enumerate() {
        let stem = mode
            .replace_all(&theme.label, " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if stem != theme.label && stem.bytes().any(|byte| byte.is_ascii_alphanumeric()) {
            groups.entry(stem).or_default().push(index);
        }
    }
    let mut pairs = HashMap::new();
    let mut skipped = BTreeSet::new();
    for (label, group) in groups {
        let [first, second] = group.as_slice() else {
            continue;
        };
        let (a, b) = (&themes[*first], &themes[*second]);
        if a.appearance == b.appearance {
            continue;
        }
        let (light, dark) = if a.appearance == ThemeAppearance::Light {
            (a, b)
        } else {
            (b, a)
        };
        let mut pair = light.clone();
        pair.label = label;
        let mut ids = [light.id.as_str(), dark.id.as_str()];
        ids.sort_unstable();
        pair.id = theme_id(extension, &ids.join(":"));
        pair.variants
            .insert(ThemeAppearance::Dark, dark.colors.clone());
        if let Some(syntax) = dark.syntax.as_ref().and_then(Value::as_object) {
            let mut merged = pair
                .syntax
                .take()
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default();
            merged.extend(syntax.clone());
            pair.syntax = Some(Value::Object(merged));
        }
        pairs.insert(*first, pair);
        skipped.insert(*second);
    }
    themes
        .into_iter()
        .enumerate()
        .filter_map(|(index, theme)| {
            (!skipped.contains(&index)).then(|| pairs.remove(&index).unwrap_or(theme))
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    const MANIFEST: &str = r#"{
        "publisher": "example", "name": "cedar", "version": "1.0.0", "license": "MIT",
        "contributes": { "themes": [
            { "label": "Cedar Light", "uiTheme": "vs", "path": "./themes/light.json" },
            { "label": "Cedar Dark", "uiTheme": "vs-dark", "path": "./themes/dark.json" }
        ]}
    }"#;
    const LIGHT: &str = r##"{
        // Properties may contain comments and trailing commas.
        "colors": { "editor.background": "#ebeee7", },
    }"##;
    const DARK: &str = r##"{
        "include": "./base.json",
        "colors": { "button.background": "#aaeeff" },
        "tokenColors": "./tokens.tmTheme"
    }"##;
    const BASE_THEME: &str =
        r##"{"colors":{"editor.background":"#182723","sideBar.background":"#30483f88"}}"##;
    const TOKENS: &str = r##"<?xml version="1.0"?>
        <plist version="1.0"><dict><key>settings</key><array>
            <dict><key>scope</key><string>constant.numeric</string><key>settings</key>
                <dict><key>foreground</key><string>#eadd87</string></dict></dict>
        </array></dict></plist>"##;

    fn zip(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for &(path, contents) in entries {
            zip.start_file(
                path,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
            zip.write_all(contents.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    pub(crate) fn synthetic_package() -> Vec<u8> {
        zip(&[
            ("extension/package.json", MANIFEST),
            ("extension/themes/light.json", LIGHT),
            ("extension/themes/dark.json", DARK),
            ("extension/themes/base.json", BASE_THEME),
            ("extension/themes/tokens.tmTheme", TOKENS),
        ])
    }

    #[test]
    fn eclipse_cdn_is_trusted_for_redirects_only() {
        let cdn = Url::parse("https://openvsx.eclipsecontent.org/package.vsix").unwrap();
        assert!(trusted_redirect(&cdn));
        assert!(!trusted_endpoint(&cdn));
        for endpoint in [
            "http://openvsx.eclipsecontent.org/package.vsix",
            "https://openvsx.eclipsecontent.org:444/package.vsix",
            "https://openvsx.eclipsecontent.org.example.invalid/package.vsix",
            "https://user@openvsx.eclipsecontent.org/package.vsix",
        ] {
            assert!(!trusted_redirect(&Url::parse(endpoint).unwrap()));
        }
    }

    #[tokio::test]
    async fn open_vsx_search_and_download_use_bounded_verified_requests() {
        let package = synthetic_package();
        let checksum = hex::encode(Sha256::digest(&package));
        let valid = std::sync::atomic::AtomicBool::new(true);
        let (package, checksum, valid) = (&package, &checksum, &valid);
        let detail = |license: &str| {
            json!({
                "namespace": "example", "name": "cedar", "version": "1.0.0",
                "displayName": "Cedar", "license": license,
                "files": {
                    "manifest": "https://open-vsx.org/manifest",
                    "download": "https://open-vsx.org/archive",
                    "sha256": "https://open-vsx.org/checksum",
                }
            })
            .to_string()
            .into_bytes()
        };
        let mock = |method, url: Url, cap| async move {
            assert_eq!(url.host_str(), Some("open-vsx.org"));
            Ok(match (method, url.path()) {
                (Method::GET, "/api/-/search") => {
                    assert_eq!(cap, MAX_SEARCH_BYTES);
                    assert!(
                        url.query_pairs()
                            .any(|(key, value)| key == "query" && value == "cedar & night")
                    );
                    assert!(
                        url.query_pairs()
                            .any(|(key, value)| key == "sortBy" && value == "rating")
                    );
                    br#"{"extensions":[{"namespace":"example","name":"cedar"},{"namespace":"other","name":"closed"}]}"#.to_vec()
                }
                (Method::GET, "/api/example/cedar") => detail("MIT"),
                (Method::GET, "/api/other/closed") => detail("Unverified"),
                (Method::GET, "/manifest") => {
                    assert_eq!(cap, MAX_THEME_FILE_BYTES);
                    MANIFEST.as_bytes().to_vec()
                }
                (Method::HEAD, "/archive") => {
                    assert_eq!(cap, MAX_PACKAGE_BYTES);
                    Vec::new()
                }
                (Method::GET, "/archive") => {
                    assert_eq!(cap, MAX_PACKAGE_BYTES);
                    package.clone()
                }
                (Method::GET, "/checksum") => {
                    assert_eq!(cap, 256);
                    if valid.load(std::sync::atomic::Ordering::SeqCst) {
                        checksum.as_bytes().to_vec()
                    } else {
                        vec![b'0'; 64]
                    }
                }
                _ => panic!("unexpected registry request"),
            })
        };
        assert!(trusted_url(&json!("https://open-vsx.org@other.example/archive")).is_none());
        assert!(trusted_url(&json!("https://open-vsx.org:123/archive")).is_none());

        let mut extensions = search_with("cedar & night", Sort::Rating, mock)
            .await
            .unwrap();
        assert_eq!(extensions.len(), 1);
        let extension = extensions.pop().unwrap();
        let themes = download_with(extension.clone(), mock).await.unwrap();
        let [theme] = themes.as_slice() else {
            panic!("light and dark should pair");
        };
        assert_eq!(theme.modes(), ThemeAppearance::ALL);
        let collection = theme.collection.as_ref().unwrap();
        assert_eq!(collection.id, "open-vsx:example.cedar");
        assert_eq!(
            theme.syntax.as_ref().unwrap()["dark"]["number"]["color"],
            "#eadd87"
        );
        let local = convert_local_package(package.clone()).unwrap();
        assert_eq!(local[0].id, theme.id);
        valid.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(
            download_with(extension, mock)
                .await
                .unwrap_err()
                .contains("integrity")
        );
    }

    #[test]
    fn theme_package_rejects_path_escape_cycles_and_oversized_directory_before_conversion() {
        let escaped = zip(&[
            ("extension/package.json", MANIFEST),
            (
                "extension/themes/light.json",
                r#"{"include":"../../outside.json"}"#,
            ),
        ]);
        assert!(
            convert_local_package(escaped)
                .unwrap_err()
                .contains("escapes")
        );
        let cyclic = zip(&[
            ("extension/package.json", MANIFEST),
            (
                "extension/themes/light.json",
                r#"{"include":"./light.json"}"#,
            ),
        ]);
        assert!(
            convert_local_package(cyclic)
                .unwrap_err()
                .contains("cyclic")
        );
        let mut archive = synthetic_package();
        let end = archive.len() - 22;
        let count = ((MAX_ENTRIES + 1) as u16).to_le_bytes();
        archive[end + 8..end + 10].copy_from_slice(&count);
        archive[end + 10..end + 12].copy_from_slice(&count);
        assert!(convert_local_package(archive).is_err());
    }
}
