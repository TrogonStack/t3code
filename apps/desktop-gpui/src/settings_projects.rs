//! The Projects tab's model (`ProjectSettingsPanel.tsx`, `ProjectSettingsPanel.logic.ts` and
//! `planProjectRemoval`): the `projects.mutate` payloads a row sends and the copy the Danger
//! section and its confirmation show.

use crate::projects::{IconKind, Member};
use serde_json::{Value, json};

/// Call tokens, above every other range.
pub const TOKEN_BASE: u64 = 1 << 52;

pub fn next_token() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// One `project.update`: `fields` are the keys of `ProjectUpdatePayload` that change.
pub fn update_payload(project_id: &str, command_id: String, fields: Value) -> Value {
    let mut payload = json!({
        "type": "project.update",
        "commandId": command_id,
        "projectId": project_id,
    });
    if let (Some(target), Some(source)) = (payload.as_object_mut(), fields.as_object()) {
        target.extend(source.clone());
    }
    payload
}

/// `project.delete` with `force`, as the web's remove sends it.
pub fn delete_payload(project_id: &str, command_id: String) -> Value {
    json!({
        "type": "project.delete",
        "commandId": command_id,
        "projectId": project_id,
        "force": true,
    })
}

/// `projectGroupTitleNeedsUpdate` with the trim the input applies: the title to write, when the
/// edit changes any member.
pub fn title_to_write(members: &[Member], edited: &str) -> Result<Option<String>, &'static str> {
    let title = edited.trim();
    if title.is_empty() {
        return Err("Project title cannot be empty");
    }
    Ok(members
        .iter()
        .any(|member| member.title != title)
        .then(|| title.to_owned()))
}

/// What the Danger section says for the checkouts it removes.
pub struct Danger {
    pub title: &'static str,
    pub description: String,
    pub button: &'static str,
}

/// The Danger section's copy: `hasOtherMembers` and the number of entries selected.
pub fn danger(has_other_members: bool, members: usize) -> Danger {
    if has_other_members {
        Danger {
            title: "Remove checkout",
            description: "Deletes the selected machine's checkout entries and their threads. Other machines and files on disk are not touched.".to_owned(),
            button: "Remove checkout",
        }
    } else if members > 1 {
        Danger {
            title: "Remove this project everywhere",
            description: format!(
                "Deletes all {members} checkout entries and their threads on every machine. Files on disk are not touched."
            ),
            button: "Remove all entries",
        }
    } else {
        Danger {
            title: "Remove project",
            description:
                "Deletes the project entry and its threads. Files on disk are not touched."
                    .to_owned(),
            button: "Remove project",
        }
    }
}

/// `planProjectRemoval`'s confirmation message.
pub fn confirmation(
    members: &[Member],
    group_member_count: usize,
    has_other_members: bool,
    display_name: &str,
    environment_label: Option<&str>,
    thread_count: usize,
) -> String {
    let whole_group = members.len() == group_member_count;
    let kind = if has_other_members || !whole_group {
        "checkout"
    } else {
        "project"
    };
    let single = (members.len() == 1).then(|| &members[0]);
    let label = single.map_or(display_name, |member| member.title.as_str());
    let mut lines = vec![if thread_count > 0 {
        format!(
            "Remove {kind} \"{label}\" and delete its {thread_count} thread{}?",
            if thread_count == 1 { "" } else { "s" }
        )
    } else {
        format!("Remove {kind} \"{label}\"?")
    }];
    match single {
        Some(member) => {
            lines.push(format!("Path: {}", member.root));
            if let Some(environment) = environment_label.filter(|label| !label.is_empty()) {
                lines.push(format!("Environment: {environment}"));
            }
        }
        None => lines.push(format!(
            "This removes {} grouped project entries.",
            members.len()
        )),
    }
    lines.push(
        if thread_count > 0 {
            "Those threads and any archived threads are deleted from T3 Code. Provider sessions are kept."
        } else {
            "Any archived threads are deleted from T3 Code. Provider sessions are kept."
        }
        .to_owned(),
    );
    lines.push(
        if whole_group && !has_other_members {
            "This removes only the project entries, not the files on disk."
        } else {
            "Other entries in this grouped project are unaffected."
        }
        .to_owned(),
    );
    lines.push("This action cannot be undone.".to_owned());
    lines.join("\n")
}

/// The description of the Project icon row: the override, else the favicon path, else Automatic.
pub fn icon_description(member: &Member) -> String {
    member
        .icon
        .clone()
        .or_else(|| member.favicon_path.clone())
        .unwrap_or_else(|| "Automatic".to_owned())
}

/// `hasDefaultProjectIcon`. A scratch project defaults to its dashed message icon, not Automatic.
pub fn has_default_icon(member: &Member) -> bool {
    if member.favicon_path.is_some() {
        return false;
    }
    if !member.is_scratch {
        return member.icon.is_none();
    }
    member.icon.as_deref() == Some(SCRATCH_ICON_SUMMARY)
}

const SCRATCH_ICON_NAME: &str = "message-square-dashed";
const SCRATCH_ICON_COLOR: &str = "gray";
const SCRATCH_ICON_SUMMARY: &str = "message-square-dashed \u{b7} gray";

/// `defaultProjectIcon`: clear the favicon, and restore the scratch mark on a scratch project.
pub fn default_icon_fields(is_scratch: bool) -> Value {
    json!({
        "faviconPath": null,
        "projectIcon": is_scratch.then(|| json!({
            "kind": "lucide",
            "name": SCRATCH_ICON_NAME,
            "color": SCRATCH_ICON_COLOR,
        })),
    })
}

/// The icon kinds `ProjectIconPickerDialog` offers, in its toggle order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconMode {
    Lucide,
    Emoji,
    Monogram,
}

/// The draft the picker holds. `letters` is the monogram field, before it is normalized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconDraft {
    pub mode: IconMode,
    pub name: String,
    pub color: usize,
    pub letters: String,
    pub emoji: String,
    /// `deriveProjectIdentity`'s monogram, shown while the typed letters are not valid.
    pub fallback_letters: String,
}

