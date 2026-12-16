//! Choose file (`ProjectFaviconPickerDialog`). The listing is `projects.searchEntries` with
//! `imageOnly`, the size and type check is `filesystem.getMetadata`, and the save is
//! `project.update` with `faviconPath` set and `projectIcon` cleared. Search and metadata go to
//! the environment that owns the checkout.

use super::*;
use crate::connection::command_id;
use crate::favicon::MAX_IMAGE_BYTES;
use crate::localization::{format_slots, key_or_text, settings_text as tr};

const SEARCH_LIMIT: u64 = 200;
const METADATA_PATH_MAX: usize = 4096;
/// Extensions `isProjectFaviconPath` accepts, including `.icns`.
const IMAGE_EXTENSIONS: &[&str] = &[
    "avif", "bmp", "gif", "heic", "heif", "ico", "icns", "jfif", "jpeg", "jpg", "png", "svg",
    "tif", "tiff", "webp",
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileTarget {
    environment: String,
    label: String,
    project_id: String,
    root: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ListedFile {
    path: String,
    /// Came from `projects.searchEntries` on the owning environment, not from an injected panel.
    from_server: bool,
}

#[derive(Clone, Debug)]
pub(super) struct FilePicker {
    project_name: String,
    source: FileTarget,
    writes: Vec<FileTarget>,
    can_search: bool,
    query: String,
    sent_query: Option<String>,
    search: Option<u64>,
    entries: Vec<ListedFile>,
    injected: Option<Vec<String>>,
    status: Option<String>,
    read: Option<(u64, String)>,
    prompt: Option<u64>,
    highlight: usize,
}

impl ProjectsPanel {
    pub(super) fn open_file_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file_picker_from(None, window, cx);
    }

    /// Shows these paths instead of searching. Selection still reads metadata on the owning
    /// environment, except a path this machine must not send there.
    #[cfg(test)]
    pub(super) fn inject_file_panel(
        &mut self,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file_picker_from(Some(paths), window, cx);
    }

    fn open_file_picker_from(
        &mut self,
        injected: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit_group(cx) || self.icon_saving() {
            return;
        }
        let Some(entry) = self.selected(cx).cloned() else {
            return;
        };
        let checkouts = self.checkouts(cx);
        let Some(source_index) = file_source_index(&checkouts, |environment| {
            self.environment(environment, cx)
                .is_some_and(|environment| environment.connected)
        }) else {
            return;
        };
        let source = file_target(&checkouts[source_index]);
        let writes: Vec<FileTarget> = checkouts.iter().map(file_target).collect();
        let (can_search, status) = self.file_search_access(&source, cx);
        self.file_query.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
        });
        self.file_picker = Some(FilePicker {
            project_name: entry.title,
            source,
            writes,
            can_search: can_search && injected.is_none(),
            query: String::new(),
            sent_query: None,
            search: None,
            entries: Vec::new(),
            injected,
            status,
            read: None,
            prompt: None,
            highlight: 0,
        });
        self.request_file_search(cx);
        cx.notify();
    }

    fn file_search_access(&self, source: &FileTarget, cx: &App) -> (bool, Option<String>) {
        let Some(environment) = self.environment(&source.environment, cx) else {
            return (
                false,
                Some("This connection cannot search host files.".to_owned()),
            );
        };
        if !environment.connected {
            return (
                false,
                Some(
                    crate::localization::format(
                        "12c17fc60b42a941",
                        &[("environment", &source.label)],
                    )
                    .unwrap_or_else(|| format!("Connect {} and try again.", source.label)),
                ),
            );
        }
        if !environment.permission.grants_named("filesystem:read") {
            return (
                false,
                Some("This connection cannot search host files.".to_owned()),
            );
        }
        (true, None)
    }

    #[cfg(test)]
    pub(super) fn file_picker_paths_for_test(&self) -> Option<Vec<String>> {
        self.file_picker.as_ref().map(|picker| {
            visible_files(picker)
                .into_iter()
                .map(|file| file.path)
                .collect()
        })
    }

    pub(super) fn file_icon_reading(&self) -> bool {
        self.file_picker
            .as_ref()
            .is_some_and(|picker| picker.read.is_some())
    }

    fn file_targets_current(&self, picker: &FilePicker, cx: &App) -> bool {
        self.can_edit_group(cx)
            && self.file_search_access(&picker.source, cx).0
            && self
                .checkouts(cx)
                .iter()
                .map(file_target)
                .eq(picker.writes.iter().cloned())
    }

    fn can_pick_external_file(&self, picker: &FilePicker, cx: &App) -> bool {
        self.local_server_managed
            && picker.source.environment == "primary"
            && picker.writes.iter().all(|target| {
                target.environment == "primary" && std::path::Path::new(&target.root).is_absolute()
            })
            && self.environment("primary", cx).is_some_and(|environment| {
                url::Url::parse(&environment.display_url)
                    .is_ok_and(|url| crate::settings_access::is_loopback_url(&url))
            })
            && self.file_targets_current(picker, cx)
    }

    fn pick_external_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.file_picker.as_ref() else {
            return;
        };
        if picker.prompt.is_some()
            || picker.read.is_some()
            || !self.can_pick_external_file(picker, cx)
        {
            return;
        }
        let token = model::next_token();
        if let Some(picker) = &mut self.file_picker {
            picker.prompt = Some(token);
            picker.status = None;
        }
        cx.notify();
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Choose project icon").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = picked.await;
            this.update(cx, |this, cx| {
                let Some(picker) = this
                    .file_picker
                    .as_ref()
                    .filter(|picker| picker.prompt == Some(token))
                else {
                    return;
                };
                if !this.can_pick_external_file(picker, cx) {
                    this.file_picker = None;
                    cx.notify();
                    return;
                }
                let Some(picker) = this.file_picker.as_mut() else {
                    return;
                };
                picker.prompt = None;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.first() {
                            if let Some(path) = path.to_str().filter(|_| path.is_absolute()) {
                                this.select_file(
                                    ListedFile {
                                        path: path.to_owned(),
                                        from_server: false,
                                    },
                                    cx,
                                );
                                return;
                            }
                            picker.status = Some("Could not read the image.".to_owned());
                        }
                    }
                    Ok(Err(error)) => {
                        picker.status = Some(format!("Could not open image picker: {error}"));
                    }
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn request_file_search(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.file_picker.as_ref() else {
            return;
        };
        if picker.injected.is_some() || !picker.can_search || picker.search.is_some() {
            return;
        }
        let query = normalize_query(&picker.query);
        let payload = search_payload(&picker.source.root, &query);
        let environment = picker.source.environment.clone();
        let sender = self.sender_for(&environment);
        let token = model::next_token();
        let sent = sender.is_some_and(|sender| {
            sender
                .try_send(Action::Call {
                    token,
                    call: Call::SearchEntries,
                    payload,
                })
                .is_ok()
        });
        let Some(picker) = self.file_picker.as_mut() else {
            return;
        };
        if sent {
            picker.search = Some(token);
            picker.sent_query = Some(query);
        } else {
            picker.status = Some("Could not send the request".to_owned());
        }
        cx.notify();
    }

    pub(super) fn file_query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        let search = {
            let Some(picker) = self.file_picker.as_mut() else {
                return;
            };
            if picker.query == query {
                return;
            }
            picker.query = query;
            picker.highlight = 0;
            let search = picker.injected.is_none() && picker.search.is_none();
            if search {
                picker.status = None;
            } else if picker.injected.is_some() {
                picker.status = None;
                cx.notify();
            } else {
                cx.notify();
            }
            search
        };
        if search {
            self.request_file_search(cx);
        }
    }

    pub(super) fn file_picker_settled(
        &mut self,
        token: u64,
        event: &CallEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(picker) = self.file_picker.as_ref() else {
            return false;
        };
        let search = picker.search == Some(token);
        let read = picker
            .read
            .as_ref()
            .is_some_and(|(pending, _)| *pending == token);
        if !search && !read {
            return false;
        }
        if matches!(event, CallEvent::Progress(_)) {
            return true;
        }
        if !self.file_targets_current(picker, cx) {
            self.file_picker = None;
            cx.notify();
            return true;
        }
        let result = match event {
            CallEvent::Done(value) => Ok(value.clone()),
            CallEvent::Failed(message) => Err(message.clone()),
            CallEvent::Progress(_) => return true,
        };
        if search {
            self.finish_file_search(token, result, cx);
        } else {
            self.finish_file_read(token, result, cx);
        }
        true
    }

    fn finish_file_search(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.file_picker.as_mut() else {
            return;
        };
        if picker.search != Some(token) || picker.injected.is_some() {
            return;
        }
        picker.search = None;
        match result {
            Ok(value) => {
                picker.entries = image_paths(&value);
                picker.highlight = 0;
                picker.status = None;
            }
            Err(message) => {
                picker.entries.clear();
                picker.status = Some(message);
            }
        }
        let retry = picker.sent_query.as_deref() != Some(normalize_query(&picker.query).as_str());
        cx.notify();
        if retry {
            self.request_file_search(cx);
        }
    }

    fn finish_file_read(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let outcome = {
            let Some(picker) = self.file_picker.as_mut() else {
                return;
            };
            let Some((pending, path)) = picker.read.clone() else {
                return;
            };
            if pending != token {
                return;
            }
            picker.read = None;
            match result {
                Ok(value) => check_metadata(&path, &value)
                    .map(|()| path)
                    .map_err(str::to_owned),
                Err(message) => Err(if message.is_empty() {
                    "Could not read the image.".to_owned()
                } else {
                    format!("Could not read the image: {message}")
                }),
            }
        };
        match outcome {
            Ok(path) => self.commit_favicon(&path, cx),
            Err(message) => {
                if let Some(picker) = self.file_picker.as_mut() {
                    picker.status = Some(message);
                }
                cx.notify();
            }
        }
    }

    fn select_listed_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(picker) = self.file_picker.as_ref() else {
            return;
        };
        if picker.search.is_some() || picker.read.is_some() || picker.prompt.is_some() {
            return;
        }
        let Some(file) = visible_files(picker).into_iter().nth(index) else {
            return;
        };
        self.select_file(file, cx);
    }

    pub(super) fn select_highlighted_file(&mut self, cx: &mut Context<Self>) {
        let highlight = self
            .file_picker
            .as_ref()
            .map(|picker| picker.highlight)
            .unwrap_or(0);
        self.select_listed_file(highlight, cx);
    }

    fn select_file(&mut self, file: ListedFile, cx: &mut Context<Self>) {
        let Some(picker) = self.file_picker.as_ref() else {
            return;
        };
        if !self.file_targets_current(picker, cx) {
            self.file_picker = None;
            cx.notify();
            return;
        }
        if let Err(message) = selection_allowed(&picker.source, &picker.writes, &file) {
            if let Some(picker) = self.file_picker.as_mut() {
                picker.status = Some(message.to_owned());
            }
            cx.notify();
            return;
        }
        let Some(payload) = metadata_payload(&picker.source.root, &file.path) else {
            if let Some(picker) = self.file_picker.as_mut() {
                picker.status = Some("Could not read the image.".to_owned());
            }
            cx.notify();
            return;
        };
        let environment = picker.source.environment.clone();
        let path = file.path.clone();
        let sender = self.sender_for(&environment);
        let token = model::next_token();
        let sent = sender.is_some_and(|sender| {
            sender
                .try_send(Action::Call {
                    token,
                    call: Call::GetMetadata,
                    payload,
                })
                .is_ok()
        });
        let Some(picker) = self.file_picker.as_mut() else {
            return;
        };
        if sent {
            picker.read = Some((token, path));
            picker.status = None;
        } else {
            picker.status = Some("Could not read the image.".to_owned());
        }
        cx.notify();
    }

    fn commit_favicon(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(writes) = self
            .file_picker
            .as_ref()
            .map(|picker| picker.writes.clone())
        else {
            return;
        };
        self.error = None;
        let fields = json!({ "faviconPath": path, "projectIcon": Value::Null });
        let mut sent = false;
        for target in &writes {
            let payload = model::update_payload(&target.project_id, command_id(), fields.clone());
            if let Some(token) = self.send_to(
                &target.environment,
                &target.project_id,
                payload,
                PROJECT_ICON_FAILURE,
            ) {
                self.pending.insert(token, PROJECT_ICON_FAILURE);
                sent = true;
            }
        }
        if sent {
            self.file_picker = None;
        }
        cx.notify();
    }

    pub(super) fn file_picker_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picker = self.file_picker.clone()?;
        let theme = Tokens::of(cx);
        let files = visible_files(&picker);
        let pending = picker.search.is_some() || picker.read.is_some() || picker.prompt.is_some();
        let mut browser = v_flex().min_h(px(160.)).gap_0();
        if let Some(status) = &picker.status {
            browser = browser.child(
                div()
                    .px_2()
                    .py(px(6.))
                    .text_sm()
                    .text_color(theme.destructive)
                    .debug_selector(|| "project-file-picker-status".to_owned())
                    .child(tr(status)),
            );
        }
        if files.is_empty() && picker.status.is_none() {
            let message = if picker.search.is_some() {
                if normalize_query(&picker.query).is_empty() {
                    tr("Indexing project files…")
                } else {
                    tr("Searching project files…")
                }
            } else if normalize_query(&picker.query).is_empty() {
                tr("No image files found.")
            } else {
                tr("No matching image files.")
            };
            browser = browser.child(
                div()
                    .px_2()
                    .py(px(6.))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .debug_selector(|| "project-file-picker-status".to_owned())
                    .child(message),
            );
        }
        let shown = files.len().min(100);
        for (index, file) in files.iter().take(shown).enumerate() {
            let name = file_name(&file.path).to_owned();
            let path = file.path.clone();
            let highlighted = index == picker.highlight;
            browser = browser.child(
                h_flex()
                    .id(("project-file-entry", index))
                    .debug_selector(|| format!("project-file-entry-{index}"))
                    .gap_2()
                    .items_center()
                    .px_2()
                    .py(px(6.))
                    .rounded(px(6.))
                    .when(highlighted, |row| row.bg(theme.accent))
                    .when(!pending, |row| row.cursor_pointer())
                    .hover(|style| style.bg(theme.accent))
                    .child(
                        Icon::new(Icons::File)
                            .size(px(16.))
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().truncate().text_sm().child(name))
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(path),
                            ),
                    )
                    .when(!pending, |row| {
                        row.on_click(cx.listener(move |this, _, _, cx| {
                            this.select_listed_file(index, cx);
                        }))
                    }),
            );
        }
        if files.len() > shown {
            browser = browser.child(
                div()
                    .px_2()
                    .py(px(6.))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child({
                        let remaining = (files.len() - shown).to_string();
                        format_slots("a4203e75586b0b84", &[&remaining]).unwrap_or_else(|| {
                            format!(
                                "{} more. Keep typing to narrow the list.",
                                files.len() - shown
                            )
                        })
                    }),
            );
        }

        let input = sm_field(
            &self.file_query,
            false,
            false,
            picker.read.is_some(),
            window,
            cx,
        );
        let body = vec![
            v_flex()
                .gap_1()
                .child(input)
                .debug_selector(|| "project-file-picker".to_owned())
                .into_any_element(),
            browser.into_any_element(),
        ];
        let can_select = !files.is_empty() && !pending;
        let cancel = cx.entity();
        let mut footer = vec![
            button(
                "project-file-close",
                Variant::Outline,
                !picker.read.is_some(),
                cx,
            )
            .debug_selector(|| "project-file-close".to_owned())
            .child(key_or_text("f7aa6eae5fea91c5", "Close"))
            .on_click(move |_, _, cx| {
                cancel.update(cx, |this, cx| {
                    if this
                        .file_picker
                        .as_ref()
                        .is_some_and(|picker| picker.read.is_some())
                    {
                        return;
                    }
                    this.file_picker = None;
                    cx.notify();
                })
            })
            .into_any_element(),
            {
                let select = button("project-file-select", Variant::Primary, can_select, cx)
                    .debug_selector(|| "project-file-select".to_owned())
                    .child(
                        div()
                            .debug_selector(|| {
                                format!("project-file-select-label-{}", tr("Select icon"))
                            })
                            .child(tr("Select icon")),
                    );
                if can_select {
                    select
                        .on_click(cx.listener(|this, _, _, cx| this.select_highlighted_file(cx)))
                        .into_any_element()
                } else {
                    select.into_any_element()
                }
            },
        ];
        if self.can_pick_external_file(&picker, cx) {
            let enabled = picker.read.is_none() && picker.prompt.is_none();
            footer.insert(
                0,
                button("project-file-native", Variant::Outline, enabled, cx)
                    .debug_selector(|| "project-file-native".to_owned())
                    .child(if cfg!(target_os = "macos") {
                        "Open in Finder"
                    } else {
                        "Browse files"
                    })
                    .when(enabled, |button| {
                        button.on_click(
                            cx.listener(|this, _, window, cx| this.pick_external_file(window, cx)),
                        )
                    })
                    .into_any_element(),
            );
        }
        let dismiss = cx.entity();
        let title = picker.project_name;
        Some(dialog_of(
            "project-file-picker-dialog",
            DIALOG_WIDTH,
            tr("Choose project icon"),
            title,
            body,
            footer,
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    if this
                        .file_picker
                        .as_ref()
                        .is_some_and(|picker| picker.read.is_some())
                    {
                        return;
                    }
                    this.file_picker = None;
                    cx.notify();
                })
            },
            cx,
        ))
    }
}

