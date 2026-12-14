use crate::attachments::ChipKind;
use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

// `Assets` carries only gpui-component's default icons; anything else from the catalog renders blank.
gpui_kit_assets::icon_assets!(
    ExtraIcons,
    [
        Paperclip,
        Type,
        Box,
        Pin,
        PinOff,
        Server,
        Cloud,
        Terminal,
        Monitor,
        Laptop,
        HardDrive,
        Computer,
        ListFilter,
        FolderPlus,
        SquarePen,
        Folder,
        FolderGit,
        FolderGit2,
        RotateCcwClock,
        GitBranch,
        ShieldOff,
        Lock,
        LockOpen,
        PenLine,
        Sparkles,
        Mic,
        MicOff,
        Pause,
        Play,
        GripVertical,
        ArrowUp,
        ArrowDown,
        Settings,
        GitPullRequest,
        ChartNoAxesColumn,
        CircleArrowUp,
        CircleDashed,
        CircleDotDashed,
        CircleDot,
        CircleSlash,
        CircleAlert,
        ChevronUp,
        CircleCheck,
        TriangleAlert,
        Gauge,
        TrendingUp,
        TrendingDown,
        Ticket,
        ExternalLink,
        Copy,
        LoaderCircle,
        Clock,
        Check,
        GitPullRequestArrow,
        GitPullRequestDraft,
        GitPullRequestClosed,
        GitMerge,
        Layers,
        ArrowRightLeft,
        SquareMenu,
        PanelBottom,
        ChevronDown,
        SquareArrowOutUpRight,
        FileDiff,
        CloudUpload,
        GitBranchPlus,
        GitCommitHorizontal,
        CloudDownload,
        Info,
        SquareSplitHorizontal,
        SquareSplitVertical,
        Plus,
        Minus,
        SlidersHorizontal,
        RotateCcw,
        Trash,
        Square,
        SquareTerminal,
        X,
        Star,
        StarFill,
        Zap,
        Settings2,
        Palette,
        MessageSquareText,
        MessagesSquare,
        Keyboard,
        Bot,
        Globe,
        Smartphone,
        CalendarClock,
        FolderTree,
        ShieldCheck,
        KeyRound,
        Wrench,
        FlaskConical,
        Archive,
        PanelsTopLeft,
        Undo2,
        Apple,
        Ellipsis,
        EllipsisVertical,
        Sun,
        Moon,
        Paintbrush,
        Plug,
        Building2
    ]
);

pub const MESSAGE_SQUARE_DASHED: &str = "icons/message-square-dashed.svg";

/// lucide-react 0.564.0 `message-square-dashed`, the icon the server gives the no-project workspace.
const MESSAGE_SQUARE_DASHED_SVG: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" "#,
    r#"fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" "#,
    r#"stroke-linejoin="round">"#,
    r#"<path d="M14 3h2"/><path d="M16 19h-2"/><path d="M2 12v-2"/>"#,
    r#"<path d="M2 16v5.286a.71.71 0 0 0 1.212.502l1.149-1.149"/>"#,
    r#"<path d="M20 19a2 2 0 0 0 2-2v-1"/><path d="M22 10v2"/>"#,
    r#"<path d="M22 6V5a2 2 0 0 0-2-2"/><path d="M4 3a2 2 0 0 0-2 2v1"/>"#,
    r#"<path d="M8 19h2"/><path d="M8 3h2"/></svg>"#,
);

pub const SNAP_SHOT: &str = "icons/snap-shot.svg";

/// `SnapShotIcon` (SettingsSidebarNav.tsx:63-73), which lucide does not ship.
const SNAP_SHOT_SVG: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" "#,
    r#"fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" "#,
    r#"stroke-linejoin="round">"#,
    r#"<path d="M8 3H6a3 3 0 0 0-3 3v2M16 3h2a3 3 0 0 1 3 3v2M21 16v2a3 3 0 0 1-3 3h-2M8 21H6a3 3 0 0 1-3-3v-2"/>"#,
    r#"<rect width="10" height="8" x="7" y="8" rx="2"/><circle cx="12" cy="12" r="1.5"/></svg>"#,
);

