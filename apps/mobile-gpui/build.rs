type Slots<'a> = std::collections::BTreeSet<&'a str>;

fn catalog_label(value: &serde_json::Value) -> Option<(String, Slots<'_>)> {
    match value.as_str() {
        Some(text) => Some((text.to_owned(), Slots::new())),
        None => catalog_text(value.as_array()?),
    }
}

/// Text with its named slots written as `{name}`, in the order this language uses.
fn catalog_text(parts: &[serde_json::Value]) -> Option<(String, Slots<'_>)> {
    let mut text = String::new();
    let mut slots = Slots::new();
    for part in parts {
        if let Some(part) = part.as_str() {
            text.push_str(part);
            continue;
        }
        let [name] = part.as_array()?.as_slice() else {
            return None;
        };
        let name = name.as_str()?;
        text.push_str(&format!("{{{name}}}"));
        slots.insert(name);
    }
    Some((text, slots))
}

/// The text of a message with one plural in it, for each plural category.
fn catalog_plural(value: &serde_json::Value) -> Option<Vec<(&str, String)>> {
    let parts = value.as_array()?;
    let (at, forms) = parts.iter().enumerate().find_map(|(at, part)| {
        let [_, kind, forms] = part.as_array()?.as_slice() else {
            return None;
        };
        (kind == "plural").then_some((at, forms.as_object()?))
    })?;
    let (before, _) = catalog_text(&parts[..at])?;
    let (after, _) = catalog_text(&parts[at + 1..])?;
    forms
        .iter()
        .map(|(category, text)| {
            let (text, _) = catalog_label(text)?;
            let category = if category == "=1" { "one" } else { category };
            Some((category, format!("{before}{text}{after}")))
        })
        .collect::<Option<std::collections::BTreeMap<_, _>>>()
        .map(|forms| forms.into_iter().collect())
}

type Choices = std::collections::BTreeMap<String, String>;

/// The message with these select arms taken. An arm this language lacks reads as `other`.
fn choose(value: &serde_json::Value, choices: &Choices) -> serde_json::Value {
    let Some(parts) = value.as_array() else {
        return value.clone();
    };
    let mut chosen = Vec::new();
    for part in parts {
        let arm = part.as_array().and_then(|part| {
            let [name, _, arms] = part.as_slice() else {
                return None;
            };
            let choice = choices.get(name.as_str()?)?;
            match arms.get(choice) {
                Some(arm) => Some(arm),
                None if choice == "=0" => None,
                None => arms.get("other"),
            }
        });
        match arm.map(|arm| choose(arm, choices)) {
            Some(serde_json::Value::Array(parts)) => chosen.extend(parts),
            Some(text) => chosen.push(text),
            None => chosen.push(part.clone()),
        }
    }
    chosen.into()
}

/// Every wording of a message: one for each select arm, and one for a plural's exact zero.
fn wordings(value: &serde_json::Value) -> Vec<(Choices, serde_json::Value)> {
    let open = |kind: &str| {
        value.as_array()?.iter().find_map(|part| {
            let [name, at, arms] = part.as_array()?.as_slice() else {
                return None;
            };
            (at == kind).then_some((name.as_str()?, arms.as_object()?))
        })
    };
    if let Some((name, arms)) = open("select") {
        return arms
            .keys()
            .flat_map(|arm| {
                let choice = Choices::from([(name.to_owned(), arm.clone())]);
                wordings(&choose(value, &choice))
                    .into_iter()
                    .map(move |(mut choices, value)| {
                        choices.extend(choice.clone());
                        (choices, value)
                    })
            })
            .collect();
    }
    let mut wordings = vec![(Choices::new(), value.clone())];
    if let Some((name, arms)) = open("plural")
        && arms.contains_key("=0")
    {
        let choice = Choices::from([(name.to_owned(), "=0".to_owned())]);
        let zero = choose(value, &choice);
        wordings.push((choice, zero));
    }
    wordings
}