fn file_target(checkout: &Checkout) -> FileTarget {
    FileTarget {
        environment: checkout.environment.clone(),
        label: checkout.label.clone(),
        project_id: checkout.member.id.clone(),
        root: checkout.member.root.clone(),
    }
}

fn file_source_index(checkouts: &[Checkout], connected: impl Fn(&str) -> bool) -> Option<usize> {
    checkouts
        .iter()
        .position(|checkout| connected(&checkout.environment))
        .or_else(|| (!checkouts.is_empty()).then_some(0))
}

fn visible_files(picker: &FilePicker) -> Vec<ListedFile> {
    let query = normalize_query(&picker.query).to_lowercase();
    let source: Vec<ListedFile> = if let Some(paths) = &picker.injected {
        paths
            .iter()
            .map(|path| ListedFile {
                path: path.trim().to_owned(),
                from_server: false,
            })
            .collect()
    } else {
        picker.entries.clone()
    };
    source
        .into_iter()
        .filter(|file| is_image_path(&file.path))
        .filter(|file| {
            query.is_empty()
                || file.path.to_lowercase().contains(&query)
                || file_name(&file.path).to_lowercase().contains(&query)
        })
        .take(SEARCH_LIMIT as usize)
        .collect()
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn is_image_path(path: &str) -> bool {
    let extension = file_name(path)
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or("");
    IMAGE_EXTENSIONS
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
}

fn is_absolute_path(path: &str) -> bool {
    let path = path.trim();
    path.starts_with('/')
        || path.starts_with('\\')
        || path == "~"
        || path.starts_with("~/")
        || path.starts_with("~\\")
        || windows_drive(path)
}

fn windows_drive(path: &str) -> bool {
    let mut chars = path.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.next() == Some(':')
        && matches!(chars.next(), Some('\\') | Some('/'))
}

fn normalize_query(query: &str) -> String {
    query.trim().chars().take(256).collect()
}

/// `ProjectSearchEntriesInput`: `cwd`, `query`, `limit`, `kind`, and `imageOnly` only.
fn search_payload(cwd: &str, query: &str) -> Value {
    json!({
        "cwd": cwd,
        "query": normalize_query(query),
        "limit": SEARCH_LIMIT,
        "kind": "file",
        "imageOnly": true,
    })
}

fn join_root(root: &str, path: &str) -> String {
    let root = root.trim_end_matches(['/', '\\']);
    let path = path.trim_start_matches(['/', '\\']);
    let separator = if root.contains('\\') && !root.contains('/') {
        '\\'
    } else {
        '/'
    };
    format!("{root}{separator}{path}")
}

/// `FilesystemGetMetadataInput` for one anchored path. Relative paths join the checkout root.
fn metadata_payload(root: &str, path: &str) -> Option<Value> {
    let full = if is_absolute_path(path) {
        path.trim().to_owned()
    } else {
        join_root(root, path.trim())
    };
    if full.is_empty() || full.chars().count() > METADATA_PATH_MAX {
        return None;
    }
    Some(json!({ "paths": [full] }))
}

fn selection_allowed(
    source: &FileTarget,
    writes: &[FileTarget],
    file: &ListedFile,
) -> Result<(), &'static str> {
    if !is_image_path(&file.path) {
        return Err("Choose an image file.");
    }
    let path_environment = if file.from_server {
        source.environment.as_str()
    } else {
        "primary"
    };
    if is_absolute_path(&file.path)
        && (source.environment != path_environment
            || writes
                .iter()
                .any(|target| target.environment != path_environment))
    {
        return Err("Choose a file from this checkout.");
    }
    Ok(())
}

