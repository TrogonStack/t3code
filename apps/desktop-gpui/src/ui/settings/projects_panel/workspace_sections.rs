//! The Repositories and Worktree layout sections of a project, and the Add folder dialog. Each
//! checkout reads and writes through its own environment connection.

use super::super::components::row_with_preview;
use super::*;
use crate::clone_flow::is_windows_absolute_path;
use crate::localization::{format, format_slots, key_or_text, settings_text as tr};
use crate::projects::TrackedFolder;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct CheckoutKey {
    /// The scope bar's environment id (`primary` for the attached one).
    pub environment: String,
    /// The environment id the server knows, for the checkout's real identity.
    pub environment_id: String,
    pub project_id: String,
}

impl CheckoutKey {
    pub(super) fn of(checkout: &Checkout) -> Self {
        Self {
            environment: checkout.environment.clone(),
            environment_id: checkout.environment_id.clone(),
            project_id: checkout.member.id.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FolderState {
    Git,
    Plain,
    Missing,
}

impl FolderState {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "git" => Some(Self::Git),
            "plain" => Some(Self::Plain),
            "missing" => Some(Self::Missing),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Git => "Git repository",
            Self::Plain => "Folder",
            Self::Missing => "Missing",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WorkspaceFolder {
    pub path: String,
    pub name: String,
    pub state: Option<FolderState>,
    pub discovered: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ScannedFolder {
    path: String,
    name: String,
    code_workspace: bool,
}

#[derive(Clone, Debug)]
pub(super) struct FolderSave {
    pub token: u64,
    pub from_dialog: bool,
    pub failure: &'static str,
}

#[derive(Clone, Debug, Default)]
pub(super) struct RepositoryState {
    pub access: Option<bool>,
    pub list_loaded: bool,
    pub list_pending: Option<u64>,
    pub list_error: Option<String>,
    pub folders: Option<Vec<WorkspaceFolder>>,
    pub scan_loaded: bool,
    pub scan_pending: Option<u64>,
    pub scanned: Vec<ScannedFolder>,
    pub save: Option<FolderSave>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LayoutKind {
    Create,
    Remove,
}

impl LayoutKind {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "create" => Some(Self::Create),
            "remove" => Some(Self::Remove),
            _ => None,
        }
    }

    fn wire(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Remove => "remove",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Create => "Create command",
            Self::Remove => "Remove command",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Create => "Runs when a worktree thread starts, and when its folder is restored",
            Self::Remove => "Runs when a thread's worktree is removed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LayoutCommand {
    pub kind: LayoutKind,
    pub command: String,
    pub approved: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct WorktreeLayoutState {
    pub access: Option<bool>,
    pub loaded: bool,
    pub read_pending: Option<u64>,
    pub error: Option<String>,
    pub commands: Vec<LayoutCommand>,
    pub saving: Option<LayoutKind>,
    pub save_token: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BrowseEntry {
    name: String,
    full_path: String,
}

#[derive(Clone, Debug)]
pub(super) struct FolderDialog {
    pub key: CheckoutKey,
    pub workspace_root: String,
    pub query: String,
    pub can_browse: bool,
    pub browse_directory: String,
    pub browse_loaded: bool,
    pub browse_pending: Option<u64>,
    pub browse_error: Option<String>,
    pub parent_path: Option<String>,
    pub entries: Vec<BrowseEntry>,
    pub busy: bool,
    pub problem: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BadgeTone {
    Muted,
    Warning,
    Success,
}

fn badge(text: &str, tone: BadgeTone, cx: &App) -> gpui::Div {
    let theme = Tokens::of(cx);
    let (foreground, border) = match tone {
        BadgeTone::Muted => (theme.muted_foreground, theme.border),
        BadgeTone::Warning => {
            let color = warning(&theme);
            (color, color.opacity(0.4))
        }
        BadgeTone::Success => {
            let color: gpui::Hsla = gpui::rgb(if theme.dark { 0x4ade80 } else { 0x16a34a }).into();
            (color, color.opacity(0.4))
        }
    };
    let text = match text {
        "Off" => key_or_text("8e73b883d41d4102", text),
        "Approved" => key_or_text("f6a91589456cca50", text),
        "Needs approval" => key_or_text("c92657bb7f2293ff", text),
        _ => tr(text),
    };
    div()
        .px_1()
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .text_xs()
        .text_color(foreground)
        .child(text)
}

fn mono(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
    div()
        .min_w_0()
        .truncate()
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .text_color(Tokens::of(cx).muted_foreground)
        .child(text.into())
}

fn parse_workspace_folders(value: &Value) -> Option<Vec<WorkspaceFolder>> {
    value
        .get("folders")?
        .as_array()?
        .iter()
        .map(|folder| {
            Some(WorkspaceFolder {
                path: folder.get("path")?.as_str()?.to_owned(),
                name: folder.get("name")?.as_str()?.to_owned(),
                state: folder
                    .get("state")
                    .and_then(Value::as_str)
                    .and_then(FolderState::parse),
                discovered: folder
                    .get("discovered")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect()
}

fn parse_scanned_folders(value: &Value) -> Option<Vec<ScannedFolder>> {
    value
        .get("folders")?
        .as_array()?
        .iter()
        .map(|folder| {
            Some(ScannedFolder {
                path: folder.get("path")?.as_str()?.to_owned(),
                name: folder.get("name")?.as_str()?.to_owned(),
                code_workspace: folder.get("source").and_then(Value::as_str)
                    == Some("code-workspace"),
            })
        })
        .collect()
}

fn parse_layout_commands(value: &Value) -> Option<Vec<LayoutCommand>> {
    value
        .get("commands")?
        .as_array()?
        .iter()
        .map(|command| {
            Some(LayoutCommand {
                kind: LayoutKind::parse(command.get("kind")?.as_str()?)?,
                command: command.get("command")?.as_str()?.to_owned(),
                approved: command.get("approved")?.as_bool()?,
            })
        })
        .collect()
}

/// `suggestedTrackedFolders`: only a workspace file's folders are offered, never the repositories
/// the server finds on its own.
fn suggested_tracked_folders(
    tracked: &[WorkspaceFolder],
    scanned: &[ScannedFolder],
) -> Vec<TrackedFolder> {
    let mut seen: HashSet<String> = tracked.iter().map(|folder| folder.path.clone()).collect();
    let mut suggested = Vec::new();
    for folder in scanned {
        if !folder.code_workspace || !seen.insert(folder.path.clone()) {
            continue;
        }
        let name = folder
            .name
            .chars()
            .take(128)
            .collect::<String>()
            .trim()
            .to_owned();
        suggested.push(TrackedFolder {
            path: folder.path.clone(),
            name: if name.is_empty() {
                folder.path.clone()
            } else {
                name
            },
            discovered: false,
        });
    }
    suggested
}

fn has_trailing_separator(value: &str) -> bool {
    if value.starts_with('/') {
        value.ends_with('/')
    } else {
        value.ends_with(['/', '\\'])
    }
}

fn preferred_separator(value: &str) -> char {
    if value.starts_with('/') {
        '/'
    } else if value.contains('\\') {
        '\\'
    } else {
        '/'
    }
}

fn last_separator(value: &str) -> Option<usize> {
    if value.starts_with('/') {
        value.rfind('/')
    } else {
        value.rfind(['/', '\\'])
    }
}

fn browse_directory_path(value: &str) -> String {
    if has_trailing_separator(value) {
        return value.to_owned();
    }
    match last_separator(value) {
        Some(index) => value[..=index].to_owned(),
        None => value.to_owned(),
    }
}

fn browse_leaf(value: &str) -> String {
    match last_separator(value) {
        Some(index) => value[index + 1..].to_owned(),
        None => value.to_owned(),
    }
}

fn append_browse_segment(directory: &str, name: &str) -> String {
    let separator = preferred_separator(directory);
    format!("{}{name}{separator}", browse_directory_path(directory))
}

fn windows_path_parts(value: &str) -> Option<(String, &str)> {
    if let Some(unc) = value.strip_prefix("\\\\") {
        let mut parts = unc.splitn(3, '\\');
        let server = parts.next().filter(|part| !part.is_empty())?;
        let share = parts.next().filter(|part| !part.is_empty())?;
        return Some((
            format!("\\\\{server}\\{share}\\"),
            parts.next().unwrap_or_default(),
        ));
    }
    is_windows_absolute_path(value).then(|| {
        let (drive, rest) = value.split_at(2);
        (format!("{drive}\\"), rest.trim_start_matches('\\'))
    })
}

fn browse_parent(value: &str) -> Option<String> {
    if is_windows_absolute_path(value) {
        let normalized = value.replace('/', "\\");
        let (root, rest) = windows_path_parts(&normalized)?;
        let rest = rest.trim_end_matches('\\');
        if rest.is_empty() {
            return None;
        }
        return Some(match rest.rsplit_once('\\') {
            Some((parent, _)) => format!("{root}{parent}\\"),
            None => root,
        });
    }
    let trimmed = value.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return value.starts_with('/').then(|| "/".to_owned());
    }
    if trimmed == "~" {
        return Some("~/".to_owned());
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        let segments: Vec<&str> = rest
            .split('/')
            .filter(|segment| !segment.is_empty())
            .collect();
        if segments.is_empty() {
            return Some("~/".to_owned());
        }
        if segments.len() == 1 {
            return Some("~/".to_owned());
        }
        return Some(format!("~/{}/", segments[..segments.len() - 1].join("/")));
    }
    if trimmed.starts_with('/') {
        let segments: Vec<&str> = trimmed
            .trim_start_matches('/')
            .split('/')
            .filter(|segment| !segment.is_empty())
            .collect();
        if segments.is_empty() {
            return None;
        }
        if segments.len() == 1 {
            return Some("/".to_owned());
        }
        return Some(format!("/{}/", segments[..segments.len() - 1].join("/")));
    }
    let index = last_separator(trimmed)?;
    Some(trimmed[..=index].to_owned())
}

fn ensure_directory(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() || has_trailing_separator(trimmed) {
        return trimmed.to_owned();
    }
    format!("{trimmed}{}", preferred_separator(trimmed))
}

fn collapse_root(value: &str) -> String {
    if value.starts_with("//") {
        format!("/{}", value.trim_start_matches('/'))
    } else {
        value.to_owned()
    }
}

struct BrowsePath {
    is_browsing: bool,
    directory_path: String,
    filter_query: String,
    parent_path: Option<String>,
    can_browse_up: bool,
}

fn browse_path(query: &str, can_browse: bool, workspace_root: &str) -> BrowsePath {
    let windows_path = is_windows_absolute_path(workspace_root)
        && is_windows_absolute_path(&query.replace('/', "\\"));
    let collapsed = if windows_path {
        let path = query.replace('/', "\\");
        if let Some((root, "")) = windows_path_parts(&path) {
            root
        } else {
            path
        }
    } else {
        collapse_root(query)
    };
    let is_browsing = can_browse
        && (windows_path
            || query.starts_with('/')
            || query.starts_with("~/")
            || query.starts_with("./")
            || query.starts_with("../")
            || query.starts_with(".\\")
            || query.starts_with("..\\"));
    let directory_path = if is_browsing {
        browse_directory_path(&collapsed)
    } else {
        String::new()
    };
    let filter_query = if is_browsing && !has_trailing_separator(&collapsed) {
        browse_leaf(&collapsed)
    } else {
        String::new()
    };
    let parent_path = is_browsing
        .then(|| browse_parent(&directory_path))
        .flatten();
    let can_browse_up =
        is_browsing && has_trailing_separator(&directory_path) && parent_path.is_some();
    BrowsePath {
        is_browsing,
        directory_path,
        filter_query,
        parent_path,
        can_browse_up,
    }
}

fn match_score(name: &str, query: &str) -> Option<u32> {
    if query.is_empty() {
        return Some(0);
    }
    let name = name.to_lowercase();
    let query = query.to_lowercase();
    if name == query {
        Some(0)
    } else if name.starts_with(&query) {
        Some(1)
    } else if name.contains(&query) {
        Some(2)
    } else {
        let mut chars = name.chars();
        let found = query
            .chars()
            .all(|needle| chars.any(|candidate| candidate == needle));
        found.then_some(3)
    }
}

fn visible_entries(dialog: &FolderDialog) -> (Vec<BrowseEntry>, Option<BrowseEntry>, usize) {
    let path = browse_path(&dialog.query, dialog.can_browse, &dialog.workspace_root);
    if !path.is_browsing {
        return (Vec::new(), None, 0);
    }
    let query = path.filter_query;
    let show_hidden = query.starts_with('.');
    let mut scored: Vec<(u32, usize, BrowseEntry)> = dialog
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| show_hidden || !entry.name.starts_with('.'))
        .filter_map(|(index, entry)| {
            match_score(&entry.name, &query).map(|score| (score, index, entry.clone()))
        })
        .collect();
    scored.sort_by_key(|(score, index, _)| (*score, *index));
    let visible: Vec<BrowseEntry> = scored.into_iter().map(|(_, _, entry)| entry).collect();
    let exact = (!query.is_empty())
        .then(|| visible.iter().find(|entry| entry.name == query).cloned())
        .flatten();
    let hidden = visible.len().saturating_sub(100);
    (visible, exact, hidden)
}

fn resolve_dispatch_path(value: &str, workspace_root: &str) -> String {
    let windows = is_windows_absolute_path(workspace_root);
    let normalized = if windows {
        value.trim().replace('/', "\\")
    } else {
        collapse_root(value.trim())
    };
    let windows_parts = windows.then(|| windows_path_parts(&normalized)).flatten();
    let (root, rest, separator) = if let Some((root, rest)) = windows_parts {
        (root, rest, '\\')
    } else if let Some(rest) = normalized.strip_prefix("~/") {
        ("~/".to_owned(), rest, '/')
    } else if let Some(rest) = normalized.strip_prefix('/') {
        ("/".to_owned(), rest, '/')
    } else {
        return value.trim().to_owned();
    };
    let mut segments: Vec<&str> = Vec::new();
    for segment in rest.split(separator) {
        match segment {
            "" | "." => {}
            ".." => {
                if root == "~/" && (segments.is_empty() || segments.last() == Some(&"..")) {
                    segments.push("..");
                } else {
                    segments.pop();
                }
            }
            other => segments.push(other),
        }
    }
    format!("{root}{}", segments.join(&separator.to_string()))
}

fn resolved_folder(dialog: &FolderDialog, exact: Option<BrowseEntry>) -> Option<TrackedFolder> {
    let query = dialog.query.trim();
    if query.is_empty() {
        return None;
    }
    let raw = if let Some(entry) = exact {
        entry.full_path
    } else if has_trailing_separator(query) && dialog.parent_path.is_some() {
        dialog.parent_path.clone()?
    } else if query.starts_with('/')
        || is_windows_absolute_path(&dialog.workspace_root) && is_windows_absolute_path(query)
    {
        query.to_owned()
    } else {
        return None;
    };
    let path = resolve_dispatch_path(&raw, &dialog.workspace_root);
    let name = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim_start()
        .chars()
        .take(128)
        .collect::<String>()
        .trim_end()
        .to_owned();
    if path.is_empty() || name.is_empty() {
        return None;
    }
    Some(TrackedFolder {
        path,
        name,
        discovered: false,
    })
}

fn display_path(path: &str, workspace_root: &str) -> String {
    let root = workspace_root.trim_end_matches(['/', '\\']);
    let trimmed = path.trim_end_matches(['/', '\\']);
    if root.is_empty() || trimmed == root {
        return path.to_owned();
    }
    let prefix = format!("{}/", root.trim_end_matches('/'));
    let Some(relative) = trimmed.strip_prefix(&prefix) else {
        return path.to_owned();
    };
    let mut depth = 0i32;
    for segment in relative.split('/') {
        match segment {
            "" | "." => {}
            ".." => depth -= 1,
            _ => depth += 1,
        }
        if depth < 0 {
            return path.to_owned();
        }
    }
    if relative.is_empty() {
        path.to_owned()
    } else {
        relative.to_owned()
    }
}

fn send_workspace_call(
    tokens: &mut HashSet<u64>,
    sender: Option<&ActionSender>,
    call: Call,
    payload: Value,
) -> Option<u64> {
    let token = model::next_token();
    sender?
        .try_send(Action::Call {
            token,
            call,
            payload,
        })
        .ok()?;
    tokens.insert(token);
    Some(token)
}

impl ProjectsPanel {
    pub(super) fn sync_workspace_reads(&mut self, cx: &mut Context<Self>) {
        let checkouts: Vec<Checkout> = self
            .checkouts(cx)
            .into_iter()
            .filter(|checkout| !checkout.member.is_scratch)
            .collect();
        let active: HashSet<CheckoutKey> = checkouts.iter().map(CheckoutKey::of).collect();
        self.repositories.retain(|key, _| active.contains(key));
        self.worktree_layouts.retain(|key, _| active.contains(key));
        if self
            .folder_dialog
            .as_ref()
            .is_some_and(|dialog| !active.contains(&dialog.key))
        {
            self.folder_dialog = None;
        }
        let browse_access = self
            .folder_dialog
            .as_ref()
            .map(|dialog| self.can_read_workspace(&dialog.key.environment, cx));
        if let (Some(dialog), Some(access)) = (self.folder_dialog.as_mut(), browse_access)
            && dialog.can_browse != access
        {
            dialog.can_browse = access;
            self.request_folder_browse();
        }
        for checkout in &checkouts {
            let key = CheckoutKey::of(checkout);
            let access = self.can_read_workspace(&checkout.environment, cx);
            self.sync_repository(checkout, &key, access);
            self.sync_worktree_layout(&key, access);
        }
    }

    fn can_read_workspace(&self, environment: &str, cx: &App) -> bool {
        self.environment(environment, cx)
            .is_some_and(|environment| {
                environment.connected && environment.permission.grants_named("filesystem:read")
            })
    }

    fn sync_repository(&mut self, checkout: &Checkout, key: &CheckoutKey, access: bool) {
        let sender = self.sender_for(&key.environment);
        let state = self.repositories.entry(key.clone()).or_default();
        if state.access != Some(access) {
            *state = RepositoryState {
                access: Some(access),
                ..RepositoryState::default()
            };
        }
        if !access {
            return;
        }
        if !state.list_loaded && state.list_pending.is_none() {
            let payload = json!({ "projectId": key.project_id });
            match send_workspace_call(
                &mut self.workspace_tokens,
                sender.as_ref(),
                Call::WorkspaceListFolders,
                payload,
            ) {
                Some(token) => state.list_pending = Some(token),
                None => {
                    state.list_loaded = true;
                    state.list_error = Some("Could not send the request".to_owned());
                }
            }
        }
        if !state.scan_loaded && state.scan_pending.is_none() {
            let payload = json!({ "workspaceRoot": checkout.member.root });
            match send_workspace_call(
                &mut self.workspace_tokens,
                sender.as_ref(),
                Call::WorkspaceScanFolders,
                payload,
            ) {
                Some(token) => state.scan_pending = Some(token),
                None => state.scan_loaded = true,
            }
        }
    }

    fn sync_worktree_layout(&mut self, key: &CheckoutKey, access: bool) {
        let sender = self.sender_for(&key.environment);
        let state = self.worktree_layouts.entry(key.clone()).or_default();
        if state.access != Some(access) {
            *state = WorktreeLayoutState {
                access: Some(access),
                ..WorktreeLayoutState::default()
            };
        }
        if !access || state.loaded || state.read_pending.is_some() {
            return;
        }
        let payload = json!({ "projectId": key.project_id });
        match send_workspace_call(
            &mut self.workspace_tokens,
            sender.as_ref(),
            Call::WorkspaceLayoutCommands,
            payload,
        ) {
            Some(token) => state.read_pending = Some(token),
            None => {
                state.loaded = true;
                state.error = Some("Could not send the request".to_owned());
            }
        }
    }

    fn refresh_repository(&mut self, key: CheckoutKey, cx: &mut Context<Self>) {
        if let Some(state) = self.repositories.get_mut(&key) {
            state.list_loaded = false;
            state.list_pending = None;
            state.list_error = None;
        }
        self.sync_workspace_reads(cx);
    }

    fn refresh_worktree_layout(&mut self, key: CheckoutKey, cx: &mut Context<Self>) {
        if let Some(state) = self.worktree_layouts.get_mut(&key) {
            state.loaded = false;
            state.read_pending = None;
            state.error = None;
        }
        self.sync_workspace_reads(cx);
    }

    fn save_tracked_folder(
        &mut self,
        key: CheckoutKey,
        folder: TrackedFolder,
        cx: &mut Context<Self>,
    ) {
        if !self.can_operate(&key.environment, cx) {
            self.error = Some(
                "Failed to update folders: this connection cannot change this project".to_owned(),
            );
            cx.notify();
            return;
        }
        let sender = self.sender_for(&key.environment);
        let state = self.repositories.entry(key.clone()).or_default();
        if state.save.is_some() {
            return;
        }
        let payload = model::update_payload(
            &key.project_id,
            command_id(),
            json!({ "trackFolders": [{ "path": folder.path, "name": folder.name }] }),
        );
        let from_dialog = self
            .folder_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.key == key);
        match send_workspace_call(
            &mut self.workspace_tokens,
            sender.as_ref(),
            Call::ProjectsMutate,
            payload,
        ) {
            Some(token) => {
                state.save = Some(FolderSave {
                    token,
                    from_dialog,
                    failure: "Failed to add folder",
                });
                if let Some(dialog) = self.folder_dialog.as_mut()
                    && dialog.key == key
                {
                    dialog.busy = true;
                    dialog.problem = None;
                }
            }
            None => {
                self.error = Some("Failed to add folder: could not send the request".to_owned());
            }
        }
        cx.notify();
    }

    fn untrack_folder(&mut self, key: CheckoutKey, path: String, cx: &mut Context<Self>) {
        if !self.can_operate(&key.environment, cx) {
            self.error = Some(
                "Failed to update folders: this connection cannot change this project".to_owned(),
            );
            cx.notify();
            return;
        }
        let sender = self.sender_for(&key.environment);
        let state = self.repositories.entry(key.clone()).or_default();
        if state.save.is_some() {
            return;
        }
        let payload = model::update_payload(
            &key.project_id,
            command_id(),
            json!({ "untrackFolders": [path] }),
        );
        match send_workspace_call(
            &mut self.workspace_tokens,
            sender.as_ref(),
            Call::ProjectsMutate,
            payload,
        ) {
            Some(token) => {
                state.save = Some(FolderSave {
                    token,
                    from_dialog: false,
                    failure: "Failed to remove folder",
                });
            }
            None => {
                self.error = Some("Failed to remove folder: could not send the request".to_owned());
            }
        }
        cx.notify();
    }

    fn save_worktree_approval(
        &mut self,
        key: CheckoutKey,
        command: LayoutCommand,
        cx: &mut Context<Self>,
    ) {
        let Some(environment) = self.environment(&key.environment, cx) else {
            return;
        };
        let approved = !command.approved;
        if !environment.connected
            || !environment.permission.grants_named("filesystem:read")
            || !environment.permission.grants_named("terminal:operate")
            || approved
                && self
                    .config_for(&key.environment)
                    .and_then(SourceControlConfig::worktree_layout_denial)
                    .is_some()
        {
            return;
        }
        let sender = self.sender_for(&key.environment);
        let state = self.worktree_layouts.entry(key.clone()).or_default();
        if state.saving.is_some() {
            return;
        }
        let payload = json!({
            "projectId": key.project_id,
            "approvals": [{
                "kind": command.kind.wire(),
                "command": approved.then(|| command.command.clone()),
            }],
        });
        match send_workspace_call(
            &mut self.workspace_tokens,
            sender.as_ref(),
            Call::WorkspaceApproveLayoutCommands,
            payload,
        ) {
            Some(token) => {
                state.saving = Some(command.kind);
                state.save_token = Some(token);
            }
            None => {
                self.error = Some(format!(
                    "{}: could not send the request",
                    if approved {
                        "Could not approve the command"
                    } else {
                        "Could not revoke the approval"
                    }
                ));
            }
        }
        cx.notify();
    }

    pub(super) fn on_workspace_call(
        &mut self,
        token: u64,
        event: CallEvent,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        self.workspace_tokens.remove(&token);
        let mut notify = false;
        let mut close_dialog: Option<CheckoutKey> = None;
        let mut dialog_problem: Option<(CheckoutKey, String)> = None;
        let mut global_error: Option<String> = None;
        let mut refresh_repo: Option<CheckoutKey> = None;
        let mut refresh_layout: Option<CheckoutKey> = None;

        for (key, state) in self.repositories.iter_mut() {
            if state.list_pending == Some(token) {
                state.list_pending = None;
                state.list_loaded = true;
                match &event {
                    CallEvent::Done(value) => match parse_workspace_folders(value) {
                        Some(folders) => {
                            state.folders = Some(folders);
                            state.list_error = None;
                        }
                        None => {
                            state.list_error =
                                Some("The server sent an unreadable folder list.".to_owned());
                        }
                    },
                    CallEvent::Failed(message) => {
                        state.list_error = Some(message.clone());
                    }
                    CallEvent::Progress(_) => {}
                }
                notify = true;
                break;
            }
            if state.scan_pending == Some(token) {
                state.scan_pending = None;
                state.scan_loaded = true;
                if let CallEvent::Done(value) = &event
                    && let Some(folders) = parse_scanned_folders(value)
                {
                    state.scanned = folders;
                }
                notify = true;
                break;
            }
            if state.save.as_ref().is_some_and(|save| save.token == token) {
                let save = state.save.take().expect("save");
                match &event {
                    CallEvent::Done(_) => {
                        state.list_loaded = false;
                        state.list_error = None;
                        refresh_repo = Some(key.clone());
                        if save.from_dialog {
                            close_dialog = Some(key.clone());
                        }
                    }
                    CallEvent::Failed(message) => {
                        let text = format!("{}: {message}", tr(save.failure));
                        if save.from_dialog {
                            dialog_problem = Some((key.clone(), text));
                        } else {
                            global_error = Some(text);
                        }
                    }
                    CallEvent::Progress(_) => {}
                }
                notify = true;
                break;
            }
        }

        if !notify {
            for (key, state) in self.worktree_layouts.iter_mut() {
                if state.read_pending == Some(token) {
                    state.read_pending = None;
                    state.loaded = true;
                    match &event {
                        CallEvent::Done(value) => match parse_layout_commands(value) {
                            Some(commands) => {
                                state.commands = commands;
                                state.error = None;
                            }
                            None => {
                                state.error = Some(
                                    "The server sent unreadable worktree layout commands."
                                        .to_owned(),
                                );
                            }
                        },
                        CallEvent::Failed(message) => {
                            state.error = Some(message.clone());
                        }
                        CallEvent::Progress(_) => {}
                    }
                    notify = true;
                    break;
                }
                if state.save_token == Some(token) {
                    state.save_token = None;
                    state.saving = None;
                    if let CallEvent::Failed(message) = &event {
                        global_error =
                            Some(format!("Could not update the command approval: {message}"));
                    }
                    refresh_layout = Some(key.clone());
                    notify = true;
                    break;
                }
            }
        }

        if !notify
            && let Some(dialog) = self.folder_dialog.as_mut()
            && dialog.browse_pending == Some(token)
        {
            dialog.browse_pending = None;
            dialog.browse_loaded = true;
            match &event {
                CallEvent::Done(value) => {
                    dialog.parent_path = value
                        .get("parentPath")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    dialog.entries = value
                        .get("entries")
                        .and_then(Value::as_array)
                        .map(|entries| {
                            entries
                                .iter()
                                .filter_map(|entry| {
                                    Some(BrowseEntry {
                                        name: entry.get("name")?.as_str()?.to_owned(),
                                        full_path: entry.get("fullPath")?.as_str()?.to_owned(),
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    dialog.browse_error = None;
                }
                CallEvent::Failed(message) => {
                    dialog.entries.clear();
                    dialog.parent_path = None;
                    dialog.browse_error = Some(message.clone());
                }
                CallEvent::Progress(_) => {}
            }
            notify = true;
        }

        if let Some(key) = close_dialog
            && self
                .folder_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.key == key)
        {
            self.folder_dialog = None;
        }
        if let Some((key, message)) = dialog_problem
            && let Some(dialog) = self.folder_dialog.as_mut()
            && dialog.key == key
        {
            dialog.busy = false;
            dialog.problem = Some(message);
        }
        if let Some(error) = global_error
            && self.error.is_none()
        {
            self.error = Some(error);
        }
        if let Some(key) = refresh_repo {
            self.refresh_repository(key, cx);
        }
        if let Some(key) = refresh_layout {
            self.refresh_worktree_layout(key, cx);
        }
        if notify {
            cx.notify();
        }
    }

    fn open_folder_dialog(
        &mut self,
        checkout: Checkout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = CheckoutKey::of(&checkout);
        let query = browse_parent(&checkout.member.root)
            .unwrap_or_else(|| ensure_directory(&checkout.member.root));
        let can_browse = self.can_read_workspace(&checkout.environment, cx);
        self.folder_input.update(cx, |input, cx| {
            input.set_value(query.clone(), window, cx);
        });
        self.folder_dialog = Some(FolderDialog {
            key,
            workspace_root: checkout.member.root,
            query,
            can_browse,
            browse_directory: String::new(),
            browse_loaded: false,
            browse_pending: None,
            browse_error: None,
            parent_path: None,
            entries: Vec::new(),
            busy: false,
            problem: None,
        });
        self.request_folder_browse();
        cx.notify();
    }

    pub(super) fn folder_query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(dialog) = self.folder_dialog.as_mut() else {
            return;
        };
        if dialog.query == query {
            return;
        }
        dialog.query = query;
        dialog.problem = None;
        self.request_folder_browse();
        cx.notify();
    }

    pub(super) fn submit_folder_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.folder_dialog.as_ref() else {
            return;
        };
        if dialog.busy {
            return;
        }
        let (_, exact, _) = visible_entries(dialog);
        let Some(folder) = resolved_folder(dialog, exact) else {
            return;
        };
        let key = dialog.key.clone();
        self.save_tracked_folder(key, folder, cx);
    }

    fn set_folder_query(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.folder_dialog.as_mut() else {
            return;
        };
        dialog.query = query.clone();
        dialog.problem = None;
        self.folder_input.update(cx, |input, cx| {
            input.set_value(query, window, cx);
        });
        self.request_folder_browse();
        cx.notify();
    }

    fn request_folder_browse(&mut self) {
        let Some(current) = self.folder_dialog.as_ref() else {
            return;
        };
        let key = current.key.clone();
        let workspace_root = current.workspace_root.clone();
        let query = current.query.clone();
        let can_browse = current.can_browse;
        let sender = self.sender_for(&key.environment);
        let dialog = self.folder_dialog.as_mut().expect("dialog");
        let path = browse_path(&query, can_browse, &workspace_root);
        if !path.is_browsing || path.directory_path.is_empty() {
            dialog.browse_pending = None;
            dialog.browse_loaded = false;
            dialog.browse_directory.clear();
            dialog.parent_path = None;
            dialog.entries.clear();
            dialog.browse_error = None;
            return;
        }
        if dialog.browse_directory == path.directory_path
            && (dialog.browse_loaded || dialog.browse_pending.is_some())
        {
            return;
        }
        if dialog.browse_directory != path.directory_path {
            dialog.entries.clear();
            dialog.parent_path = None;
        }
        dialog.browse_directory = path.directory_path.clone();
        dialog.browse_loaded = false;
        dialog.browse_error = None;
        let payload = json!({
            "partialPath": path.directory_path,
            "cwd": workspace_root,
        });
        match send_workspace_call(
            &mut self.workspace_tokens,
            sender.as_ref(),
            Call::FilesystemBrowse,
            payload,
        ) {
            Some(token) => dialog.browse_pending = Some(token),
            None => {
                dialog.browse_pending = None;
                dialog.browse_loaded = true;
                dialog.browse_error = Some("Could not send the request".to_owned());
            }
        }
    }

    pub(super) fn repositories_section(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entry = self.selected(cx)?.clone();
        if entry.scratch {
            return None;
        }
        let checkouts: Vec<Checkout> = self
            .checkouts(cx)
            .into_iter()
            .filter(|checkout| !checkout.member.is_scratch)
            .collect();
        if checkouts.is_empty() {
            return None;
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        for (checkout_index, checkout) in checkouts.iter().enumerate() {
            let key = CheckoutKey::of(checkout);
            let state = self.repositories.get(&key).cloned().unwrap_or_default();
            let access = state.access == Some(true);
            let can_edit = self.can_operate(&checkout.environment, cx);
            let connected = self
                .environment(&checkout.environment, cx)
                .is_some_and(|environment| environment.connected);
            let folders: Vec<WorkspaceFolder> = state.folders.clone().unwrap_or_else(|| {
                checkout
                    .member
                    .tracked_folders
                    .iter()
                    .map(|folder| WorkspaceFolder {
                        path: folder.path.clone(),
                        name: folder.name.clone(),
                        state: None,
                        discovered: folder.discovered,
                    })
                    .collect()
            });
            let list_pending = access && state.folders.is_none() && state.list_pending.is_some();
            let disabled = !can_edit || !connected || state.save.is_some() || list_pending;
            let add_disabled = disabled || folders.len() >= 128;
            let add = xs_button(
                format!("project-repositories-add-{checkout_index}"),
                Variant::Outline,
                !add_disabled,
                cx,
            )
            .debug_selector(|| format!("project-repositories-add-{checkout_index}"))
            .child(Icon::new(Icons::Plus).size(px(12.)))
            .child(tr("Add folder"));
            let add = if add_disabled {
                add
            } else {
                let checkout = checkout.clone();
                add.on_click(cx.listener(move |this, _, window, cx| {
                    this.open_folder_dialog(checkout.clone(), window, cx);
                }))
            };
            rows.push(
                row(
                    checkout.label.clone(),
                    mono(checkout.member.root.clone(), cx),
                    None,
                    add.into_any_element(),
                    self.wide,
                    cx,
                )
                .into_any_element(),
            );

            if folders.is_empty() {
                rows.push(
                    note_row(
                        tr("Repositories inside this folder are part of the project as soon as they are there. Add a folder to bring in one from somewhere else."),
                        false,
                        cx,
                    )
                    .into_any_element(),
                );
            } else {
                for (folder_index, folder) in folders.iter().enumerate() {
                    let title = h_flex()
                        .gap_2()
                        .items_center()
                        .min_w_0()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child(folder.name.clone()),
                        )
                        .when_some(folder.state, |row, state| {
                            row.child(badge(
                                state.label(),
                                if state == FolderState::Missing {
                                    BadgeTone::Warning
                                } else {
                                    BadgeTone::Muted
                                },
                                cx,
                            ))
                        });
                    let control = if folder.discovered {
                        div().into_any_element()
                    } else {
                        let key = key.clone();
                        let path = folder.path.clone();
                        let remove = xs_button(
                            format!("project-repositories-remove-{checkout_index}-{folder_index}"),
                            Variant::Ghost,
                            !disabled,
                            cx,
                        )
                        .debug_selector(|| {
                            format!("project-repositories-remove-{checkout_index}-{folder_index}")
                        })
                        .child(tr("Remove"));
                        if disabled {
                            remove.into_any_element()
                        } else {
                            remove
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.untrack_folder(key.clone(), path.clone(), cx);
                                }))
                                .into_any_element()
                        }
                    };
                    rows.push(
                        row(
                            title,
                            mono(display_path(&folder.path, &checkout.member.root), cx),
                            None,
                            control,
                            self.wide,
                            cx,
                        )
                        .debug_selector(|| {
                            format!("project-repositories-row-{checkout_index}-{folder_index}")
                        })
                        .into_any_element(),
                    );
                }
            }

            let suggested = suggested_tracked_folders(&folders, &state.scanned);
            for (suggestion_index, folder) in suggested.iter().enumerate() {
                let title = h_flex()
                    .gap_2()
                    .items_center()
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(Tokens::of(cx).muted_foreground)
                            .child(folder.name.clone()),
                    )
                    .child(badge("In workspace file", BadgeTone::Muted, cx));
                let key = key.clone();
                let add_folder = folder.clone();
                let add = xs_button(
                    format!(
                        "project-repositories-suggested-add-{checkout_index}-{suggestion_index}"
                    ),
                    Variant::Ghost,
                    !disabled,
                    cx,
                )
                .debug_selector(|| {
                    format!(
                        "project-repositories-suggested-add-{checkout_index}-{suggestion_index}"
                    )
                })
                .child(tr("Add"));
                let add = if disabled {
                    add.into_any_element()
                } else {
                    add.on_click(cx.listener(move |this, _, _, cx| {
                        this.save_tracked_folder(key.clone(), add_folder.clone(), cx);
                    }))
                    .into_any_element()
                };
                rows.push(
                    row(
                        title,
                        mono(display_path(&folder.path, &checkout.member.root), cx),
                        None,
                        add,
                        self.wide,
                        cx,
                    )
                    .debug_selector(|| {
                        format!(
                            "project-repositories-suggested-{checkout_index}-{suggestion_index}"
                        )
                    })
                    .into_any_element(),
                );
            }

            if let Some(error) = state.list_error {
                let theme = Tokens::of(cx);
                rows.push(
                    div()
                        .px_4()
                        .py_2()
                        .text_xs()
                        .text_color(warning(&theme))
                        .child(tr(&error))
                        .into_any_element(),
                );
            }
        }
        Some(
            div()
                .debug_selector(|| format!("project-repositories-title-{}", tr("Repositories")))
                .child(
                    section(tr("Repositories"), group(rows, cx))
                        .debug_selector(|| "project-repositories-section".to_owned()),
                )
                .into_any_element(),
        )
    }

    pub(super) fn worktree_layout_section(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entry = self.selected(cx)?.clone();
        if entry.scratch {
            return None;
        }
        let checkouts: Vec<Checkout> = self
            .checkouts(cx)
            .into_iter()
            .filter(|checkout| !checkout.member.is_scratch)
            .collect();
        if checkouts.is_empty() {
            return None;
        }
        let show_checkout = checkouts.len() > 1;
        let mut sections: Vec<AnyElement> = Vec::new();
        for (checkout_index, checkout) in checkouts.iter().enumerate() {
            let key = CheckoutKey::of(checkout);
            let Some(state) = self.worktree_layouts.get(&key) else {
                continue;
            };
            if state.access != Some(true) {
                continue;
            }
            if state.commands.is_empty() && state.error.is_none() {
                continue;
            }
            if state.commands.is_empty() {
                let retry = button(
                    format!("project-worktree-retry-{checkout_index}"),
                    Variant::Outline,
                    true,
                    cx,
                )
                .debug_selector(|| format!("project-worktree-retry-{checkout_index}"))
                .child(tr("Retry"));
                let key = key.clone();
                let retry = retry.on_click(cx.listener(move |this, _, _, cx| {
                    this.refresh_worktree_layout(key.clone(), cx);
                    cx.notify();
                }));
                let error = state.error.clone().unwrap_or_default();
                sections.push(
                    section(
                        tr("Worktree layout"),
                        group(
                            vec![
                                row(
                                    tr("Could not load the worktree layout commands"),
                                    tr(&error),
                                    None,
                                    retry.into_any_element(),
                                    self.wide,
                                    cx,
                                )
                                .into_any_element(),
                            ],
                            cx,
                        ),
                    )
                    .into_any_element(),
                );
                continue;
            }

            let can_approve = self
                .environment(&checkout.environment, cx)
                .is_some_and(|env| env.permission.grants_named("terminal:operate"));
            let connected = self
                .environment(&checkout.environment, cx)
                .is_some_and(|env| env.connected);
            let policy_denial = self
                .config_for(&checkout.environment)
                .and_then(SourceControlConfig::worktree_layout_denial);
            let mut rows: Vec<AnyElement> = Vec::new();
            let mut intro = v_flex().gap_1().child(
                div()
                    .text_xs()
                    .text_color(Tokens::of(cx).muted_foreground)
                    .child(policy_denial.map(str::to_owned).unwrap_or_else(|| {
                        format("f206891e124c77b0", &[]).unwrap_or_else(|| {
                            "This project's t3.json sets up worktree threads with its own commands. They run on this environment's machine with your permissions, and only as approved here: a command whose text changes needs approval again.".to_owned()
                        })
                    })),
            );
            if show_checkout {
                intro = intro.child(
                    div()
                        .text_xs()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(format!(
                            "{} \u{b7} {}",
                            checkout.label, checkout.member.root
                        )),
                );
            }
            rows.push(div().px_4().py(px(10.)).child(intro).into_any_element());
            for command in &state.commands {
                let kind = command.kind;
                let (status, tone) = if policy_denial.is_some() {
                    ("Off", BadgeTone::Muted)
                } else if command.approved {
                    ("Approved", BadgeTone::Success)
                } else {
                    ("Needs approval", BadgeTone::Warning)
                };
                let title = h_flex()
                    .gap_2()
                    .items_center()
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tr(kind.title())),
                    )
                    .child(badge(status, tone, cx));
                let enabled = can_approve
                    && connected
                    && state.saving.is_none()
                    && state.read_pending.is_none()
                    && (command.approved || policy_denial.is_none());
                let control = if command.approved {
                    let key = key.clone();
                    let command = command.clone();
                    let revoke = xs_button(
                        format!("project-worktree-revoke-{checkout_index}-{}", kind.wire()),
                        Variant::Ghost,
                        enabled,
                        cx,
                    )
                    .debug_selector(|| {
                        format!("project-worktree-revoke-{checkout_index}-{}", kind.wire())
                    })
                    .child(key_or_text("c3634a39f8c033a6", "Revoke"));
                    if enabled {
                        revoke
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.save_worktree_approval(key.clone(), command.clone(), cx);
                            }))
                            .into_any_element()
                    } else {
                        revoke.into_any_element()
                    }
                } else {
                    let key = key.clone();
                    let command = command.clone();
                    let approve = xs_button(
                        format!("project-worktree-approve-{checkout_index}-{}", kind.wire()),
                        Variant::Outline,
                        enabled,
                        cx,
                    )
                    .debug_selector(|| {
                        format!("project-worktree-approve-{checkout_index}-{}", kind.wire())
                    })
                    .child(key_or_text("f1e5c1be1ac92361", "Approve"));
                    if enabled {
                        approve
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.save_worktree_approval(key.clone(), command.clone(), cx);
                            }))
                            .into_any_element()
                    } else {
                        approve.into_any_element()
                    }
                };
                let preview = div().w_full().px_4().pb_2().child(
                    div()
                        .w_full()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(Tokens::of(cx).border)
                        .bg(Tokens::of(cx).muted)
                        .px_3()
                        .py_2()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_xs()
                        .child(command.command.clone()),
                );
                rows.push(
                    row_with_preview(
                        title,
                        tr(kind.description()),
                        None,
                        control,
                        preview.into_any_element(),
                        self.wide,
                        cx,
                    )
                    .debug_selector(|| {
                        format!("project-worktree-command-{checkout_index}-{}", kind.wire())
                    })
                    .into_any_element(),
                );
            }
            if !can_approve {
                rows.push(
                    div()
                        .px_4()
                        .py_2()
                        .text_xs()
                        .text_color(Tokens::of(cx).muted_foreground)
                        .child(tr("This connection cannot approve commands. Use a client that can use the terminal."))
                        .debug_selector(|| "project-worktree-permission-note".to_owned())
                        .into_any_element(),
                );
            }
            if let Some(error) = &state.error {
                let theme = Tokens::of(cx);
                rows.push(
                    div()
                        .px_4()
                        .py_2()
                        .text_xs()
                        .text_color(warning(&theme))
                        .child(tr(error))
                        .into_any_element(),
                );
            }
            sections.push(
                section(tr("Worktree layout"), group(rows, cx))
                    .debug_selector(|| "project-worktree-layout-section".to_owned())
                    .into_any_element(),
            );
        }
        if sections.is_empty() {
            return None;
        }
        Some(v_flex().gap_8().children(sections).into_any_element())
    }