const DEFAULT_LUCIDE: &str = "folder-code";

/// `POPULAR_PROJECT_ICONS`, in the dialog's order.
pub const POPULAR_ICONS: [&str; 24] = [
    "folder-code",
    "code-2",
    "terminal",
    "globe-2",
    "server",
    "database",
    "bot",
    "sparkles",
    "smartphone",
    "monitor",
    "cloud-cog",
    "package",
    "book-open",
    "flask-conical",
    "shield-check",
    "rocket",
    "gamepad-2",
    "music",
    "image",
    "shopping-bag",
    "git-branch",
    "workflow",
    "wrench",
    "layers-3",
];

/// `PROJECT_EMOJIS`: the glyph and its accessible name.
pub const PROJECT_EMOJIS: [(&str, &str); 30] = [
    ("\u{1f4bb}", "Computer"),
    ("\u{1f6e0}\u{fe0f}", "Tools"),
    ("\u{1f680}", "Rocket"),
    ("\u{1f916}", "Robot"),
    ("\u{2728}", "Sparkles"),
    ("\u{26a1}", "Lightning"),
    ("\u{1f310}", "Web"),
    ("\u{1f4f1}", "Mobile"),
    ("\u{1f5a5}\u{fe0f}", "Desktop"),
    ("\u{2328}\u{fe0f}", "Keyboard"),
    ("\u{2699}\u{fe0f}", "Gear"),
    ("\u{1f5c4}\u{fe0f}", "Database"),
    ("\u{2601}\u{fe0f}", "Cloud"),
    ("\u{1f4e6}", "Package"),
    ("\u{1f4da}", "Books"),
    ("\u{1f9ea}", "Test tube"),
    ("\u{1f512}", "Lock"),
    ("\u{1f3ae}", "Game"),
    ("\u{1f3b5}", "Music"),
    ("\u{1f3ac}", "Movie"),
    ("\u{1f5bc}\u{fe0f}", "Picture"),
    ("\u{1f6cd}\u{fe0f}", "Shopping"),
    ("\u{1f525}", "Fire"),
    ("\u{1f4a1}", "Idea"),
    ("\u{1f9e9}", "Puzzle"),
    ("\u{1f4ca}", "Chart"),
    ("\u{1f9e0}", "Brain"),
    ("\u{1f984}", "Unicorn"),
    ("\u{1f419}", "Octopus"),
    ("\u{1f331}", "Seedling"),
];

impl IconDraft {
    /// A picker opened on `current`, else Icons with `folder-code` and the automatic identity.
    pub fn opened(current: Option<&IconKind>, fallback_text: &str, fallback_color: usize) -> Self {
        let fallback_letters = {
            let text = monogram_text(fallback_text);
            if monogram_ok(&text) {
                text
            } else {
                "PR".to_owned()
            }
        };
        let mut draft = Self {
            mode: IconMode::Lucide,
            name: DEFAULT_LUCIDE.to_owned(),
            color: fallback_color % crate::projects::COLORS.len(),
            letters: fallback_letters.clone(),
            emoji: "\u{1f4bb}".to_owned(),
            fallback_letters,
        };
        match current {
            Some(IconKind::Lucide { name, color }) => {
                draft.mode = IconMode::Lucide;
                if lucide_name_ok(name) {
                    draft.name = name.clone();
                }
                draft.color = *color % crate::projects::COLORS.len();
            }
            Some(IconKind::Monogram { text, color }) => {
                draft.mode = IconMode::Monogram;
                let text = monogram_text(text);
                if monogram_ok(&text) {
                    draft.letters = text;
                }
                draft.color = *color % crate::projects::COLORS.len();
            }
            Some(IconKind::Emoji(emoji)) => {
                draft.mode = IconMode::Emoji;
                if emoji_ok(emoji) {
                    draft.emoji = emoji.clone();
                }
            }
            Some(IconKind::Auto) | None => {}
        }
        draft
    }

    /// `{ faviconPath: null, projectIcon }` for the draft, when the active kind is valid.
    pub fn fields(&self) -> Option<Value> {
        let project_icon = match self.mode {
            IconMode::Lucide => {
                if !lucide_name_ok(&self.name) {
                    return None;
                }
                json!({
                    "kind": "lucide",
                    "name": self.name,
                    "color": color_name(self.color),
                })
            }
            IconMode::Emoji => {
                if !emoji_ok(&self.emoji) {
                    return None;
                }
                json!({ "kind": "emoji", "emoji": self.emoji })
            }
            IconMode::Monogram => {
                let text = monogram_text(&self.letters);
                if !monogram_ok(&text) {
                    return None;
                }
                json!({
                    "kind": "monogram",
                    "text": text,
                    "color": color_name(self.color),
                })
            }
        };
        Some(json!({ "faviconPath": null, "projectIcon": project_icon }))
    }
}

pub fn color_name(index: usize) -> &'static str {
    crate::projects::COLORS[index % crate::projects::COLORS.len()].0
}

fn color_index(name: &str) -> Option<usize> {
    crate::projects::COLORS
        .iter()
        .position(|(known, ..)| *known == name)
}

/// `ProjectLucideIconName`.
pub fn lucide_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|glyph| glyph.is_ascii_lowercase() || glyph.is_ascii_digit())
        })
}

/// `ProjectEmoji`: a trimmed value of at most 32 characters.
pub fn emoji_ok(emoji: &str) -> bool {
    let emoji = emoji.trim();
    !emoji.is_empty() && emoji.chars().count() <= 32
}

/// The monogram field after the dialog's trim and uppercase.
pub fn monogram_text(raw: &str) -> String {
    raw.trim().to_uppercase()
}

/// `isValidProjectMonogram` for text that is already trimmed and uppercased.
pub fn monogram_ok(text: &str) -> bool {
    if text.is_empty() || text.chars().count() > 32 || !monogram_pattern().is_match(text) {
        return false;
    }
    // Conjuncts can be one grapheme and several letters; the server rejects more than two
    // graphemes. Counting base letters keeps ordinary one- and two-letter marks, and refuses
    // a third letter before the request goes out.
    let bases = text.chars().filter(|glyph| glyph.is_alphanumeric()).count();
    (1..=2).contains(&bases)
}