fn image_paths(value: &Value) -> Vec<ListedFile> {
    let Some(entries) = value.get("entries").and_then(Value::as_array) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| {
            if entry.get("kind").and_then(Value::as_str) != Some("file") {
                return None;
            }
            let path = entry.get("path").and_then(Value::as_str)?.trim();
            if path.is_empty() || !is_image_path(path) {
                return None;
            }
            Some(ListedFile {
                path: path.to_owned(),
                from_server: true,
            })
        })
        .take(SEARCH_LIMIT as usize)
        .collect()
}

fn check_metadata(path: &str, value: &Value) -> Result<(), &'static str> {
    if !is_image_path(path) {
        return Err("Choose an image file.");
    }
    let Some(entry) = value
        .get("entries")
        .and_then(Value::as_array)
        .and_then(|entries| entries.first())
        .filter(|entry| !entry.is_null())
    else {
        return Err("Could not read the image.");
    };
    if entry.get("kind").and_then(Value::as_str) != Some("file") {
        return Err("Could not read the image.");
    }
    let Some(bytes) = entry.get("byteLength").and_then(Value::as_u64) else {
        return Err("Could not read the image.");
    };
    if bytes > MAX_IMAGE_BYTES as u64 {
        return Err("This image is too large.");
    }
    if let Some(mime) = entry.get("mimeType").and_then(Value::as_str) {
        let mime = mime
            .split(';')
            .next()
            .unwrap_or(mime)
            .trim()
            .to_ascii_lowercase();
        if !mime.is_empty() && !mime.starts_with("image/") && !is_generic_mime(&mime) {
            return Err("Choose an image file.");
        }
    }
    Ok(())
}

