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
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let source = "src/preview_stream/decoder.c";
        let object =
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("decoder.o");
        let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        let arch = if arch == "aarch64" { "arm64" } else { &arch };
        println!("cargo:rerun-if-changed={source}");
        let status = std::process::Command::new("xcrun")
            .args([
                "clang", "-arch", arch, "-O2", "-fblocks", "-c", source, "-o",
            ])
            .arg(&object)
            .status()
            .expect("compile device video decoder");
        assert!(status.success(), "device video decoder failed to compile");
        println!("cargo:rustc-link-arg={}", object.display());
        for framework in ["VideoToolbox", "CoreMedia", "CoreVideo", "CoreFoundation"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        if std::env::var("PROFILE").as_deref() == Ok("debug") {
            let source = "scripts/device-webrtc.m";
            println!("cargo:rerun-if-changed={source}");
            let status = std::process::Command::new("xcrun")
                .args([
                    "clang",
                    "-arch",
                    arch,
                    "-fobjc-arc",
                    "-framework",
                    "Foundation",
                    "-framework",
                    "WebKit",
                    "-framework",
                    "AppKit",
                    source,
                    "-o",
                ])
                .arg(object.with_file_name("t3-device-webrtc"))
                .status()
                .expect("compile device WebRTC receiver");
            assert!(status.success(), "device WebRTC receiver failed to compile");
        }
    }
}