fn monogram_pattern() -> &'static regex::Regex {
    use std::sync::LazyLock;
    static PATTERN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^[\p{L}\p{N}][\p{L}\p{N}\p{M}\u{200C}\u{200D}]*$")
            .expect("monogram pattern")
    });
    &PATTERN
}

/// `firstEmoji` for a value whose first grapheme is the emoji. A later emoji is ignored.
pub fn first_emoji(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    use std::sync::LazyLock;
    static PATTERN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?:\p{Regional_Indicator}{2}|[#*0-9]\u{FE0F}?\u{20E3}|\p{Extended_Pictographic}(?:\u{FE0F}|\p{Emoji_Modifier})?(?:\u{200D}\p{Extended_Pictographic}(?:\u{FE0F}|\p{Emoji_Modifier})?)*)",
        )
        .expect("emoji pattern")
    });
    let found = PATTERN.find(trimmed)?;
    if found.start() != 0 {
        return None;
    }
    let emoji = found.as_str();
    emoji_ok(emoji).then(|| emoji.to_owned())
}

/// The override a member summary describes, when this app can tell the kind apart.
pub fn kind_from_summary(summary: &str) -> Option<IconKind> {
    if let Some((left, color)) = summary.rsplit_once(" \u{b7} ") {
        let color = color_index(color)?;
        if lucide_name_ok(left) {
            return Some(IconKind::Lucide {
                name: left.to_owned(),
                color,
            });
        }
        let text = monogram_text(left);
        return monogram_ok(&text).then(|| IconKind::Monogram { text, color });
    }
    emoji_ok(summary).then(|| IconKind::Emoji(summary.to_owned()))
}

/// `filterProjectIconNames`: the popular set, or the first 60 catalog names the query contains.
pub fn matching_icons(query: &str, catalog: &[String]) -> Vec<String> {
    let normalized = query
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-");
    if normalized.is_empty() {
        return POPULAR_ICONS
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
    }
    catalog
        .iter()
        .filter(|name| name.contains(&normalized))
        .take(60)
        .cloned()
        .collect()
}

/// Lucide names this build can draw, cached from the icon catalog.
pub fn lucide_catalog() -> &'static [String] {
    use gpui::AssetSource;
    use std::sync::LazyLock;
    static CATALOG: LazyLock<Vec<String>> = LazyLock::new(|| {
        let mut names = gpui_kit_assets::AllAssets
            .list("icons/")
            .unwrap_or_default()
            .into_iter()
            .filter_map(|path| {
                let name = path.strip_prefix("icons/")?.strip_suffix(".svg")?;
                lucide_name_ok(name).then(|| name.to_owned())
            })
            .collect::<Vec<_>>();
        names.sort();
        names
    });
    &CATALOG
}

/// `MAX_SCRIPT_ID_LENGTH`.
const SCRIPT_ID_MAX: usize = 24;

/// The action icons (`ProjectScriptIcon`), in the editor's order, with their labels.
pub const SCRIPT_ICONS: [(&str, &str); 6] = [
    ("play", "Play"),
    ("test", "Test"),
    ("lint", "Lint"),
    ("configure", "Configure"),
    ("build", "Build"),
    ("debug", "Debug"),
];

/// A project action (`ProjectScript`): the editor's fields, in the shape the form holds them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Script {
    pub id: String,
    pub name: String,
    pub command: String,
    pub icon: String,
    pub run_on_worktree_create: bool,
    /// `async: false`: the agent waits for the setup to finish.
    pub wait_for_setup: bool,
    pub run_on_settle: bool,
    pub stop_on_settle: bool,
    /// Empty when the action has no preview.
    pub preview_url: String,
    pub auto_open_preview: bool,
    pub close_on_success: bool,
}

impl Script {
    /// A blank form for a new action.
    pub fn blank() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            command: String::new(),
            icon: "play".to_owned(),
            run_on_worktree_create: false,
            wait_for_setup: false,
            run_on_settle: false,
            stop_on_settle: false,
            preview_url: String::new(),
            auto_open_preview: false,
            close_on_success: false,
        }
    }

    /// Reads one entry of `defaultProjectScripts`; an entry without an id, name or command is skipped.
    pub fn decode(value: &Value) -> Option<Self> {
        let text = |key: &str| value.get(key).and_then(Value::as_str);
        let flag = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or(false);
        let icon = text("icon").unwrap_or("play");
        Some(Self {
            id: text("id")?.to_owned(),
            name: text("name")?.to_owned(),
            command: text("command")?.to_owned(),
            icon: if SCRIPT_ICONS.iter().any(|(known, _)| *known == icon) {
                icon.to_owned()
            } else {
                "play".to_owned()
            },
            run_on_worktree_create: flag("runOnWorktreeCreate"),
            wait_for_setup: value.get("async").and_then(Value::as_bool) == Some(false),
            run_on_settle: flag("runOnSettle"),
            stop_on_settle: flag("stopOnSettle"),
            preview_url: text("previewUrl").unwrap_or_default().to_owned(),
            auto_open_preview: flag("autoOpenPreview"),
            close_on_success: flag("closeOnSuccess"),
        })
    }

    /// `buildProjectScript`: optional keys appear only when they matter.
    pub fn encode(&self) -> Value {
        let mut script = json!({
            "id": self.id,
            "name": self.name,
            "command": self.command,
            "icon": self.icon,
            "runOnWorktreeCreate": self.run_on_worktree_create,
        });
        if self.run_on_worktree_create && self.wait_for_setup {
            script["async"] = json!(false);
        }
        if self.run_on_settle {
            script["runOnSettle"] = json!(true);
        }
        if self.stop_on_settle {
            script["stopOnSettle"] = json!(true);
        }
        if !self.preview_url.is_empty() {
            script["previewUrl"] = json!(self.preview_url);
            script["autoOpenPreview"] = json!(self.auto_open_preview);
        }
        if self.close_on_success {
            script["closeOnSuccess"] = json!(true);
        }
        script
    }
}

