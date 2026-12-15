fn main() {
    println!("cargo:rerun-if-env-changed=T3CODE_GPUI_VERSION");
    let version = std::env::var("T3CODE_GPUI_VERSION")
        .ok()
        .map(|version| version.trim().to_owned())
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| {
            std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_owned())
        });
    println!("cargo:rustc-env=T3CODE_GPUI_VERSION={version}");
}
