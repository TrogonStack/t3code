//! Settings -> About -> Open source licenses. Reads the same published manifest as the web's
//! `OpenSourceLicenses.tsx`; this client does not carry a second copy of the notices.

use super::components::{card, section_with_action, tab_stop};
use super::devices_panel::widgets::{Variant, icon_button, xs_button};
use super::tokens::Tokens;
use super::*;
use crate::localization::settings_text as tr;
use gpui::ElementId;
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

const MANIFEST_PATH: &str = "/third-party-licenses.json";
const MAX_MANIFEST_BYTES: usize = 32 * 1024 * 1024;
const LIST_HEIGHT: f32 = 520.;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum EntryKind {
    Custom,
    Package,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct EntryKey {
    kind: EntryKind,
    name: String,
    version: Option<String>,
}

#[derive(Clone, Debug)]
struct LicenseEntry {
    key: EntryKey,
    bundles: Vec<String>,
    license: String,
    notice_text: String,
    source_url: Option<String>,
    search_text: String,
}

#[derive(Clone, Debug)]
struct LicenseManifest {
    entries: Vec<LicenseEntry>,
}

#[derive(Clone, Debug)]
enum LoadState {
    Loading,
    Ready(LicenseManifest),
    Failed(String),
}

#[derive(Clone)]
enum ManifestSource {
    Url(String),
    #[cfg(test)]
    Test(std::sync::Arc<dyn Fn() -> Result<LicenseManifest, String> + Send + Sync>),
}

impl ManifestSource {
    fn primary() -> Self {
        Self::Url(crate::config::primary_url())
    }
}

pub(super) struct OpenSourceLicenses {
    source: ManifestSource,
    state: LoadState,
    generation: u64,
    search: Entity<InputState>,
    search_open: bool,
    query: String,
    filtered: Vec<usize>,
    open_entry: Option<EntryKey>,
    list: ListState,
    _search_events: Subscription,
}

impl OpenSourceLicenses {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_source(ManifestSource::primary(), window, cx)
    }

    fn with_source(source: ManifestSource, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search licenses")));
        let search_events =
            cx.subscribe(&search, |this, input, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.query = input.read(cx).value().to_string();
                    this.refilter(cx);
                }
                InputEvent::Blur if this.search_open && this.query.is_empty() => {
                    this.search_open = false;
                    cx.notify();
                }
                _ => {}
            });
        let mut panel = Self {
            source,
            state: LoadState::Loading,
            generation: 0,
            search,
            search_open: false,
            query: String::new(),
            filtered: Vec::new(),
            open_entry: None,
            list: ListState::new(0, ListAlignment::Top, px(LIST_HEIGHT)),
            _search_events: search_events,
        };
        panel.reload(cx);
        panel
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.state = LoadState::Loading;
        self.filtered.clear();
        self.open_entry = None;
        self.list.reset(0);
        let source = self.source.clone();
        cx.spawn(async move |this, cx| {
            let result = load_manifest(source).await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state = match result {
                    Ok(manifest) => {
                        this.filtered = (0..manifest.entries.len()).collect();
                        this.list.reset(this.filtered.len());
                        LoadState::Ready(manifest)
                    }
                    Err(message) => LoadState::Failed(message),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let LoadState::Ready(manifest) = &self.state else {
            return;
        };
        self.filtered = filter_entries(&manifest.entries, &self.query);
        self.list.reset(self.filtered.len());
        cx.notify();
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        let handle = self.search.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        self.query.clear();
        self.search
            .update(cx, |search, cx| search.set_value(String::new(), window, cx));
        self.refilter(cx);
        window.blur(cx);
        cx.notify();
    }

    fn toggle_entry(&mut self, key: EntryKey, index: usize, cx: &mut Context<Self>) {
        let previous = self.open_entry.take();
        let closing = previous.as_ref() == Some(&key);
        self.open_entry = if closing { None } else { Some(key) };
        self.list.remeasure_items(index..index + 1);
        if let Some(previous) = previous.filter(|_| !closing) {
            let previous_index = self.filtered.iter().position(|&index| {
                self.entries_from_state()
                    .get(index)
                    .is_some_and(|entry| entry.key == previous)
            });
            if let Some(previous_index) = previous_index {
                self.list
                    .remeasure_items(previous_index..previous_index + 1);
            }
        }
        cx.notify();
    }

    fn header_action(&self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let LoadState::Ready(manifest) = &self.state else {
            return None;
        };
        let theme = Tokens::of(cx);
        let count = if self.filtered.len() == manifest.entries.len() {
            format!("{} notices", manifest.entries.len())
        } else {
            format!("{} of {}", self.filtered.len(), manifest.entries.len())
        };
        let count = div()
            .id("about-license-count")
            .debug_selector(|| "about-license-count".to_owned())
            .whitespace_nowrap()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(count);
        if !self.search_open {
            let search = icon_button("about-license-search", Variant::GhostMuted, true, cx)
                .debug_selector(|| "about-license-search".to_owned())
                .tooltip(tooltip(tr("Search licenses")))
                .child(Icon::new(IconName::Search).size(px(14.)))
                .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx)));
            return Some(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(count)
                    .child(search)
                    .into_any_element(),
            );
        }
        let input = div()
            .id("about-license-search-field")
            .debug_selector(|| "about-license-search-field".to_owned())
            .w(px(176.))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    cx.stop_propagation();
                    this.close_search(window, cx);
                }
            }))
            .child(
                Input::new(&self.search)
                    .small()
                    .prefix(Icon::new(IconName::Search).size(px(14.))),
            );
        Some(
            h_flex()
                .items_center()
                .gap_2()
                .child(count)
                .child(input)
                .into_any_element(),
        )
    }

    fn status_content(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        match &self.state {
            LoadState::Loading => div()
                .id("about-licenses-loading")
                .debug_selector(|| "about-licenses-loading".to_owned())
                .px_4()
                .py_5()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(tr("Loading open-source notices…"))
                .into_any_element(),
            LoadState::Failed(message) => {
                let retry = xs_button("about-licenses-retry", Variant::Outline, true, cx)
                    .debug_selector(|| "about-licenses-retry".to_owned())
                    .child(tr("Try again"))
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx)));
                v_flex()
                    .id("about-licenses-error")
                    .debug_selector(|| "about-licenses-error".to_owned())
                    .items_start()
                    .gap_3()
                    .px_4()
                    .py_5()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(tr("Open-source notices are unavailable")),
                            )
                            .child(
                                div()
                                    .max_w(px(672.))
                                    .text_xs()
                                    .line_height(px(18.))
                                    .text_color(theme.muted_foreground)
                                    .child(message.clone()),
                            ),
                    )
                    .child(retry)
                    .into_any_element()
            }
            LoadState::Ready(_) => self.entries_list(window, cx),
        }
    }

    fn entries_list(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let LoadState::Ready(_) = &self.state else {
            return div().into_any_element();
        };
        if self.filtered.is_empty() {
            return div()
                .id("about-licenses-no-matches")
                .debug_selector(|| "about-licenses-no-matches".to_owned())
                .px_4()
                .py_8()
                .text_center()
                .text_sm()
                .text_color(Tokens::of(cx).muted_foreground)
                .child(tr("No licenses match that search."))
                .into_any_element();
        }
        let rows = list(self.list.clone(), cx.processor(Self::entry_row)).size_full();
        let expanded = self
            .open_entry
            .as_ref()
            .and_then(|open| {
                self.filtered
                    .iter()
                    .filter_map(|&index| self.entries_from_state().get(index))
                    .find(|entry| &entry.key == open)
            })
            .map(|entry| {
                let lines = entry.notice_text.lines().count().max(1) as f32;
                24. + lines * 20.
            })
            .unwrap_or(0.);
        let height = (self.filtered.len() as f32 * 41. + expanded).clamp(40., LIST_HEIGHT);
        div()
            .id("about-licenses-list")
            .h(px(height))
            .w_full()
            .child(rows)
            .into_any_element()
    }

    fn entry_row(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(&entry_index) = self.filtered.get(index) else {
            return div().into_any_element();
        };
        let Some(entry) = self.entries_from_state().get(entry_index) else {
            return div().into_any_element();
        };
        let open = self.open_entry.as_ref() == Some(&entry.key);
        let theme = Tokens::of(cx);
        let row_id = ElementId::from(("about-license-row", index));
        let focus = tab_stop(&row_id, window, cx);
        let key = entry.key.clone();
        let click_key = key.clone();
        let (name, version) = (entry.key.name.clone(), entry.key.version.clone());
        let license = entry.license.clone();
        let bundles = format_bundles(&entry.bundles);
        let source_url = entry.source_url.clone();
        let notice_text = open.then(|| entry.notice_text.clone());
        let mut row = h_flex()
            .id(row_id.clone())
            .debug_selector({
                let id = format!("about-license-row-{index}");
                move || id.clone()
            })
            .track_focus(&focus)
            .min_h(px(40.))
            .w_full()
            .items_center()
            .gap(px(10.))
            .px_4()
            .border_b_1()
            .border_color(theme.border.opacity(0.5))
            .cursor_pointer()
            .hover(|style| style.bg(theme.muted_foreground.opacity(0.06)))
            .on_click(
                cx.listener(move |this, _, _, cx| this.toggle_entry(click_key.clone(), index, cx)),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.toggle_entry(key.clone(), index, cx);
                }
            }))
            .child(
                Icon::new(if open {
                    Icons::ChevronDown
                } else {
                    Icons::ChevronRight
                })
                .size(px(14.))
                .flex_shrink_0()
                .text_color(theme.muted_foreground),
            )
            .child(
                h_flex()
                    .min_w_0()
                    .flex_1()
                    .items_baseline()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(name),
                    )
                    .children(version.map(|version| {
                        div()
                            .flex_shrink_0()
                            .font_family("monospace")
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(version.clone())
                    })),
            )
            .child(
                div()
                    .max_w(gpui::relative(0.42))
                    .flex_shrink_0()
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("{license} · {bundles}")),
            );
        if let Some(url) = source_url {
            let source = icon_button(
                format!("about-license-source-{index}"),
                Variant::GhostMuted,
                true,
                cx,
            )
            .debug_selector({
                let id = format!("about-license-source-{index}");
                move || id.clone()
            })
            .size(px(24.))
            .mr_2()
            .flex_shrink_0()
            .tooltip(tooltip(tr("Project source")))
            .child(Icon::new(Icons::ExternalLink).size(px(12.)))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&url);
            });
            row = row.child(source);
        }
        let mut container = v_flex().w_full().child(row);
        if let Some(notice_text) = notice_text {
            container = container.child(
                div()
                    .id(format!("about-license-notice-{index}"))
                    .debug_selector({
                        let id = format!("about-license-notice-{index}");
                        move || id.clone()
                    })
                    .px_9()
                    .pt_1()
                    .pb_4()
                    .border_b_1()
                    .border_color(theme.border.opacity(0.5))
                    .font_family("monospace")
                    .text_xs()
                    .line_height(px(20.))
                    .text_color(theme.foreground.opacity(0.8))
                    .child(notice_text),
            );
        }
        container.into_any_element()
    }

    fn entries_from_state(&self) -> &[LicenseEntry] {
        match &self.state {
            LoadState::Ready(manifest) => &manifest.entries,
            _ => &[],
        }
    }
}