pub const MAC_SCREEN_RECORDING: &str = "icons/mac-screen-recording.svg";
pub const MAC_ACCESSIBILITY: &str = "icons/mac-accessibility.svg";

/// The white glyph of `MacScreenRecordingIcon` (Icons.tsx); the red tile is painted by the caller,
/// because an svg here paints in a single color.
const MAC_SCREEN_RECORDING_SVG: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32" fill="none">"#,
    r#"<circle cx="16" cy="16" r="10" stroke="white" stroke-width="2"/>"#,
    r#"<circle cx="16" cy="16" r="4.5" fill="white"/></svg>"#,
);

/// The white glyph of `MacAccessibilityIcon`.
const MAC_ACCESSIBILITY_SVG: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32" fill="none">"#,
    r#"<circle cx="16" cy="16" r="10" stroke="white" stroke-width="1.75"/>"#,
    r#"<circle cx="16" cy="10" r="1.6" fill="white"/>"#,
    r#"<path d="m10 13 6 1 6-1M16 14v4m0 0-2.5 6m2.5-6 2.5 6" stroke="white" stroke-width="1.6" "#,
    r#"stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
);

/// The web's dev `SidebarStageBackdrop` art, dark palette, faded into the sidebar.
pub const STAGE_DEV: &str = "images/stage-dev.svg";
/// The web's nightly `SidebarStageBackdrop` art, dark palette, faded into the sidebar.
pub const STAGE_NIGHTLY: &str = "images/stage-nightly.svg";
/// Pierre's `diffs-icon-symbol-modified`, the header icon of a changed file.
pub const DIFF_SYMBOL_MODIFIED: &str = "images/diff-symbol-modified.svg";
/// The same art cropped like the web's `StageBackdropButtonArt`, for the send button.
pub const STAGE_DEV_BUTTON: &str = "images/stage-dev-button.svg";
/// The nightly art cropped for the send button.
pub const STAGE_NIGHTLY_BUTTON: &str = "images/stage-nightly-button.svg";

/// The web's provider icons (`ProviderInstanceIcon`), one file per color scheme where the fills differ.
const PROVIDER_ICONS: &[(&str, &[u8])] = &[
    (
        "providers/anthropic-dark.svg",
        include_bytes!("provider-icons/anthropic-dark.svg") as &[u8],
    ),
    (
        "providers/anthropic-light.svg",
        include_bytes!("provider-icons/anthropic-light.svg") as &[u8],
    ),
    (
        "providers/ollama-dark.svg",
        include_bytes!("provider-icons/ollama-dark.svg") as &[u8],
    ),
    (
        "providers/ollama-light.svg",
        include_bytes!("provider-icons/ollama-light.svg") as &[u8],
    ),
    (
        "providers/openrouter-dark.svg",
        include_bytes!("provider-icons/openrouter-dark.svg") as &[u8],
    ),
    (
        "providers/openrouter-light.svg",
        include_bytes!("provider-icons/openrouter-light.svg") as &[u8],
    ),
    (
        "providers/antigravity.png",
        include_bytes!("provider-icons/antigravity.png") as &[u8],
    ),
    (
        "providers/claudeAgent.svg",
        include_bytes!("provider-icons/claudeAgent.svg") as &[u8],
    ),
    (
        "providers/codex-dark.svg",
        include_bytes!("provider-icons/codex-dark.svg") as &[u8],
    ),
    (
        "providers/codex-light.svg",
        include_bytes!("provider-icons/codex-light.svg") as &[u8],
    ),
    (
        "providers/cursor-dark.svg",
        include_bytes!("provider-icons/cursor-dark.svg") as &[u8],
    ),
    (
        "providers/cursor-light.svg",
        include_bytes!("provider-icons/cursor-light.svg") as &[u8],
    ),
    (
        "providers/fx-dark.svg",
        include_bytes!("provider-icons/fx-dark.svg") as &[u8],
    ),
    (
        "providers/fx-light.svg",
        include_bytes!("provider-icons/fx-light.svg") as &[u8],
    ),
    (
        "providers/grok-dark.svg",
        include_bytes!("provider-icons/grok-dark.svg") as &[u8],
    ),
    (
        "providers/grok-light.svg",
        include_bytes!("provider-icons/grok-light.svg") as &[u8],
    ),
    (
        "providers/kiro.svg",
        include_bytes!("provider-icons/kiro.svg") as &[u8],
    ),
    (
        "providers/muse.svg",
        include_bytes!("provider-icons/muse.svg") as &[u8],
    ),
    (
        "providers/opencode-dark.svg",
        include_bytes!("provider-icons/opencode-dark.svg") as &[u8],
    ),
    (
        "providers/opencode-light.svg",
        include_bytes!("provider-icons/opencode-light.svg") as &[u8],
    ),
    (
        "providers/pi-dark.svg",
        include_bytes!("provider-icons/pi-dark.svg") as &[u8],
    ),
    (
        "providers/pi-light.svg",
        include_bytes!("provider-icons/pi-light.svg") as &[u8],
    ),
];