fn is_generic_mime(mime: &str) -> bool {
    matches!(
        mime,
        "application/octet-stream" | "binary/octet-stream" | "application/unknown"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(environment: &str, root: &str) -> FileTarget {
        FileTarget {
            environment: environment.to_owned(),
            label: environment.to_owned(),
            project_id: "project".to_owned(),
            root: root.to_owned(),
        }
    }

    fn listed(path: &str, from_server: bool) -> ListedFile {
        ListedFile {
            path: path.to_owned(),
            from_server,
        }
    }

    #[test]
    fn search_payload_matches_the_web_image_query() {
        assert_eq!(
            search_payload("/work/target", "  Icon  "),
            json!({
                "cwd": "/work/target",
                "query": "Icon",
                "limit": 200,
                "kind": "file",
                "imageOnly": true,
            })
        );
        assert_eq!(
            normalize_query(&format!(" {} ", "a".repeat(300)))
                .chars()
                .count(),
            256
        );
    }

    #[test]
    fn metadata_anchors_relative_paths_and_keeps_absolute_ones() {
        assert_eq!(
            metadata_payload("/work/target", "public/icon.png"),
            Some(json!({ "paths": ["/work/target/public/icon.png"] }))
        );
        assert_eq!(
            metadata_payload(r"C:\work", r"public\icon.png"),
            Some(json!({ "paths": [r"C:\work\public\icon.png"] }))
        );
        assert_eq!(
            metadata_payload("/work/target", "/elsewhere/icon.png"),
            Some(json!({ "paths": ["/elsewhere/icon.png"] }))
        );
        assert!(metadata_payload("/work", &format!("{}/x.png", "a".repeat(5000))).is_none());
    }

    #[test]
    fn image_listing_drops_other_kinds_and_extensions() {
        let listed = image_paths(&json!({
            "entries": [
                { "path": "notes.txt", "kind": "file" },
                { "path": "public", "kind": "directory" },
                { "path": " public/icon.PNG ", "kind": "file" },
                { "path": "assets/logo.icns", "kind": "file" }
            ]
        }));
        assert_eq!(
            listed,
            vec![
                ListedFile {
                    path: "public/icon.PNG".to_owned(),
                    from_server: true,
                },
                ListedFile {
                    path: "assets/logo.icns".to_owned(),
                    from_server: true,
                },
            ]
        );
    }

    #[test]
    fn metadata_rejects_the_wrong_type_and_oversized_images() {
        let png =
            json!({ "entries": [{ "kind": "file", "byteLength": 12, "mimeType": "image/png" }] });
        assert!(check_metadata("icon.png", &png).is_ok());
        assert_eq!(
            check_metadata("icon.png", &json!({ "entries": [null] })).unwrap_err(),
            "Could not read the image."
        );
        assert_eq!(
            check_metadata(
                "icon.png",
                &json!({ "entries": [{ "kind": "file", "byteLength": MAX_IMAGE_BYTES + 1 }] })
            )
            .unwrap_err(),
            "This image is too large."
        );
        assert_eq!(
            check_metadata(
                "icon.png",
                &json!({ "entries": [{ "kind": "file", "byteLength": 4, "mimeType": "application/pdf" }] })
            )
            .unwrap_err(),
            "Choose an image file."
        );
        assert!(
            check_metadata(
                "icon.svg",
                &json!({ "entries": [{ "kind": "file", "byteLength": 4, "mimeType": "application/octet-stream" }] })
            )
            .is_ok()
        );
        assert_eq!(
            check_metadata("notes.txt", &png).unwrap_err(),
            "Choose an image file."
        );
    }

    #[test]
    fn absolute_paths_stay_on_their_owning_environment() {
        let local = target("primary", "/work/target");
        let remote = target("linked", "/srv/repo");
        assert!(
            selection_allowed(&local, &[local.clone()], &listed("public/icon.png", true)).is_ok()
        );
        assert!(
            selection_allowed(&remote, &[remote.clone()], &listed("public/icon.png", true)).is_ok()
        );
        assert!(
            selection_allowed(
                &local,
                &[local.clone()],
                &listed("/work/target/icon.png", false)
            )
            .is_ok()
        );
        assert_eq!(
            selection_allowed(&remote, &[remote.clone()], &listed("/tmp/icon.png", false))
                .unwrap_err(),
            "Choose a file from this checkout."
        );
        assert_eq!(
            selection_allowed(
                &local,
                &[local.clone(), remote.clone()],
                &listed("/tmp/icon.png", false)
            )
            .unwrap_err(),
            "Choose a file from this checkout."
        );
        assert!(
            selection_allowed(
                &remote,
                &[remote.clone()],
                &listed("/srv/repo/icon.png", true)
            )
            .is_ok()
        );
        assert_eq!(
            selection_allowed(
                &remote,
                &[remote.clone(), local],
                &listed("/srv/repo/icon.png", true)
            )
            .unwrap_err(),
            "Choose a file from this checkout."
        );
    }

    fn grant_project_writes(panel: &Entity<ProjectsPanel>, cx: &mut gpui::VisualTestContext) {
        let scope = cx.update(|_, cx| panel.read(cx).scope.clone());
        cx.update(|_, cx| {
            scope.update(cx, |scope, cx| {
                let mut data = scope.data().clone();
                for environment in &mut data.environments {
                    environment.permission = crate::permissions::PermissionState::Known(
                        crate::permissions::SessionGrants::from_permissions(vec![
                            crate::permissions::ScopeRequirement::OrchestrationOperate
                                .as_str()
                                .to_owned(),
                            crate::permissions::ScopeRequirement::SettingsWrite
                                .as_str()
                                .to_owned(),
                        ]),
                    );
                }
                scope.set_data(data, cx);
            });
        });
    }

    #[gpui::test]
    fn file_picker_follow_a_runtime_language_switch(cx: &mut gpui::TestAppContext) {
        let _english = crate::localization::test_locale("en");
        let (panel, _calls, cx) = super::super::tests::panel(cx);
        grant_project_writes(&panel, cx);
        super::super::tests::draw(cx);
        assert!(
            cx.debug_bounds("project-repositories-title-Repositories")
                .is_some()
        );
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.inject_file_panel(vec!["/work/target/icon.png".to_owned()], window, cx);
            });
        });
        super::super::tests::draw(cx);
        assert!(
            cx.debug_bounds("project-file-select-label-Select icon")
                .is_some()
        );

        let _german = crate::localization::test_locale("de");
        cx.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
        super::super::tests::draw(cx);
        assert!(
            cx.debug_bounds("project-repositories-title-Repositorys")
                .is_some()
        );
        assert!(
            cx.debug_bounds("project-file-select-label-Symbol auswählen")
                .is_some()
        );
    }

    #[gpui::test]
    fn icon_picker_follow_a_runtime_language_switch(cx: &mut gpui::TestAppContext) {
        let _english = crate::localization::test_locale("en");
        let (panel, _calls, cx) = super::super::tests::panel(cx);
        grant_project_writes(&panel, cx);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.open_icon_picker(window, cx));
        });
        super::super::tests::draw(cx);
        assert!(
            cx.debug_bounds("project-icon-save-label-Save icon")
                .is_some()
        );

        let _german = crate::localization::test_locale("de");
        cx.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
        super::super::tests::draw(cx);
        assert!(
            cx.debug_bounds("project-icon-save-label-Symbol speichern")
                .is_some()
        );
    }
}