impl Render for OpenSourceLicenses {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::settings::sync_placeholder(&self.search, "Search licenses", window, cx);
        let action = self.header_action(window, cx);
        let body = self.status_content(window, cx);
        section_with_action(tr("Third-party notices"), action, card(cx).child(body))
    }
}

fn format_bundles(bundles: &[String]) -> String {
    bundles
        .iter()
        .map(|bundle| match bundle.as_str() {
            "android" => "Android".to_owned(),
            "assets" => "Assets".to_owned(),
            "desktop" => "Desktop".to_owned(),
            "device-tools" => "Device tools".to_owned(),
            "ios" => "iOS".to_owned(),
            "mobile" => "Mobile".to_owned(),
            "server" => "Server".to_owned(),
            "web" => "Web".to_owned(),
            other => other.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn filter_entries(entries: &[LicenseEntry], query: &str) -> Vec<usize> {
    let terms = query
        .trim()
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if terms.is_empty() {
        return (0..entries.len()).collect();
    }
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| terms.iter().all(|term| entry.search_text.contains(term)))
        .map(|(index, _)| index)
        .collect()
}

fn decode_manifest(value: Value) -> Result<LicenseManifest, String> {
    let invalid_format =
        || "The open-source license manifest has an unsupported format.".to_owned();
    let object = value.as_object().ok_or_else(invalid_format)?;
    if object.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err(invalid_format());
    }
    let values = object
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(invalid_format)?;
    let mut keys = HashSet::new();
    let mut entries = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let entry = decode_entry(value, index)?;
        if !keys.insert(entry.key.clone()) {
            return Err("The open-source license manifest contains a duplicate entry.".to_owned());
        }
        entries.push(entry);
    }
    Ok(LicenseManifest { entries })
}