/// The icon asset for a driver, or `None` for the drivers the web draws as initials.
pub fn provider_icon(driver: &str, dark: bool) -> Option<&'static str> {
    let scheme = if dark { "dark" } else { "light" };
    let driver = if driver == "openai" { "codex" } else { driver };
    [
        format!("providers/{driver}-{scheme}.svg"),
        format!("providers/{driver}.svg"),
        format!("providers/{driver}.png"),
    ]
    .iter()
    .find_map(|wanted| PROVIDER_ICONS.iter().find(|(path, _)| path == wanted))
    .map(|(path, _)| *path)
}

/// The editor brand marks the web's `OpenInPicker` draws that the provider icons do not already cover.
const EDITOR_ICONS: &[(&str, &[u8])] = &[
    (
        "editors/finder.svg",
        include_bytes!("editor-icons/finder.svg") as &[u8],
    ),
    (
        "editors/idea.svg",
        include_bytes!("editor-icons/idea.svg") as &[u8],
    ),
    (
        "editors/vscode.svg",
        include_bytes!("editor-icons/vscode.svg") as &[u8],
    ),
    (
        "editors/zed-dark.svg",
        include_bytes!("editor-icons/zed-dark.svg") as &[u8],
    ),
    (
        "editors/zed-light.svg",
        include_bytes!("editor-icons/zed-light.svg") as &[u8],
    ),
];

/// The brand icon for an editor id, or `None` where the web falls back to a generic glyph.
pub fn editor_icon(editor: &str, dark: bool) -> Option<&'static str> {
    let scheme = if dark { "dark" } else { "light" };
    match editor {
        "cursor" | "kiro" | "antigravity" => provider_icon(editor, dark),
        "vscode" => Some("editors/vscode.svg"),
        "idea" => Some("editors/idea.svg"),
        "file-manager" => Some("editors/finder.svg"),
        "zed" => EDITOR_ICONS
            .iter()
            .map(|(path, _)| *path)
            .find(|path| *path == format!("editors/zed-{scheme}.svg")),
        _ => None,
    }
}

/// The lucide icons the web's `pierre-icons.ts` sprite draws for documents and video, plus the
/// image icon of `ImageChipButton`.
const CHIP_ICONS: &[(&str, &[u8])] = &[
    (
        "chip/pdf.svg",
        include_bytes!("chip-icons/pdf.svg") as &[u8],
    ),
    (
        "chip/word.svg",
        include_bytes!("chip-icons/word.svg") as &[u8],
    ),
    (
        "chip/spreadsheet.svg",
        include_bytes!("chip-icons/spreadsheet.svg") as &[u8],
    ),
    (
        "chip/slides.svg",
        include_bytes!("chip-icons/slides.svg") as &[u8],
    ),
    (
        "chip/epub.svg",
        include_bytes!("chip-icons/epub.svg") as &[u8],
    ),
    (
        "chip/video.svg",
        include_bytes!("chip-icons/video.svg") as &[u8],
    ),
    (
        "chip/image.svg",
        include_bytes!("chip-icons/image.svg") as &[u8],
    ),
];