pub fn decode_scripts(value: &Value) -> Vec<Script> {
    value
        .as_array()
        .map(|scripts| scripts.iter().filter_map(Script::decode).collect())
        .unwrap_or_default()
}

/// `projectScriptOverrides[projectId]`: absent, JSON null (use the defaults), or a saved list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyScripts<'a> {
    Absent,
    Cleared,
    List(&'a [Script]),
}

/// The inputs of `resolveProjectScripts`, in the order that function checks them.
#[derive(Clone, Copy)]
pub struct ScriptSources<'a> {
    pub defaults: &'a [Script],
    pub folded: bool,
    /// `Some` when `projectSettingsOverrides[id].defaultProjectScripts` is present, even if empty.
    pub override_scripts: Option<&'a [Script]>,
    pub legacy: LegacyScripts<'a>,
    pub project_scripts: &'a [Script],
}

/// `resolveProjectScripts`: a project override, else the folded environment default, else a legacy
/// override (null meaning the default), else the project's own scripts, else the default.
pub fn resolve_scripts(sources: ScriptSources<'_>) -> Vec<Script> {
    if let Some(scripts) = sources.override_scripts {
        return scripts.to_vec();
    }
    if sources.folded {
        return sources.defaults.to_vec();
    }
    match sources.legacy {
        LegacyScripts::List(scripts) => scripts.to_vec(),
        LegacyScripts::Cleared => sources.defaults.to_vec(),
        LegacyScripts::Absent if !sources.project_scripts.is_empty() => {
            sources.project_scripts.to_vec()
        }
        LegacyScripts::Absent => sources.defaults.to_vec(),
    }
}

/// The action the toolbar runs: a normal one, else a setup action, never a settle-only one.
pub fn primary_script(scripts: &[Script]) -> Option<&Script> {
    scripts
        .iter()
        .find(|script| !script.run_on_worktree_create && !script.run_on_settle)
        .or_else(|| scripts.iter().find(|script| !script.run_on_settle))
}

/// A successful command exits the shell. The terminal closes when that shell exits, and a failed
/// command never reaches `exit`, so its terminal stays open. A trailing `;` would make `&&` invalid.
pub fn project_script_terminal_input(command: &str, close_on_success: bool) -> String {
    let command = if close_on_success {
        let command = command.trim_end_matches(|c: char| c.is_whitespace() || c == ';');
        format!("{command} && exit")
    } else {
        command.to_owned()
    };
    format!(" {command}\r")
}

pub fn project_file_is_invalid(result: &Value) -> bool {
    if result["exists"].as_bool() == Some(false) || result["truncated"].as_bool() == Some(true) {
        return false;
    }
    result["contents"]
        .as_str()
        .is_some_and(|contents| parse_project_file(contents).is_none())
}

fn parse_project_file(contents: &str) -> Option<Value> {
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

/// One entry of a checkout's `t3.json` `scripts`, in the shape the action editor saves.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct T3ProjectFileScript {
    pub name: String,
    pub command: String,
    pub icon: Option<String>,
    pub run_on_worktree_create: bool,
    /// `async: false` in the file: the agent waits for this setup action.
    pub wait_for_setup: bool,
    pub run_on_settle: bool,
    pub stop_on_settle: bool,
    pub close_on_success: bool,
    pub preview_url: Option<String>,
    pub auto_open_preview: bool,
}

impl T3ProjectFileScript {
    /// Decodes a schema-valid entry. The contract trims `name`, `command` and `previewUrl`.
    fn decode(value: &Value) -> Option<Self> {
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
        };
        let flag = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or(false);
        let run_on_worktree_create = flag("runOnWorktreeCreate");
        let preview_url = text("previewUrl").map(str::to_owned);
        Some(Self {
            name: text("name")?.to_owned(),
            command: text("command")?.to_owned(),
            icon: text("icon").map(str::to_owned),
            run_on_worktree_create,
            wait_for_setup: run_on_worktree_create
                && value.get("async").and_then(Value::as_bool) == Some(false),
            run_on_settle: flag("runOnSettle"),
            stop_on_settle: flag("stopOnSettle"),
            close_on_success: flag("closeOnSuccess"),
            auto_open_preview: preview_url.is_some() && flag("autoOpenPreview"),
            preview_url,
        })
    }

    /// The web's import filter: an existing action claims a command or a name without regard
    /// to case, so this file script is not offered again.
    pub fn is_imported_by(&self, script: &Script) -> bool {
        self.command == script.command || self.name.to_lowercase() == script.name.to_lowercase()
    }

    /// The web's `NewProjectScriptInput` defaults for a direct import.
    pub fn into_script(self) -> Script {
        let preview_url = self.preview_url.unwrap_or_default();
        Script {
            id: String::new(),
            name: self.name,
            command: self.command,
            icon: self.icon.unwrap_or_else(|| "play".to_owned()),
            run_on_worktree_create: self.run_on_worktree_create,
            wait_for_setup: self.wait_for_setup,
            run_on_settle: self.run_on_settle,
            stop_on_settle: self.stop_on_settle,
            preview_url: preview_url.clone(),
            auto_open_preview: !preview_url.is_empty() && self.auto_open_preview,
            close_on_success: self.close_on_success,
        }
    }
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

/// Where one checkout's workspace default came from. A null project override is not a source:
/// file-backed settings fall through it to the environment, then that checkout's own `t3.json`,
/// then the built-in `local`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceSource {
    Project,
    Environment,
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspaceResolution {
    pub mode: &'static str,
    pub source: WorkspaceSource,
}