fn decode_entry(value: &Value, index: usize) -> Result<LicenseEntry, String> {
    let invalid = || format!("License entry {} has an invalid shape.", index + 1);
    let object = value
        .as_object()
        .ok_or_else(|| format!("License entry {} is not an object.", index + 1))?;
    let strings = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_array)
            .filter(|values| !values.is_empty())
            .filter(|values| values.iter().all(Value::is_string))
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect::<Vec<_>>()
            })
    };
    let bundles = strings("bundles").ok_or_else(invalid)?;
    let kind = match object.get("kind").and_then(Value::as_str) {
        Some("custom") => EntryKind::Custom,
        Some("package") => EntryKind::Package,
        _ => return Err(invalid()),
    };
    let license = object
        .get("license")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?
        .to_owned();
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?
        .to_owned();
    let notice_text = object
        .get("noticeText")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?
        .to_owned();
    let source_url = match object.get("sourceUrl") {
        Some(Value::Null) => None,
        Some(Value::String(url)) if is_http_url(url) => Some(url.clone()),
        _ => return Err(invalid()),
    };
    let version = match object.get("version") {
        Some(Value::Null) => None,
        Some(Value::String(version)) => Some(version.clone()),
        _ => return Err(invalid()),
    };
    let search_text = [
        name.as_str(),
        version.as_deref().unwrap_or_default(),
        license.as_str(),
        bundles.join(" ").as_str(),
        format_bundles(&bundles).as_str(),
    ]
    .join(" ")
    .to_lowercase();
    Ok(LicenseEntry {
        key: EntryKey {
            kind,
            name,
            version,
        },
        bundles,
        license,
        notice_text,
        source_url,
        search_text,
    })
}