/// The icon asset of a chip kind, or `None` for a file without a document icon.
pub fn chip_icon(kind: ChipKind) -> Option<&'static str> {
    Some(match kind {
        ChipKind::File => return None,
        ChipKind::Image => "chip/image.svg",
        ChipKind::Video => "chip/video.svg",
        ChipKind::Pdf => "chip/pdf.svg",
        ChipKind::Word => "chip/word.svg",
        ChipKind::Spreadsheet => "chip/spreadsheet.svg",
        ChipKind::Slides => "chip/slides.svg",
        ChipKind::Epub => "chip/epub.svg",
    })
}

/// The version control and hosting marks of `SourceControlSettings` (`VcsIcon`, `SourceControlProviderIcon`).
const SOURCE_CONTROL_ICONS: &[(&str, &[u8])] = &[
    (
        "source-control/github-dark.svg",
        include_bytes!("source-control-icons/github-dark.svg") as &[u8],
    ),
    (
        "source-control/github-light.svg",
        include_bytes!("source-control-icons/github-light.svg") as &[u8],
    ),
    (
        "source-control/gitlab.svg",
        include_bytes!("source-control-icons/gitlab.svg") as &[u8],
    ),
    (
        "source-control/gitcafe.svg",
        include_bytes!("source-control-icons/gitcafe.svg") as &[u8],
    ),
    (
        "source-control/forgejo.svg",
        include_bytes!("source-control-icons/forgejo.svg") as &[u8],
    ),
    (
        "source-control/bitbucket.svg",
        include_bytes!("source-control-icons/bitbucket.svg") as &[u8],
    ),
    (
        "source-control/azure-devops.svg",
        include_bytes!("source-control-icons/azure-devops.svg") as &[u8],
    ),
    (
        "source-control/git.svg",
        include_bytes!("source-control-icons/git.svg") as &[u8],
    ),
    (
        "source-control/jj.svg",
        include_bytes!("source-control-icons/jj.svg") as &[u8],
    ),
    (
        "source-control/tracker-linear.svg",
        include_bytes!("source-control-icons/tracker-linear.svg") as &[u8],
    ),
    (
        "source-control/tracker-jira.svg",
        include_bytes!("source-control-icons/tracker-jira.svg") as &[u8],
    ),
];

/// The marks of the secret providers (`SecretProviderKindIcon`).
const SECRET_ICONS: &[(&str, &[u8])] = &[
    (
        "secret/one_password.svg",
        include_bytes!("source-control-icons/one_password.svg") as &[u8],
    ),
    (
        "secret/openbao.svg",
        include_bytes!("source-control-icons/openbao.svg") as &[u8],
    ),
    (
        "secret/aws_secrets_manager.svg",
        include_bytes!("source-control-icons/aws_secrets_manager.svg") as &[u8],
    ),
];

/// The mark of a secret provider kind, or `None` for a kind the web draws as a key.
pub fn secret_provider_icon(kind: &str) -> Option<&'static str> {
    SECRET_ICONS
        .iter()
        .find(|(path, _)| {
            path.strip_prefix("secret/")
                .and_then(|p| p.strip_suffix(".svg"))
                == Some(kind)
        })
        .map(|(path, _)| *path)
}

/// The mark of a version control system or hosting provider kind, or `None` for a kind without one.
pub fn source_control_icon(kind: &str, dark: bool) -> Option<&'static str> {
    let scheme = if dark { "dark" } else { "light" };
    [
        format!("source-control/{kind}-{scheme}.svg"),
        format!("source-control/{kind}.svg"),
    ]
    .iter()
    .find_map(|wanted| SOURCE_CONTROL_ICONS.iter().find(|(path, _)| path == wanted))
    .map(|(path, _)| *path)
}