pub fn resolve_workspace(
    stored: Option<&Value>,
    environment: Option<&Value>,
    file: Option<&str>,
) -> WorkspaceResolution {
    if let Some(mode) = workspace_mode(stored.and_then(Value::as_str)) {
        return WorkspaceResolution {
            mode,
            source: WorkspaceSource::Project,
        };
    }
    if let Some(mode) = workspace_mode(environment.and_then(Value::as_str)) {
        return WorkspaceResolution {
            mode,
            source: WorkspaceSource::Environment,
        };
    }
    if let Some(mode) = workspace_mode(file) {
        return WorkspaceResolution {
            mode,
            source: WorkspaceSource::File,
        };
    }
    WorkspaceResolution {
        mode: "local",
        source: WorkspaceSource::Environment,
    }
}

fn workspace_mode(value: Option<&str>) -> Option<&'static str> {
    match value {
        Some("local") => Some("local"),
        Some("worktree") => Some("worktree"),
        _ => None,
    }
}

/// The file's importable scripts, in file order, when the read found a valid complete file.
pub fn project_file_scripts(result: &Value) -> Option<Vec<T3ProjectFileScript>> {
    if result["exists"].as_bool() == Some(false) || result["truncated"].as_bool() == Some(true) {
        return None;
    }
    let file = parse_project_file(result.get("contents")?.as_str()?)?;
    Some(
        file.get("scripts")
            .and_then(Value::as_array)
            .map(|scripts| {
                scripts
                    .iter()
                    .filter_map(T3ProjectFileScript::decode)
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// A file script offered for import, with its position in the file for stable UI identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportableProjectScript {
    pub source_index: usize,
    pub script: T3ProjectFileScript,
}

/// The web's importable list, computed against the selected representative action list.
pub fn importable_scripts(
    file_scripts: &[T3ProjectFileScript],
    current: &[Script],
) -> Vec<ImportableProjectScript> {
    file_scripts
        .iter()
        .enumerate()
        .filter(|(_, file_script)| {
            !current
                .iter()
                .any(|script| file_script.is_imported_by(script))
        })
        .map(|(source_index, script)| ImportableProjectScript {
            source_index,
            script: script.clone(),
        })
        .collect()
}

/// The editor's validation, in the order it shows them.
pub fn script_problem(name: &str, command: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("Name is required.")
    } else if command.trim().is_empty() {
        Some("Command is required.")
    } else {
        None
    }
}

fn normalized_script_id(name: &str) -> String {
    let mut cleaned = String::new();
    for ch in name.trim().to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            cleaned.push(ch);
        } else if !cleaned.ends_with('-') {
            cleaned.push('-');
        }
    }
    let cleaned = cleaned.trim_matches('-');
    if cleaned.is_empty() {
        return "script".to_owned();
    }
    if cleaned.len() <= SCRIPT_ID_MAX {
        return cleaned.to_owned();
    }
    let cut = cleaned[..SCRIPT_ID_MAX].trim_end_matches('-');
    if cut.is_empty() { "script" } else { cut }.to_owned()
}

/// `nextProjectScriptId`: the name's slug, then `-2`, `-3` and so on while it is taken.
pub fn next_script_id(name: &str, existing: &[String]) -> String {
    let base = normalized_script_id(name);
    if !existing.contains(&base) {
        return base;
    }
    for suffix in 2..10_000 {
        let candidate = format!("{base}-{suffix}");
        let candidate = if candidate.len() <= SCRIPT_ID_MAX {
            candidate
        } else {
            let keep = SCRIPT_ID_MAX
                .saturating_sub(suffix.to_string().len() + 1)
                .max(1);
            format!("{}-{suffix}", &base[..keep.min(base.len())])
        };
        if !existing.contains(&candidate) {
            return candidate;
        }
    }
    base
}

/// The list after a save: the edited action replaces its entry (or is appended), and the other
/// actions give up a setup or settle role the saved one claims (`releaseClaimedRoles`).
pub fn saved_scripts(current: &[Script], saved: Script) -> Vec<Script> {
    let mut updated: Vec<Script> = current
        .iter()
        .map(|script| {
            if script.id == saved.id {
                return saved.clone();
            }
            let mut other = script.clone();
            if saved.run_on_worktree_create {
                other.run_on_worktree_create = false;
            }
            if saved.run_on_settle {
                other.run_on_settle = false;
            }
            other
        })
        .collect();
    if !current.iter().any(|script| script.id == saved.id) {
        updated.push(saved);
    }
    updated
}

/// `derivePhysicalProjectKey`: the key a checkout's grouping rule is saved under.
pub fn grouping_key(environment_id: &str, root: &str) -> String {
    let trimmed = root.trim();
    let drive = trimmed.len() >= 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':';
    let is_root = matches!(trimmed, "/" | "\\")
        || (drive && trimmed.len() == 3 && matches!(trimmed.as_bytes()[2], b'/' | b'\\'));
    let path = if is_root {
        trimmed.to_owned()
    } else if trimmed.starts_with('/') {
        let kept = trimmed.trim_end_matches('/');
        if kept.is_empty() { trimmed } else { kept }.to_owned()
    } else {
        let kept = trimmed.trim_end_matches(['/', '\\']);
        if kept.is_empty() {
            trimmed.to_owned()
        } else if kept.len() == 2 && drive {
            format!("{kept}\\")
        } else {
            kept.to_owned()
        }
    };
    let windows = drive || path.starts_with("\\\\");
    let path = if windows {
        path.replace('/', "\\").to_lowercase()
    } else {
        path
    };
    format!("{environment_id}:{path}")
}

/// `MAX_PROJECT_INSTRUCTIONS_LENGTH`. The server counts UTF-16 code units, as JavaScript does.
pub const MAX_PROJECT_INSTRUCTIONS_LENGTH: usize = 16_000;

/// The editor's `maxLength`: keep the longest prefix the server will store.
pub fn clamp_project_instructions(text: &str) -> String {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        let next = units + ch.len_utf16();
        if next > MAX_PROJECT_INSTRUCTIONS_LENGTH {
            return text[..index].to_owned();
        }
        units = next;
    }
    text.to_owned()
}