fn settings_labels() {
    use std::{collections::BTreeMap, fs, path::PathBuf};
    let dir = PathBuf::from("../mobile/src/i18n/translations");
    println!("cargo:rerun-if-changed={}", dir.display());
    let labels = [
        "src/app/environment_settings.rs",
        "src/app.rs",
        "src/app/settings.rs",
        "src/app/messaging.rs",
        "src/app/transcript.rs",
        "src/app/transcript/code.rs",
        "src/app/transcript/fold.rs",
        "src/app/queue.rs",
        "src/model_catalog.rs",
        "src/model_catalog/notice.rs",
        "src/model_catalog/options.rs",
        "src/net/model_settings.rs",
        "src/net/thread_mode.rs",
        "src/app/thread_settings.rs",
        "src/app/thread_settings/sheet.rs",
        "src/app/thread_settings/list.rs",
        "src/app/thread_settings/choices.rs",
        "src/app/thread_settings/toolbar.rs",
        "src/app/thread_settings/notices.rs",
        "src/app/queue_sheet.rs",
        "src/app/context_sheet.rs",
        "src/app/artifact.rs",
        "src/app/away_voice.rs",
        "src/app/notice.rs",
        "src/app/quotes.rs",
        "src/app/tiles.rs",
        "src/app/draft/command_menu.rs",
        "src/composer_context.rs",
        "src/net/composer_search.rs",
        "src/app/mentions.rs",
        "src/app/popup.rs",
        "src/terminal_session.rs",
        "src/app/terminal.rs",
        "src/app/terminal/attach.rs",
        "src/app/terminal/menu.rs",
        "src/app/terminal/screen.rs",
        "src/app/terminal/surface.rs",
        "src/app/message_files.rs",
        "src/app/message_footer.rs",
        "src/app/user_message.rs",
        "src/app/work.rs",
        "src/app/work/detail.rs",
        "src/app/work/agents.rs",
        "src/app/work/dividers.rs",
        "src/app/work/images.rs",
        "src/app/work/opening.rs",
        "src/app/work/links.rs",
        "src/app/work/plan.rs",
        "src/app/work/setup.rs",
        "src/app/work/sign_in.rs",
        "src/app/work/stream.rs",
        "src/app/feed/marks.rs",
        "src/app/feed.rs",
        "src/app/feed/summary.rs",
        "src/app/feed/turns.rs",
        "src/app/outgoing.rs",
        "src/app/conversation.rs",
        "src/app/requests.rs",
        "src/app/requests/question.rs",
        "src/app/media.rs",
        "src/app/clips.rs",
        "src/app/link_menu.rs",
        "src/net/media.rs",
        "src/app/draft.rs",
        "src/app/draft_uploads.rs",
        "src/outbox.rs",
        "src/app/draft/document.rs",
        "src/app/draft/recovery.rs",
        "src/app/draft/shares.rs",
        "src/app/draft/attachments.rs",
        "src/app/draft/clipboard.rs",
        "src/app/draft/edit_menu.rs",
        "src/app/draft/inspector.rs",
        "src/net/inspect.rs",
        "src/net/uploads.rs",
        "src/compose.rs",
        "src/app/draft_voice.rs",
        "src/app/read_aloud.rs",
        "src/app/settings/read_aloud.rs",
        "src/dictation.rs",
        "src/app/appearance.rs",
        "src/app/settings/panels.rs",
        "src/app/mcp_apps.rs",
        "src/app/settings/threads.rs",
        "src/app/settings/about.rs",
        "src/app/settings/worktrees.rs",
        "src/app/settings/server.rs",
        "src/app/settings/archive.rs",
        "src/app/scheduled/voice.rs",
        "src/app/thread_header.rs",
        "src/app/appearance/rows.rs",
        "src/app/inbox.rs",
        "src/app/dialog.rs",
        "src/app/open_thread.rs",
        "src/app/thread_sheet.rs",
        "src/app/thread_agents.rs",
        "src/app/working_pill.rs",
        "src/app/thread_state.rs",
        "src/app/header_actions.rs",
        "src/app/host_pressure.rs",
        "src/app/thread_git.rs",
        "src/app/thread_repositories.rs",
        "src/app/linked_requests.rs",
        "src/app/git_overview.rs",
        "src/app/git_commit.rs",
        "src/app/git_branches.rs",
        "src/app/review.rs",
        "src/app/review/comment.rs",
        "src/app/review/load.rs",
        "src/app/review/menu.rs",
        "src/app/review/patch.rs",
        "src/app/review/place.rs",
        "src/app/review/rows.rs",
        "src/app/review/screen.rs",
        "src/app/review/sections.rs",
        "src/app/review/select.rs",
        "src/app/review/view.rs",
        "src/net/review.rs",
        "src/net/turns.rs",
        "src/app/files.rs",
        "src/app/files/archive.rs",
        "src/app/files/held.rs",
        "src/app/files/zip.rs",
        "src/app/files/tree.rs",
        "src/app/files/viewer.rs",
        "src/app/files/page.rs",
        "src/app/files/picture.rs",
        "src/app/files/player.rs",
        "src/app/files/preview.rs",
        "src/net/thread_git.rs",
        "src/app/navigation.rs",
        "src/app/swipe.rs",
        "src/snooze.rs",
        "src/app/thread_filters.rs",
        "src/app/thread_empty.rs",
        "src/app/usage_cards.rs",
        "src/app/usage_screen.rs",
        "src/app/usage_screen/access.rs",
        "src/app/usage_screen/progress.rs",
        "src/net/usage_report.rs",
        "src/net/usage_access.rs",
        "src/app/usage_limit_cards.rs",
        "src/app/usage_screen/account.rs",
        "src/app/usage_screen/account/reset.rs",
        "src/net.rs",
        "src/app/usage_screen/menu.rs",
        "src/app/usage_screen/view.rs",
        "src/app/thread_panels.rs",
        "src/app/thread_panels/asks.rs",
        "src/app/thread_panels/background.rs",
        "src/app/thread_panels/banners.rs",
        "src/app/thread_panels/commands.rs",
        "src/app/thread_panels/guest.rs",
        "src/app/thread_panels/handoff.rs",
        "src/app/thread_panels/place.rs",
        "src/app/row_menu.rs",
        "src/app/thread_panels/limits.rs",
        "src/app/thread_panels/link.rs",
        "src/app/thread_panels/linked.rs",
        "src/app/thread_panels/side_chat.rs",
        "src/app/thread_panels/sheet.rs",
        "src/app/thread_panels/subagent.rs",
        "src/app/thread_panels/workspace.rs",
        "src/host_paths.rs",
        "src/thread_features.rs",
        "src/net/asks.rs",
        "src/net/notices.rs",
        "src/net/thread_calls.rs",
        "src/app/previews.rs",
        "src/app/previews/browser.rs",
        "src/app/previews/tab_menu.rs",
        "src/app/previews/stream.rs",
        "src/app/previews/local.rs",
        "src/app/previews/device.rs",
        "src/app/previews/float.rs",
        "../../packages/client-runtime/src/device/stream.ts",
        "src/previews/tabs.rs",
    ]
    .map(|path| {
        println!("cargo:rerun-if-changed={path}");
        fs::read_to_string(path).unwrap()
    })
    .join("\n");
    let read = |lang: &str| -> BTreeMap<String, serde_json::Value> {
        serde_json::from_slice(&fs::read(dir.join(format!("{lang}.json"))).unwrap()).unwrap()
    };
    let base = read("en");
    let base: Vec<_> = base
        .iter()
        .flat_map(|(id, value)| {
            wordings(value)
                .into_iter()
                .map(move |(choices, value)| (id, choices, value))
        })
        .collect();
    let used: Vec<_> = base
        .iter()
        .filter_map(|(id, choices, value)| {
            let (text, slots) = catalog_label(value)?;
            labels
                .contains(&format!("{text:?}"))
                .then_some((*id, choices, text, slots))
        })
        .collect();
    // Check exhaustiveness per language so rustc never compares all 21,000 labels at once.
    let mut source =
        String::from("fn translation(lang:&str,label:&str)->Option<&'static str>{match lang {\n");
    let native: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_str(include_str!("resources/draft-labels.json")).unwrap();
    for lang in [
        "es", "zh", "pt-BR", "fr", "de", "ja", "ko", "pl", "ru", "sv",
    ] {
        source.push_str(&format!("{lang:?}=>match label {{\n"));
        let target = read(lang);
        let mut seen = std::collections::HashSet::new();
        for (id, choices, s, slots) in &used {
            let value = target.get(*id).map(|value| choose(value, choices));
            if let Some((t, translated_slots)) = value.as_ref().and_then(catalog_label)
                && translated_slots == *slots
                && !t.is_empty()
                && seen.insert(s)
            {
                source.push_str(&format!("{s:?}=>Some({t:?}),\n"));
            }
        }
        for (label, translations) in &native {
            if !seen.contains(label) {
                let text = &translations[lang];
                source.push_str(&format!("{label:?}=>Some({text:?}),\n"));
            }
        }
        source.push_str("_=>None},\n");
    }
    source.push_str("_=>None}}\n");
    source.push_str(
        "fn plural(lang:&str,category:&str,label:&str)->Option<&'static str>{match(lang,category,label){\n",
    );
    let native_plurals: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>> =
        serde_json::from_str(include_str!("resources/draft-plurals.json")).unwrap();
    let counted: BTreeMap<_, _> = base
        .iter()
        .filter_map(|(id, choices, value)| {
            let text = match catalog_plural(value) {
                Some(forms) => {
                    forms
                        .into_iter()
                        .find(|(category, _)| *category == "other")?
                        .1
                }
                // Other languages can need plural forms where English reads the same for all.
                None if !choices.is_empty() => {
                    catalog_label(value)
                        .filter(|(_, slots)| slots.contains("count"))?
                        .0
                }
                None => return None,
            };
            labels
                .contains(&format!("{text:?}"))
                .then_some((text, (*id, choices)))
        })
        .collect();
    for lang in [
        "en", "es", "zh", "pt-BR", "fr", "de", "ja", "ko", "pl", "ru", "sv",
    ] {
        let target = read(lang);
        for (label, (id, choices)) in &counted {
            let value = target.get(*id).map(|value| choose(value, choices));
            let forms = value.as_ref().and_then(|value| {
                catalog_plural(value).or_else(|| Some(vec![("other", catalog_label(value)?.0)]))
            });
            for (category, text) in forms.unwrap_or_default() {
                source.push_str(&format!(
                    "({lang:?},{category:?},{label:?})=>Some({text:?}),\n"
                ));
            }
        }
        for (label, translations) in &native_plurals {
            if !counted.contains_key(label) {
                for (category, text) in &translations[lang] {
                    source.push_str(&format!(
                        "({lang:?},{category:?},{label:?})=>Some({text:?}),\n"
                    ));
                }
            }
        }
    }
    source.push_str("_=>None}}\n");
    fs::write(
        PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("settings_labels.rs"),
        source,
    )
    .unwrap();
}
fn source_highlights() {
    use std::{fmt::Write, fs, path::PathBuf};
    let root = PathBuf::from("../mobile/modules/t3-highlights");
    let definitions = "../mobile/src/lib/highlights.generated.ts";
    println!("cargo:rerun-if-changed={definitions}");
    println!("cargo:rerun-if-changed={}/Vendor", root.display());
    println!("cargo:rerun-if-changed={}/cpp", root.display());
    let catalog = fs::read_to_string(definitions).unwrap();
    let mut code = String::from("fn language(key: &str) -> u8 {match key {\n");
    let (languages, themes) = catalog.split_once("HIGHLIGHTS_THEME_STYLES").unwrap();
    for line in languages
        .split_once(" = {")
        .unwrap()
        .1
        .split_once("};")
        .unwrap()
        .0
        .lines()
    {
        if let Some((key, value)) = line.trim().trim_end_matches(',').split_once(": ") {
            let key = key.trim_matches('"');
            let value: u8 = value.parse().unwrap();
            writeln!(code, "{key:?} => {value},").unwrap();
        }
    }
    code.push_str("_=>0}}\n");
    for scheme in ["light", "dark"] {
        let rows = themes
            .split_once(&format!("{scheme}: ["))
            .unwrap()
            .1
            .split_once("],\n  ]")
            .unwrap()
            .0;
        writeln!(code, "const {}: &[(u32,u8)] = &[", scheme.to_uppercase()).unwrap();
        for line in rows.lines().filter(|line| !line.trim().is_empty()) {
            let (color, flags) = line
                .trim()
                .trim_end_matches([',', ']'])
                .split_once(", ")
                .unwrap();
            let color =
                u32::from_str_radix(color.trim_start_matches("[\"#").trim_end_matches('"'), 16)
                    .unwrap();
            let flags: u8 = flags.parse().unwrap();
            writeln!(code, "({color},{flags}),").unwrap();
        }
        code.push_str("];\n");
    }
    fs::write(
        PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("source_styles.rs"),
        code,
    )
    .unwrap();
    // Keep the bounds checks and runtime configuration of T3HighlightsNative.podspec.
    cc::Build::new()
        .warnings(false)
        .opt_level(2)
        .std("gnu99")
        .define("WASM_RT_USE_MMAP", "0")
        .define("WASM_RT_MEMCHECK_BOUNDS_CHECK", "1")
        .define("WASM_RT_SKIP_SIGNAL_RECOVERY", "1")
        .includes(["cpp", "Vendor", "Vendor/highlights", "Vendor/wasm2c"].map(|p| root.join(p)))
        .files(
            [
                "cpp/t3_highlights.c",
                "Vendor/highlights/highlights.c",
                "Vendor/wasm2c/wasm-rt-impl.c",
                "Vendor/wasm2c/wasm-rt-mem-impl.c",
            ]
            .map(|p| root.join(p)),
        )
        .compile("t3_source_highlights");
}