/// The asset path of a project's lucide icon, `folder-code` (the web's fallback) for an unknown name.
pub fn lucide_path(name: &str) -> SharedString {
    let path = format!("icons/{name}.svg");
    let known =
        !name.contains(['/', '.']) && AppAssets.load(&path).is_ok_and(|bytes| bytes.is_some());
    if known {
        path
    } else {
        "icons/folder-code.svg".to_owned()
    }
    .into()
}

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            "mobile-store-codes/app-store.png" => {
                return Ok(Some(Cow::Borrowed(include_bytes!(
                    "mobile-store-codes/app-store.png"
                ))));
            }
            "mobile-store-codes/google-play.png" => {
                return Ok(Some(Cow::Borrowed(include_bytes!(
                    "mobile-store-codes/google-play.png"
                ))));
            }
            _ => {}
        }
        if path == MESSAGE_SQUARE_DASHED {
            return Ok(Some(Cow::Borrowed(MESSAGE_SQUARE_DASHED_SVG.as_bytes())));
        }
        if path == SNAP_SHOT {
            return Ok(Some(Cow::Borrowed(SNAP_SHOT_SVG.as_bytes())));
        }
        if path == MAC_SCREEN_RECORDING {
            return Ok(Some(Cow::Borrowed(MAC_SCREEN_RECORDING_SVG.as_bytes())));
        }
        if path == MAC_ACCESSIBILITY {
            return Ok(Some(Cow::Borrowed(MAC_ACCESSIBILITY_SVG.as_bytes())));
        }
        if path == STAGE_DEV {
            return Ok(Some(Cow::Borrowed(include_bytes!("stage-dev.svg"))));
        }
        if path == STAGE_NIGHTLY {
            return Ok(Some(Cow::Borrowed(include_bytes!("stage-nightly.svg"))));
        }
        if path == DIFF_SYMBOL_MODIFIED {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "diff-symbol-modified.svg"
            ))));
        }
        if path == STAGE_DEV_BUTTON {
            return Ok(Some(Cow::Borrowed(include_bytes!("stage-dev-button.svg"))));
        }
        if path == STAGE_NIGHTLY_BUTTON {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "stage-nightly-button.svg"
            ))));
        }
        if let Some((_, bytes)) = PROVIDER_ICONS.iter().find(|(known, _)| *known == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some((_, bytes)) = SOURCE_CONTROL_ICONS
            .iter()
            .find(|(known, _)| *known == path)
        {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some((_, bytes)) = SECRET_ICONS.iter().find(|(known, _)| *known == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some((_, bytes)) = CHIP_ICONS.iter().find(|(known, _)| *known == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some((_, bytes)) = EDITOR_ICONS.iter().find(|(known, _)| *known == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        // A project's lucide icon is any of the catalog's, which only `AllAssets` embeds.
        match gpui_kit_assets::Assets.load(path) {
            Ok(Some(bytes)) => Ok(Some(bytes)),
            _ => gpui_kit_assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit_assets::Assets.list(path)?;
        if MESSAGE_SQUARE_DASHED.starts_with(path) {
            paths.push(MESSAGE_SQUARE_DASHED.into());
        }
        if SNAP_SHOT.starts_with(path) {
            paths.push(SNAP_SHOT.into());
        }
        for icon in [MAC_SCREEN_RECORDING, MAC_ACCESSIBILITY] {
            if icon.starts_with(path) {
                paths.push(icon.into());
            }
        }
        paths.extend(ExtraIcons.list(path)?);
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit_assets::IconName;

    #[test]
    fn lucide_names_resolve_or_fall_back_to_folder_code() {
        assert_eq!(lucide_path("star"), "icons/star.svg");
        assert_eq!(
            lucide_path("message-square-dashed"),
            "icons/message-square-dashed.svg"
        );
        assert_eq!(lucide_path("not-an-icon"), "icons/folder-code.svg");
        assert_eq!(lucide_path("../secret"), "icons/folder-code.svg");
        assert!(AppAssets.load("icons/folder-code.svg").unwrap().is_some());
    }

    #[test]
    fn every_chip_icon_loads() {
        for (path, _) in CHIP_ICONS {
            assert!(AppAssets.load(path).unwrap().is_some(), "{path}");
        }
        assert!(chip_icon(ChipKind::File).is_none());
        assert!(chip_icon(ChipKind::Pdf).is_some());
    }

    #[test]
    fn every_catalog_icon_the_app_uses_loads() {
        for icon in [
            IconName::Paperclip,
            IconName::Settings2,
            IconName::Palette,
            IconName::Sun,
            IconName::Moon,
            IconName::Paintbrush,
            IconName::MessageSquareText,
            IconName::MessagesSquare,
            IconName::Keyboard,
            IconName::Bot,
            IconName::Globe,
            IconName::Smartphone,
            IconName::CalendarClock,
            IconName::FolderTree,
            IconName::ShieldCheck,
            IconName::KeyRound,
            IconName::Wrench,
            IconName::FlaskConical,
            IconName::Archive,
            IconName::PanelsTopLeft,
            IconName::Undo2,
            IconName::File,
            IconName::SquareMenu,
            IconName::PanelBottom,
            IconName::SquareSplitHorizontal,
            IconName::SquareSplitVertical,
            IconName::Plus,
            IconName::Trash,
            IconName::Square,
            IconName::SquareTerminal,
            IconName::X,
            IconName::ChevronDown,
            IconName::SquareArrowOutUpRight,
            IconName::FileDiff,
            IconName::Pin,
            IconName::PinOff,
            IconName::Search,
            IconName::Server,
            IconName::Cloud,
            IconName::Terminal,
            IconName::Monitor,
            IconName::Laptop,
            IconName::HardDrive,
            IconName::ListFilter,
            IconName::FolderPlus,
            IconName::SquarePen,
            IconName::Folder,
            IconName::FolderGit,
            IconName::FolderGit2,
            IconName::RotateCcwClock,
            IconName::GitBranch,
            IconName::ShieldOff,
            IconName::Lock,
            IconName::PenLine,
            IconName::Sparkles,
            IconName::GitPullRequest,
            IconName::ChartNoAxesColumn,
            IconName::CircleArrowUp,
            IconName::CircleDashed,
            IconName::CircleDotDashed,
            IconName::CircleDot,
            IconName::CircleSlash,
            IconName::CircleAlert,
            IconName::Clock,
            IconName::Check,
            IconName::GitPullRequestArrow,
            IconName::GitPullRequestDraft,
            IconName::GitPullRequestClosed,
            IconName::GitMerge,
            IconName::Layers,
            IconName::ArrowRightLeft,
            IconName::Computer,
            IconName::CloudUpload,
            IconName::GitBranchPlus,
            IconName::GitCommitHorizontal,
            IconName::CloudDownload,
            IconName::Info,
        ] {
            let loaded = AppAssets.load(&icon.path()).ok().flatten();
            assert!(loaded.is_some(), "{} is not embedded", icon.path());
        }
        assert!(
            AppAssets
                .load(MESSAGE_SQUARE_DASHED)
                .ok()
                .flatten()
                .is_some()
        );
        assert!(AppAssets.load(SNAP_SHOT).ok().flatten().is_some());
        for icon in [MAC_SCREEN_RECORDING, MAC_ACCESSIBILITY] {
            assert!(AppAssets.load(icon).ok().flatten().is_some(), "{icon}");
        }
    }

    #[test]
    fn editor_icons_resolve_and_load() {
        assert_eq!(editor_icon("zed", true), Some("editors/zed-dark.svg"));
        assert_eq!(editor_icon("zed", false), Some("editors/zed-light.svg"));
        assert_eq!(
            editor_icon("cursor", true),
            Some("providers/cursor-dark.svg")
        );
        assert_eq!(editor_icon("trae", true), None);
        for id in [
            "cursor",
            "kiro",
            "vscode",
            "zed",
            "antigravity",
            "idea",
            "file-manager",
        ] {
            for dark in [true, false] {
                let path = editor_icon(id, dark).expect(id);
                assert!(AppAssets.load(path).ok().flatten().is_some(), "{path}");
            }
        }
    }

    #[test]
    fn provider_icons_follow_the_color_scheme() {
        assert_eq!(
            provider_icon("codex", true),
            Some("providers/codex-dark.svg")
        );
        assert_eq!(
            provider_icon("codex", false),
            Some("providers/codex-light.svg")
        );
        assert_eq!(
            provider_icon("claudeAgent", true),
            Some("providers/claudeAgent.svg")
        );
        assert_eq!(
            provider_icon("antigravity", false),
            Some("providers/antigravity.png")
        );
        assert_eq!(provider_icon("acpRegistry", false), None);
        for (path, _) in PROVIDER_ICONS {
            assert!(AppAssets.load(path).ok().flatten().is_some(), "{path}");
        }
    }
}