fn is_http_url(value: &str) -> bool {
    reqwest::Url::parse(value)
        .ok()
        .is_some_and(|url| matches!(url.scheme(), "http" | "https"))
}

async fn load_manifest(source: ManifestSource) -> Result<LicenseManifest, String> {
    match source {
        ManifestSource::Url(base) => {
            if cfg!(test) {
                return Err("The license manifest could not be loaded.".to_owned());
            }
            if base.trim().is_empty() {
                return Err("The license manifest is unavailable in this build.".to_owned());
            }
            crate::open_vsx_themes::run(fetch_manifest(base))
                .await
                .map_err(|error| {
                    if error == "Open VSX is unavailable."
                        || error == "Open VSX request did not finish."
                    {
                        "The license manifest could not be loaded.".to_owned()
                    } else {
                        error
                    }
                })
        }
        #[cfg(test)]
        ManifestSource::Test(loader) => loader(),
    }
}

async fn fetch_manifest(base: String) -> Result<LicenseManifest, String> {
    let base = reqwest::Url::parse(&base)
        .map_err(|_| "The license manifest address is not valid.".to_owned())?;
    if !matches!(base.scheme(), "http" | "https") {
        return Err("The license manifest address is not valid.".to_owned());
    }
    let url = base
        .join(MANIFEST_PATH)
        .map_err(|_| "The license manifest address is not valid.".to_owned())?;
    let response = crate::auth::http_client()
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                "The license manifest took too long to load.".to_owned()
            } else {
                "The license manifest could not be loaded.".to_owned()
            }
        })?;
    if !response.status().is_success() {
        return Err(format!(
            "The license manifest request failed with status {}.",
            response.status().as_u16()
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_MANIFEST_BYTES as u64)
    {
        return Err("The license manifest is too large.".to_owned());
    }
    let mut bytes = Vec::new();
    let mut response = response;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "The license manifest could not be loaded.".to_owned())?
    {
        if chunk.len() > MAX_MANIFEST_BYTES.saturating_sub(bytes.len()) {
            return Err("The license manifest is too large.".to_owned());
        }
        bytes.extend_from_slice(&chunk);
    }
    let value = serde_json::from_slice(&bytes)
        .map_err(|_| "The license manifest could not be parsed.".to_owned())?;
    decode_manifest(value)
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{click, draw};
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const CONFIG: &str = include_str!("../../../../../third-party-licenses.config.json");
    const MIT: &str = include_str!("../../../../../third-party-licenses/spdx/v3.28.0/MIT.json");

    fn fixture_manifest() -> LicenseManifest {
        let config: Value = serde_json::from_str(CONFIG).unwrap();
        let license_text = serde_json::from_str::<Value>(MIT).unwrap()["licenseText"]
            .as_str()
            .unwrap()
            .to_owned();
        let entries = config["customNotices"]
            .as_array()
            .unwrap()
            .iter()
            .take(2)
            .map(|notice| {
                serde_json::json!({
                    "bundles": notice["bundles"],
                    "kind": "custom",
                    "license": notice["license"],
                    "name": notice["name"],
                    "noticeText": license_text,
                    "sourceUrl": notice["sourceUrl"],
                    "version": notice.get("version").cloned().unwrap_or(Value::Null),
                })
            })
            .collect::<Vec<_>>();
        decode_manifest(serde_json::json!({
            "schemaVersion": 1,
            "entries": entries,
        }))
        .unwrap()
    }

    #[test]
    fn filtering_uses_the_web_fields_and_bundle_labels() {
        let manifest = fixture_manifest();
        let first = &manifest.entries[0];
        let query = first.key.name.to_lowercase();
        assert_eq!(filter_entries(&manifest.entries, &query), vec![0]);
        assert_eq!(filter_entries(&manifest.entries, "desktop"), vec![0, 1]);
        assert!(filter_entries(&manifest.entries, "no such notice").is_empty());
    }

    #[test]
    fn decoding_rejects_unsafe_source_urls() {
        let manifest = fixture_manifest();
        let mut value = serde_json::json!({
            "schemaVersion": 1,
            "entries": [{
                "bundles": manifest.entries[0].bundles,
                "kind": "custom",
                "license": manifest.entries[0].license,
                "name": manifest.entries[0].key.name,
                "noticeText": manifest.entries[0].notice_text,
                "sourceUrl": "javascript:alert(1)",
                "version": manifest.entries[0].key.version,
            }],
        });
        assert!(decode_manifest(value.clone()).is_err());
        value["entries"][0]["sourceUrl"] = Value::Null;
        assert!(decode_manifest(value).is_ok());
    }

    #[tokio::test]
    async fn fetch_reads_the_published_manifest_path() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let manifest = fixture_manifest();
        let entries = manifest
            .entries
            .iter()
            .map(|entry| {
                serde_json::json!({
                    "bundles": entry.bundles,
                    "kind": "custom",
                    "license": entry.license,
                    "name": entry.key.name,
                    "noticeText": entry.notice_text,
                    "sourceUrl": entry.source_url,
                    "version": entry.key.version,
                })
            })
            .collect::<Vec<_>>();
        let body = serde_json::to_vec(&serde_json::json!({
            "schemaVersion": 1,
            "entries": entries,
        }))
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await.unwrap());
            }
            assert!(request.starts_with(b"GET /third-party-licenses.json "));
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(&body).await.unwrap();
        });

        let loaded = fetch_manifest(base).await.unwrap();
        server.await.unwrap();
        assert_eq!(loaded.entries.len(), 2);
        assert_eq!(loaded.entries[0].key.name, manifest.entries[0].key.name);
    }

    #[gpui::test]
    fn search_count_no_matches_and_collapsible_notices_render(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let manifest = fixture_manifest();
        let expected_name = manifest.entries[0].key.name.clone();
        let loader = Arc::new({
            let manifest = manifest.clone();
            move || Ok(manifest.clone())
        });
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let mut panel =
                OpenSourceLicenses::with_source(ManifestSource::Test(loader), window, cx);
            panel.generation = 0;
            panel.filtered = (0..manifest.entries.len()).collect();
            panel.list.reset(manifest.entries.len());
            panel.state = LoadState::Ready(manifest.clone());
            panel
        });
        draw(cx);
        assert!(cx.debug_bounds("about-license-count").is_some());
        assert!(cx.debug_bounds("about-license-row-0").is_some());
        assert!(cx.debug_bounds("about-license-notice-0").is_none());

        click(cx, "about-license-row-0");
        assert!(cx.debug_bounds("about-license-notice-0").is_some());
        assert!(cx.debug_bounds("about-license-source-0").is_some());
        click(cx, "about-license-row-1");
        assert!(cx.debug_bounds("about-license-notice-0").is_none());
        assert!(cx.debug_bounds("about-license-notice-1").is_some());
        click(cx, "about-license-row-0");
        assert!(cx.debug_bounds("about-license-notice-1").is_none());
        assert!(cx.debug_bounds("about-license-notice-0").is_some());
        click(cx, "about-license-row-0");
        assert!(cx.debug_bounds("about-license-notice-0").is_none());
        click(cx, "about-license-row-0");
        assert!(cx.debug_bounds("about-license-notice-0").is_some());
        let source = manifest.entries[0].source_url.clone().unwrap();
        click(cx, "about-license-source-0");
        assert_eq!(cx.opened_url().as_deref(), Some(source.as_str()));

        click(cx, "about-license-search");
        assert!(cx.debug_bounds("about-license-search-field").is_some());
        assert!(cx.update(|window, cx| {
            panel
                .read(cx)
                .search
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        }));
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.query = expected_name.to_lowercase();
                panel.search.update(cx, |search, cx| {
                    search.set_value(expected_name.clone(), window, cx)
                });
                panel.refilter(cx);
            });
        });
        draw(cx);
        assert!(cx.debug_bounds("about-license-row-0").is_some());
        assert!(cx.debug_bounds("about-license-row-1").is_none());

        panel.update(cx, |panel, cx| {
            panel.query = "no such notice".to_owned();
            panel.refilter(cx);
        });
        draw(cx);
        assert!(cx.debug_bounds("about-licenses-no-matches").is_some());
    }

    #[gpui::test]
    fn error_retry_reloads_and_loading_state_is_visible(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let attempts = Arc::new(AtomicUsize::new(0));
        let manifest = fixture_manifest();
        let loader = Arc::new({
            let attempts = attempts.clone();
            move || {
                let attempt = attempts.fetch_add(1, Ordering::SeqCst);
                if attempt == 0 {
                    Err("The license manifest could not be loaded.".to_owned())
                } else {
                    Ok(manifest.clone())
                }
            }
        });
        let (panel, cx) = cx.add_window_view(|window, cx| {
            OpenSourceLicenses::with_source(ManifestSource::Test(loader), window, cx)
        });
        draw(cx);
        assert!(cx.debug_bounds("about-licenses-error").is_some());
        assert!(cx.debug_bounds("about-licenses-retry").is_some());

        panel.update(cx, |panel, _| panel.state = LoadState::Loading);
        draw(cx);
        assert!(cx.debug_bounds("about-licenses-loading").is_some());

        panel.update(cx, |panel, _| {
            panel.state = LoadState::Failed("The license manifest could not be loaded.".into())
        });
        draw(cx);
        click(cx, "about-licenses-retry");
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        cx.update(|_, cx| {
            assert!(matches!(panel.read(cx).state, LoadState::Ready(_)));
            assert_eq!(panel.read(cx).filtered.len(), 2);
        });
        assert!(cx.debug_bounds("about-license-row-0").is_some());
    }
}