/// What `setProjectInstructions` stores. Empty after trim clears. Over the server limit is refused.
pub fn project_instructions_to_store(edited: &str) -> Result<Option<String>, &'static str> {
    let trimmed = edited.trim();
    if trimmed.encode_utf16().count() > MAX_PROJECT_INSTRUCTIONS_LENGTH {
        return Err("Project instructions are too long");
    }
    Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
}

/// `updateSettings` with `setProjectInstructions` for one checkout. `None` clears.
pub fn project_instructions_patch(project_id: &str, instructions: Option<&str>) -> Value {
    json!({
        "patch": {
            "setProjectInstructions": {
                "projectId": project_id,
                "instructions": instructions,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_existing_complete_invalid_project_files_trigger_the_warning() {
        assert!(!project_file_is_invalid(
            &json!({"exists": false, "contents": ""})
        ));
        assert!(!project_file_is_invalid(
            &json!({"truncated": true, "contents": "{"})
        ));
        assert!(!project_file_is_invalid(&json!({"contents": "{}"})));
        assert!(project_file_is_invalid(
            &json!({"exists": true, "contents": ""})
        ));
        assert!(project_file_is_invalid(
            &json!({"contents": r#"{"scripts":[{"name":"Build","command":"make","icon":"unknown"}]}"#})
        ));
        assert!(project_file_is_invalid(
            &json!({"contents": r#"{"worktreeLayout":{"create":null}}"#})
        ));
    }

    #[test]
    fn a_workspace_default_uses_only_a_valid_file_and_keeps_project_precedence() {
        let worktree = json!({"exists": true, "contents": r#"{
            // Shared default for new threads.
            "defaultThreadEnvMode": "worktree",
        }"#});
        assert_eq!(
            project_file_workspace(&worktree).as_deref(),
            Some("worktree")
        );
        assert_eq!(
            project_file_workspace(&json!({"exists": false, "contents": ""})),
            None
        );
        assert_eq!(
            project_file_workspace(&json!({"truncated": true, "contents": "{"})),
            None
        );
        assert_eq!(
            project_file_workspace(&json!({"exists": true, "contents": "{"})),
            None
        );
        assert_eq!(
            resolve_workspace(
                Some(&json!("local")),
                Some(&json!("worktree")),
                Some("worktree")
            ),
            WorkspaceResolution {
                mode: "local",
                source: WorkspaceSource::Project,
            }
        );
        assert_eq!(
            resolve_workspace(Some(&Value::Null), Some(&json!("local")), Some("worktree")),
            WorkspaceResolution {
                mode: "local",
                source: WorkspaceSource::Environment,
            }
        );
        assert_eq!(
            resolve_workspace(None, Some(&Value::Null), Some("worktree")),
            WorkspaceResolution {
                mode: "worktree",
                source: WorkspaceSource::File,
            }
        );
        assert_eq!(
            resolve_workspace(None, None, None),
            WorkspaceResolution {
                mode: "local",
                source: WorkspaceSource::Environment,
            }
        );
    }

    #[test]
    fn project_files_allow_comments_and_trailing_commas_without_changing_strings() {
        let file = parse_project_file(
            r#"{
            // This script includes a URL and characters that look like JSON delimiters.
            "scripts": [{"name": "Preview", "command": "echo https://host/*/,]",},],
        }"#,
        )
        .unwrap();
        assert_eq!(file["scripts"][0]["command"], "echo https://host/*/,]");
        assert!(parse_project_file(r#"{"scripts":[,]}"#).is_none());
    }

    fn member(title: &str) -> Member {
        Member {
            id: format!("id-{title}"),
            title: title.to_owned(),
            root: format!("/work/{title}"),
            ..Member::default()
        }
    }

    #[test]
    fn an_update_names_the_project_and_only_the_changed_fields() {
        let payload = update_payload("p1", "c1".to_owned(), json!({"pinned": true}));
        assert_eq!(
            payload,
            json!({"type": "project.update", "commandId": "c1", "projectId": "p1", "pinned": true})
        );
        assert_eq!(
            delete_payload("p1", "c2".to_owned()),
            json!({"type": "project.delete", "commandId": "c2", "projectId": "p1", "force": true})
        );
    }

    #[test]
    fn a_rename_writes_only_when_a_member_differs() {
        let members = [member("alpha")];
        assert_eq!(title_to_write(&members, " alpha "), Ok(None));
        assert_eq!(
            title_to_write(&members, " beta "),
            Ok(Some("beta".to_owned()))
        );
        assert_eq!(
            title_to_write(&members, "  "),
            Err("Project title cannot be empty")
        );
    }

    #[test]
    fn the_danger_copy_follows_the_selection() {
        assert_eq!(danger(true, 1).button, "Remove checkout");
        let all = danger(false, 3);
        assert_eq!(all.button, "Remove all entries");
        assert!(all.description.contains("all 3 checkout entries"));
        assert_eq!(danger(false, 1).title, "Remove project");
    }

    #[test]
    fn the_confirmation_matches_plan_project_removal() {
        let one = [member("alpha")];
        assert_eq!(
            confirmation(&one, 1, false, "alpha", Some("Devbox"), 2),
            [
                "Remove project \"alpha\" and delete its 2 threads?",
                "Path: /work/alpha",
                "Environment: Devbox",
                "Those threads and any archived threads are deleted from T3 Code. Provider sessions are kept.",
                "This removes only the project entries, not the files on disk.",
                "This action cannot be undone.",
            ]
            .join("\n")
        );
        let two = [member("a"), member("b")];
        let message = confirmation(&two, 3, true, "group", None, 0);
        let lines: Vec<&str> = message.split('\n').collect();
        assert_eq!(lines[0], "Remove checkout \"group\"?");
        assert_eq!(lines[1], "This removes 2 grouped project entries.");
        assert_eq!(
            lines[3],
            "Other entries in this grouped project are unaffected."
        );
    }

    #[test]
    fn the_icon_row_describes_the_override_then_the_favicon() {
        let mut project = member("alpha");
        assert_eq!(icon_description(&project), "Automatic");
        assert!(has_default_icon(&project));
        project.favicon_path = Some("icon.svg".to_owned());
        assert_eq!(icon_description(&project), "icon.svg");
        project.icon = Some("rocket \u{b7} sky".to_owned());
        assert_eq!(icon_description(&project), "rocket \u{b7} sky");
        assert!(!has_default_icon(&project));
        let mut scratch = member("scratch");
        scratch.is_scratch = true;
        assert!(!has_default_icon(&scratch));
        scratch.icon = Some("message-square-dashed \u{b7} gray".to_owned());
        assert!(has_default_icon(&scratch));
        assert!(default_icon_fields(false)["projectIcon"].is_null());
        assert_eq!(
            default_icon_fields(true)["projectIcon"],
            json!({"kind": "lucide", "name": "message-square-dashed", "color": "gray"})
        );
    }

    #[test]
    fn an_icon_draft_saves_the_web_shape_and_refuses_a_long_monogram() {
        let draft = IconDraft::opened(None, "atlas", 0);
        assert_eq!(draft.mode, IconMode::Lucide);
        assert_eq!(draft.name, "folder-code");
        let lucide = IconDraft {
            name: "rocket".to_owned(),
            color: color_index_of("sky"),
            ..draft.clone()
        };
        assert_eq!(
            lucide.fields(),
            Some(json!({
                "faviconPath": null,
                "projectIcon": { "kind": "lucide", "name": "rocket", "color": "sky" }
            }))
        );
        let emoji = IconDraft {
            mode: IconMode::Emoji,
            emoji: "\u{1f680}".to_owned(),
            ..draft.clone()
        };
        assert_eq!(
            emoji.fields().unwrap()["projectIcon"],
            json!({ "kind": "emoji", "emoji": "\u{1f680}" })
        );
        let mut monogram = IconDraft {
            mode: IconMode::Monogram,
            letters: " ab ".to_owned(),
            color: color_index_of("rose"),
            ..draft
        };
        assert_eq!(
            monogram.fields().unwrap()["projectIcon"],
            json!({ "kind": "monogram", "text": "AB", "color": "rose" })
        );
        monogram.letters = "ABC".to_owned();
        assert!(monogram.fields().is_none());
        assert_eq!(first_emoji(" \u{1f680} go"), Some("\u{1f680}".to_owned()));
        assert_eq!(first_emoji("go \u{1f680}"), None);
        assert_eq!(
            kind_from_summary("rocket \u{b7} sky"),
            Some(crate::projects::IconKind::Lucide {
                name: "rocket".to_owned(),
                color: color_index_of("sky"),
            })
        );
        assert_eq!(
            matching_icons(
                "folder code",
                &["folder-code".to_owned(), "rocket".to_owned()]
            ),
            vec!["folder-code".to_owned()]
        );
        assert_eq!(matching_icons("", &[])[0], "folder-code");
        assert!(lucide_catalog().iter().any(|name| name == "terminal"));
    }

    fn color_index_of(name: &str) -> usize {
        crate::projects::COLORS
            .iter()
            .position(|(known, ..)| *known == name)
            .unwrap()
    }

    #[test]
    fn an_action_round_trips_in_the_servers_shape() {
        let wire = json!({
            "id": "test", "name": "Test", "command": "bun test", "icon": "test",
            "runOnWorktreeCreate": true, "async": false, "runOnSettle": true,
            "closeOnSuccess": true,
            "previewUrl": "http://localhost:5173", "autoOpenPreview": true
        });
        let script = Script::decode(&wire).unwrap();
        assert!(
            script.wait_for_setup
                && script.run_on_settle
                && script.auto_open_preview
                && script.close_on_success
        );
        assert_eq!(script.encode(), wire);
        let mut plain = script;
        plain.run_on_worktree_create = false;
        plain.run_on_settle = false;
        plain.preview_url.clear();
        plain.close_on_success = false;
        let encoded = plain.encode();
        assert!(encoded.get("async").is_none() && encoded.get("runOnSettle").is_none());
        assert!(encoded.get("previewUrl").is_none() && encoded.get("autoOpenPreview").is_none());
        assert!(encoded.get("closeOnSuccess").is_none());
        assert_eq!(Script::decode(&json!({"id": "x", "name": "X"})), None);
    }

    #[test]
    fn action_ids_follow_next_project_script_id() {
        let taken = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        assert_eq!(next_script_id("Run Tests!", &[]), "run-tests");
        assert_eq!(next_script_id("  ", &[]), "script");
        assert_eq!(next_script_id("Test", &taken(&["test"])), "test-2");
        assert_eq!(
            next_script_id("Test", &taken(&["test", "test-2"])),
            "test-3"
        );
        let long = next_script_id("a very long action name indeed", &[]);
        assert!(long.len() <= 24 && !long.ends_with('-'));
        let again = next_script_id("a very long action name indeed", &taken(&[long.as_str()]));
        assert!(again.len() <= 24 && again != long);
    }

    #[test]
    fn saving_an_action_releases_the_roles_it_claims() {
        let mut setup = Script::blank();
        setup.id = "setup".to_owned();
        setup.run_on_worktree_create = true;
        setup.run_on_settle = true;
        let mut other = Script::blank();
        other.id = "other".to_owned();
        let mut claims = Script::blank();
        claims.id = "claims".to_owned();
        claims.run_on_worktree_create = true;
        let list = saved_scripts(&[setup.clone(), other.clone()], claims.clone());
        assert_eq!(list.len(), 3);
        assert!(!list[0].run_on_worktree_create && list[0].run_on_settle);
        assert_eq!(list[2], claims);
        let edited = Script {
            name: "Renamed".to_owned(),
            ..other
        };
        assert_eq!(saved_scripts(&list, edited.clone())[1], edited);
        assert_eq!(saved_scripts(&list, edited).len(), 3);
        assert_eq!(script_problem(" ", "x"), Some("Name is required."));
        assert_eq!(script_problem("a", " "), Some("Command is required."));
        assert_eq!(script_problem("a", "b"), None);
    }

    #[test]
    fn a_checkouts_grouping_key_is_the_environment_and_its_normalized_path() {
        assert_eq!(grouping_key("env1", " /work/app/ "), "env1:/work/app");
        assert_eq!(grouping_key("env1", "/"), "env1:/");
        assert_eq!(grouping_key("env1", "C:/Work/App/"), "env1:c:\\work\\app");
    }

    #[test]
    fn project_file_scripts_keep_the_webs_import_defaults_and_fields() {
        let scripts = project_file_scripts(&json!({"contents": r#"{
            // Setup waits for the agent, and keeps its terminal after success.
            "scripts": [{
                "name": "  Build  ",
                "command": " make ",
                "icon": "build",
                "runOnWorktreeCreate": true,
                "async": false,
                "runOnSettle": true,
                "stopOnSettle": true,
                "closeOnSuccess": true,
                "previewUrl": " http://localhost:3000 ",
                "autoOpenPreview": true
            }]
        }"#}))
        .unwrap();
        assert_eq!(scripts.len(), 1);
        let file_script = scripts.into_iter().next().unwrap();
        assert_eq!(file_script.name, "Build");
        assert_eq!(file_script.command, "make");
        assert!(file_script.wait_for_setup);
        assert!(file_script.auto_open_preview);

        let mut script = file_script.into_script();
        script.id = "build".to_owned();
        assert_eq!(
            script.encode(),
            json!({
                "id": "build",
                "name": "Build",
                "command": "make",
                "icon": "build",
                "runOnWorktreeCreate": true,
                "async": false,
                "runOnSettle": true,
                "stopOnSettle": true,
                "previewUrl": "http://localhost:3000",
                "autoOpenPreview": true,
                "closeOnSuccess": true
            })
        );

        let defaults = project_file_scripts(&json!({"contents": r#"{
            "scripts": [{
                "name": "Test",
                "command": "bun test",
                "runOnWorktreeCreate": true,
                "async": true,
                "autoOpenPreview": true
            }]
        }"#}))
        .unwrap()
        .remove(0)
        .into_script();
        assert_eq!(defaults.icon, "play");
        assert!(!defaults.wait_for_setup);
        assert!(!defaults.auto_open_preview);
    }

    #[test]
    fn only_scripts_not_claimed_by_an_existing_action_are_importable() {
        let existing = Script {
            id: "build".to_owned(),
            name: "Build".to_owned(),
            command: "make".to_owned(),
            ..Script::blank()
        };
        let file_script = |name: &str, command: &str| T3ProjectFileScript {
            name: name.to_owned(),
            command: command.to_owned(),
            ..T3ProjectFileScript::default()
        };
        let scripts = vec![
            file_script("Anything", "make"),
            file_script("build", "bun run build"),
            file_script("Deploy", "deploy"),
        ];
        let importable = importable_scripts(&scripts, std::slice::from_ref(&existing));
        assert_eq!(importable.len(), 1);
        assert_eq!(importable[0].source_index, 2);
        assert_eq!(importable[0].script.name, "Deploy");
        assert!(importable_scripts(&scripts, &[]).len() == 3);
        assert!(project_file_scripts(&json!({"exists": false, "contents": "{}"})).is_none());
        assert!(project_file_scripts(&json!({"truncated": true, "contents": "{}"})).is_none());
    }

    fn script(id: &str) -> Script {
        Script {
            id: id.to_owned(),
            name: id.to_owned(),
            command: id.to_owned(),
            ..Script::blank()
        }
    }

    #[test]
    fn resolution_prefers_an_override_then_a_fold_then_legacy_then_the_project() {
        let defaults = vec![script("default")];
        let project = vec![script("project")];
        let legacy = vec![script("legacy")];
        let override_scripts = vec![script("override")];
        let resolved = |sources: ScriptSources<'_>| {
            resolve_scripts(sources)
                .into_iter()
                .map(|script| script.id)
                .collect::<Vec<_>>()
        };
        let base = ScriptSources {
            defaults: &defaults,
            folded: false,
            override_scripts: None,
            legacy: LegacyScripts::Absent,
            project_scripts: &project,
        };
        assert_eq!(
            resolved(ScriptSources {
                override_scripts: Some(&override_scripts),
                ..base
            }),
            ["override"]
        );
        assert_eq!(
            resolved(ScriptSources {
                override_scripts: Some(&[]),
                ..base
            }),
            Vec::<String>::new()
        );
        assert_eq!(
            resolved(ScriptSources {
                folded: true,
                ..base
            }),
            ["default"]
        );
        assert_eq!(
            resolved(ScriptSources {
                legacy: LegacyScripts::List(&legacy),
                ..base
            }),
            ["legacy"]
        );
        assert_eq!(
            resolved(ScriptSources {
                legacy: LegacyScripts::Cleared,
                ..base
            }),
            ["default"]
        );
        assert_eq!(resolved(base), ["project"]);
        assert_eq!(
            resolved(ScriptSources {
                project_scripts: &[],
                ..base
            }),
            ["default"]
        );
    }

    #[test]
    fn the_primary_action_skips_setup_and_settle_roles() {
        let settle = Script {
            run_on_settle: true,
            ..script("settle")
        };
        let setup = Script {
            run_on_worktree_create: true,
            ..script("setup")
        };
        let run = script("run");
        assert_eq!(
            primary_script(&[settle.clone(), setup.clone(), run.clone()])
                .map(|script| script.id.as_str()),
            Some("run")
        );
        assert_eq!(
            primary_script(&[settle, setup.clone()]).map(|script| script.id.as_str()),
            Some("setup")
        );
        assert!(primary_script(&[]).is_none());
    }

    #[test]
    fn a_successful_command_exits_and_a_failure_can_keep_the_shell() {
        assert_eq!(
            project_script_terminal_input("bun run build", false),
            " bun run build\r"
        );
        assert_eq!(
            project_script_terminal_input("bun run build", true),
            " bun run build && exit\r"
        );
        assert_eq!(
            project_script_terminal_input("echo ok; ", true),
            " echo ok && exit\r"
        );
    }
}