/// The icon of a file by its name and extension, as the other clients choose it.
fn file_icons() {
    use std::{fmt::Write, fs, path::PathBuf};
    let table = "../../packages/shared/src/markdownFileIcon.ts";
    let images = fs::canonicalize("../mobile/assets/file-icons").unwrap();
    println!("cargo:rerun-if-changed={table}");
    println!("cargo:rerun-if-changed={}", images.display());
    let source = fs::read_to_string(table).unwrap();
    let mut code = String::new();
    for (name, constant) in [
        ("icon_by_name", "const FILE_ICON_BY_NAME"),
        ("icon_by_extension", "const FILE_ICON_BY_EXTENSION"),
    ] {
        writeln!(
            code,
            "fn {name}(key: &str) -> Option<&'static str> {{ Some(match key {{"
        )
        .unwrap();
        let (_, rows) = source.split_once(constant).unwrap();
        let (_, rows) = rows.split_once(" = {").unwrap();
        let (rows, _) = rows.split_once("};").unwrap();
        for (key, icon) in rows
            .split(',')
            .filter_map(|row| row.trim().split_once(": "))
        {
            let [key, icon] = [key, icon].map(|text| text.trim().trim_matches('"'));
            writeln!(code, "{key:?} => {icon:?},").unwrap();
        }
        code.push_str("_ => return None }) }\n");
    }
    code.push_str("static FILE_ICONS: &[(&str, &[u8])] = &[\n");
    let mut files: Vec<_> = fs::read_dir(&images)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    for path in files {
        let name = path.file_stem().unwrap().to_str().unwrap();
        if let Some(name) = name.strip_prefix("pierre_") {
            writeln!(code, "({name:?}, include_bytes!({path:?})),").unwrap();
        }
    }
    code.push_str("];\n");
    fs::write(
        PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("file_icons.rs"),
        code,
    )
    .unwrap();
}

