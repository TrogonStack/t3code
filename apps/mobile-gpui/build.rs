fn catalog_label(value: &serde_json::Value) -> Option<(String, Option<&str>)> {
    use serde_json::Value::{Array, String as Text};

    if let Text(text) = value {
        return Some((text.clone(), None));
    }
    // Mobile stores an interpolated message as text surrounding a named slot.
    // Translators can move the slot to either end of the sentence.
    let (before, slot, after) = match value.as_array()?.as_slice() {
        [Text(a), Array(slot), Text(b)] => (a.as_str(), slot, b.as_str()),
        [Text(a), Array(slot)] => (a.as_str(), slot, ""),
        [Array(slot), Text(b)] => ("", slot, b.as_str()),
        _ => return None,
    };
    let [Text(name)] = slot.as_slice() else {
        return None;
    };
    matches!(
        name.as_str(),
        "query"
            | "name"
            | "count"
            | "percent"
            | "evenPace"
            | "time"
            | "elapsed"
            | "used"
            | "remaining"
    )
    .then(|| (format!("{before}{{{name}}}{after}"), Some(name.as_str())))
}

fn settings_labels() {
    use std::{collections::BTreeMap, fs, path::PathBuf};
    let dir = PathBuf::from("../mobile/src/i18n/translations");
    println!("cargo:rerun-if-changed={}", dir.display());
    let labels = [
        "src/app/settings.rs",
        "src/app/settings/panels.rs",
        "src/app/settings/threads.rs",
        "src/app/scheduled/voice.rs",
        "src/app/thread_header.rs",
        "src/app/appearance/rows.rs",
        "src/app/inbox.rs",
        "src/app/thread_filters.rs",
        "src/app/thread_empty.rs",
        "src/app/usage_screen.rs",
        "src/app/usage_limit_cards.rs",
        "src/app/usage_screen/account.rs",
        "src/app/usage_screen/account/reset.rs",
        "src/net.rs",
        "src/app/usage_screen/menu.rs",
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
    let used: Vec<_> = base
        .iter()
        .filter_map(|(id, value)| {
            let (text, slot) = catalog_label(value)?;
            labels
                .contains(&format!("{text:?}"))
                .then_some((id, text, slot))
        })
        .collect();
    let mut source = String::from(
        "fn translation(lang:&str,label:&str)->Option<&'static str>{match(lang,label){\n",
    );
    for lang in [
        "es", "zh", "pt-BR", "fr", "de", "ja", "ko", "pl", "ru", "sv",
    ] {
        let target = read(lang);
        let mut seen = std::collections::HashSet::new();
        for (id, s, slot) in &used {
            if let Some((t, translated_slot)) = target.get(*id).and_then(catalog_label)
                && translated_slot == *slot
                && !t.is_empty()
                && seen.insert(s)
            {
                source.push_str(&format!("({lang:?},{s:?})=>Some({t:?}),\n"));
            }
        }
    }
    source.push_str("_=>None}}");
    fs::write(
        PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("settings_labels.rs"),
        source,
    )
    .unwrap();
}
fn main() {
    settings_labels();
    println!("cargo:rerun-if-changed=src/filter_buttons.m");
    println!("cargo:rerun-if-changed=src/search_header.m");
    println!("cargo:rerun-if-changed=src/tab_bar.m");
    println!("cargo:rerun-if-changed=src/glass.m");
    println!("cargo:rerun-if-changed=src/phone.m");
    println!("cargo:rerun-if-changed=src/dictation.m");
    println!("cargo:rerun-if-changed=src/qr_camera.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("ios") {
        return;
    }

    cc::Build::new()
        .file("src/dictation.m")
        .file("src/qr_camera.m")
        .file("src/phone.m")
        .file("src/glass.m")
        .file("src/filter_buttons.m")
        .file("src/search_header.m")
        .file("src/tab_bar.m")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .compile("t3_qr_camera");
    for framework in [
        "AVFoundation",
        "Speech",
        "UIKit",
        "Foundation",
        "QuartzCore",
        "UserNotifications",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