    pub(super) fn folder_dialog_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.folder_dialog.clone()?;
        let theme = Tokens::of(cx);
        let (visible, exact, hidden) = visible_entries(&dialog);
        let path = browse_path(&dialog.query, dialog.can_browse, &dialog.workspace_root);
        let folder = resolved_folder(&dialog, exact);
        let mut browser = v_flex().min_h(px(160.)).gap_0();
        if path.can_browse_up {
            let parent = path.parent_path.clone();
            let row = h_flex()
                .id("project-folder-parent")
                .debug_selector(|| "project-folder-parent".to_owned())
                .gap_2()
                .items_center()
                .px_2()
                .py(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|style| style.bg(theme.accent))
                .child(
                    Icon::new(Icons::Folder)
                        .size(px(16.))
                        .text_color(theme.muted_foreground),
                )
                .child("..");
            browser = browser.child(if let Some(parent) = parent {
                row.on_click(cx.listener(move |this, _, window, cx| {
                    this.set_folder_query(parent.clone(), window, cx);
                }))
            } else {
                row
            });
        }
        for (index, entry) in visible.iter().take(100).enumerate() {
            let name = entry.name.clone();
            let target = append_browse_segment(&path.directory_path, &entry.name);
            browser = browser.child(
                h_flex()
                    .id(("project-folder-entry", index))
                    .debug_selector(|| format!("project-folder-entry-{index}"))
                    .gap_2()
                    .items_center()
                    .px_2()
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.accent))
                    .child(
                        Icon::new(Icons::Folder)
                            .size(px(16.))
                            .text_color(theme.muted_foreground),
                    )
                    .child(div().min_w_0().truncate().text_sm().child(name))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_folder_query(target.clone(), window, cx);
                    })),
            );
        }
        if let Some(error) = &dialog.browse_error {
            browser = browser.child(
                div()
                    .px_2()
                    .py(px(6.))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr(error)),
            );
        } else if dialog.browse_pending.is_some() && dialog.entries.is_empty() {
            browser = browser.child(
                div()
                    .px_2()
                    .py(px(6.))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr("Loading folders...")),
            );
        } else if hidden > 0 {
            browser = browser.child(
                div()
                    .px_2()
                    .py(px(6.))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child({
                        let hidden = hidden.to_string();
                        format_slots("a4203e75586b0b84", &[&hidden]).unwrap_or_else(|| {
                            format!("{hidden} more. Keep typing to narrow the list.")
                        })
                    }),
            );
        } else if !dialog.can_browse {
            browser = browser.child(
                div()
                    .px_2()
                    .py(px(6.))
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr(
                        "This connection cannot browse folders. Enter an absolute path.",
                    )),
            );
        }

        let input = sm_field(&self.folder_input, true, false, dialog.busy, window, cx);
        let mut body = vec![
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(tr("Folder path")),
                )
                .child(input)
                .into_any_element(),
            browser.into_any_element(),
        ];
        if let Some(problem) = &dialog.problem {
            body.push(problem_text(problem, cx));
        }
        let can_add = folder.is_some() && !dialog.busy;
        let cancel = cx.entity();
        let footer = vec![
            button("project-folder-cancel", Variant::Outline, !dialog.busy, cx)
                .debug_selector(|| "project-folder-cancel".to_owned())
                .child(key_or_text("c4a614427d045f96", "Cancel"))
                .on_click(move |_, _, cx| {
                    cancel.update(cx, |this, cx| {
                        this.folder_dialog = None;
                        cx.notify();
                    })
                })
                .into_any_element(),
            {
                let add = button("project-folder-add", Variant::Primary, can_add, cx)
                    .debug_selector(|| "project-folder-add".to_owned())
                    .child(tr("Add folder"));
                if can_add {
                    let key = dialog.key.clone();
                    let folder = folder.expect("folder");
                    add.on_click(cx.listener(move |this, _, _, cx| {
                        this.save_tracked_folder(key.clone(), folder.clone(), cx);
                    }))
                    .into_any_element()
                } else {
                    add.into_any_element()
                }
            },
        ];
        let dismiss = cx.entity();
        Some(dialog_of(
            "project-folder-dialog",
            DIALOG_WIDTH,
            tr("Add folder"),
            tr("Track a repository or folder anywhere on this project's machine."),
            body,
            footer,
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.folder_dialog = None;
                    cx.notify();
                })
            },
            cx,
        ))
    }
}

fn problem_text(text: &str, cx: &App) -> AnyElement {
    div()
        .text_xs()
        .text_color(Tokens::of(cx).destructive)
        .child(tr(text))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_checkout_browsing_stays_inside_drive_and_share_roots() {
        let drive = browse_path("D:", true, r"C:\work\project");
        assert!(drive.is_browsing);
        assert_eq!(drive.directory_path, "D:\\");
        assert!(drive.filter_query.is_empty());
        assert!(drive.parent_path.is_none());

        let share = browse_path("//host/share/other", true, r"\\host\share\project");
        assert!(share.is_browsing);
        assert_eq!(share.directory_path, "\\\\host\\share\\");
        assert_eq!(share.filter_query, "other");
        assert!(share.parent_path.is_none());
        assert_eq!(
            resolve_dispatch_path("//host/share/../other/", r"\\host\share\project"),
            r"\\host\share\other"
        );
        assert!(!browse_path(r"D:\other", true, "/work/project").is_browsing);
    }
}