const PREVIEWS: [&str; 7] = [
    "src/previews/bar.m",
    "src/previews/commands.m",
    "src/previews/controller.m",
    "src/previews/files.m",
    "src/previews/float.m",
    "src/previews/page.m",
    "src/previews/parts.m",
];

fn main() {
    file_icons();
    source_highlights();
    settings_labels();
    println!("cargo:rerun-if-changed=src/filter_buttons.m");
    println!("cargo:rerun-if-changed=src/search_header.m");
    println!("cargo:rerun-if-changed=src/tab_bar.m");
    println!("cargo:rerun-if-changed=src/glass.m");
    println!("cargo:rerun-if-changed=src/phone.m");
    println!("cargo:rerun-if-changed=src/clip_player.m");
    println!("cargo:rerun-if-changed=src/speech_player.m");
    println!("cargo:rerun-if-changed=src/mcp_app.m");
    println!("cargo:rerun-if-changed=src/feed_dialog.m");
    println!("cargo:rerun-if-changed=src/attachment_picker.m");
    println!("cargo:rerun-if-changed=src/clipboard.m");
    println!("cargo:rerun-if-changed=src/edit_menu.m");
    println!("cargo:rerun-if-changed=src/draft_preview.m");
    println!("cargo:rerun-if-changed=src/outbox.m");
    println!("cargo:rerun-if-changed=src/draft_document.m");
    println!("cargo:rerun-if-changed=src/gallery.m");
    println!("cargo:rerun-if-changed=src/dictation.m");
    println!("cargo:rerun-if-changed=src/qr_camera.m");
    println!("cargo:rerun-if-changed=src/file_viewer.m");
    println!("cargo:rerun-if-changed=src/file_media.m");
    println!("cargo:rerun-if-changed=src/terminal_input.m");
    println!("cargo:rerun-if-changed=src/previews");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("ios") {
        return;
    }

    cc::Build::new()
        .file("src/dictation.m")
        .file("src/qr_camera.m")
        .file("src/phone.m")
        .file("src/clip_player.m")
        .file("src/speech_player.m")
        .file("src/mcp_app.m")
        .file("src/feed_dialog.m")
        .file("src/attachment_picker.m")
        .file("src/clipboard.m")
        .file("src/edit_menu.m")
        .file("src/draft_preview.m")
        .file("src/outbox.m")
        .file("src/draft_document.m")
        .file("src/gallery.m")
        .file("src/glass.m")
        .file("src/filter_buttons.m")
        .file("src/search_header.m")
        .file("src/tab_bar.m")
        .file("src/file_viewer.m")
        .file("src/file_media.m")
        .file("src/terminal_input.m")
        .files(PREVIEWS)
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .compile("t3_qr_camera");
    for framework in [
        "AVFoundation",
        "CoreMedia",
        "AVKit",
        "MediaPlayer",
        "WebKit",
        "PDFKit",
        "UniformTypeIdentifiers",
        "Photos",
        "PhotosUI",
        "QuickLook",
        "ImageIO",
        "Speech",
        "UIKit",
        "Foundation",
        "QuartzCore",
        "UserNotifications",
        "CoreMotion",
        "CoreText",
        "Network",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
