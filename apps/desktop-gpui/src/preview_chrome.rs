use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use zip::{CompressionMethod, ZipArchive};

const VERSION: &str = "158.0.8127.88";
const BINARY: &str = "chrome-headless-shell";
const DOWNLOAD: &str = "Could not download the preview browser.";
const INVALID: &str = "The preview browser download failed verification.";
const SAVE: &str = "Could not save the preview browser.";
const UNPACK: &str = "Could not unpack the preview browser.";

#[derive(Clone, Copy)]
struct Release<'a> {
    platform: &'static str,
    bytes: u64,
    sha256: &'a str,
}

// Keep the pins in sync with apps/server/src/preview/PreviewBrowser.ts.
fn release() -> Option<Release<'static>> {
    use std::env::consts::{ARCH, OS};
    Some(match (OS, ARCH) {
        ("linux", "x86_64") => Release {
            platform: "linux64",
            bytes: 132_091_593,
            sha256: "63401333cc587645bfaeea7f0c90958b327d249251e23954a47f30112ca23d5b",
        },
        ("linux", "aarch64") => Release {
            platform: "linux-arm64",
            bytes: 129_942_265,
            sha256: "9f89b7ef6574e4bbf6ddda9f17f1fab5626e93d6f7d852653232d0d3554df975",
        },
        ("macos", "aarch64") => Release {
            platform: "mac-arm64",
            bytes: 105_060_087,
            sha256: "69320f6869c4defbbdac8b8fa83aef65dc63975e83bbd06899b75dbea5c464b3",
        },
        ("macos", "x86_64") => Release {
            platform: "mac-x64",
            bytes: 112_314_759,
            sha256: "dc1ac31965cb2ec7794aed8c66127aceea304ae15353cd56fc4b8bde44091548",
        },
        _ => return None,
    })
}

pub fn supported() -> bool {
    release().is_some()
}

pub async fn executable() -> Result<PathBuf, &'static str> {
    static INSTALL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let release = release().ok_or("The preview browser is unavailable on this platform.")?;
    let home = std::env::var_os(crate::config::ENV_HOME)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join(".cache/t3code")))
        .filter(|path| path.is_absolute())
        .ok_or(SAVE)?;
    let _guard = INSTALL.lock().await;
    install(&home, release, fetch(release.platform)).await
}

async fn fetch(platform: &str) -> Result<reqwest::Response, &'static str> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15 * 60))
        .build()
        .map_err(|_| DOWNLOAD)?
        .get(format!(
            "https://storage.googleapis.com/chrome-for-testing-public/{VERSION}/{platform}/{BINARY}-{platform}.zip"
        ))
        .send()
        .await
        .map_err(|_| DOWNLOAD)
}

fn installed(directory: &Path) -> bool {
    directory.symlink_metadata().is_ok_and(|dir| dir.is_dir())
        && directory
            .join(BINARY)
            .symlink_metadata()
            .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o100 != 0)
}

async fn install(
    home: &Path,
    release: Release<'_>,
    response: impl Future<Output = Result<reqwest::Response, &'static str>>,
) -> Result<PathBuf, &'static str> {
    let root = home.join("tools").join(BINARY).join(release.platform);
    let destination = root.join(VERSION);
    if installed(&destination) {
        return Ok(destination.join(BINARY));
    }

    let mut response = response.await?;
    if !response.status().is_success() {
        return Err(DOWNLOAD);
    }
    if response
        .content_length()
        .is_some_and(|length| length != release.bytes)
    {
        return Err(INVALID);
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&root)
        .map_err(|_| SAVE)?;
    let mut file = tokio::fs::File::from_std(tempfile::tempfile_in(&root).map_err(|_| SAVE)?);
    let mut digest = Sha256::new();
    let mut remaining = release.bytes;
    while let Some(chunk) = response.chunk().await.map_err(|_| DOWNLOAD)? {
        remaining = remaining.checked_sub(chunk.len() as u64).ok_or(INVALID)?;
        digest.update(&chunk);
        file.write_all(&chunk).await.map_err(|_| SAVE)?;
    }
    if remaining != 0 || hex::encode(digest.finalize()) != release.sha256 {
        return Err(INVALID);
    }
    file.flush().await.map_err(|_| SAVE)?;
    let archive = file.into_std().await;
    let platform = release.platform;
    tokio::task::spawn_blocking(move || {
        let staging = tempfile::Builder::new()
            .prefix(".install-")
            .tempdir_in(root)
            .map_err(|_| SAVE)?;
        let unpacked = staging.path().join("browser");
        extract(archive, platform, &unpacked).map_err(|_| UNPACK)?;
        if !installed(&unpacked) {
            return Err(UNPACK);
        }
        if destination.exists() && !installed(&destination) {
            fs::rename(&destination, staging.path().join("incomplete")).map_err(|_| SAVE)?;
        }
        if fs::rename(&unpacked, &destination).is_err() && !installed(&destination) {
            return Err(SAVE);
        }
        Ok(destination.join(BINARY))
    })
    .await
    .map_err(|_| UNPACK)?
}

fn extract(file: fs::File, platform: &str, directory: &Path) -> io::Result<()> {
    let mut archive = ZipArchive::new(file)?;
    let prefix = format!("{BINARY}-{platform}/");
    let invalid = io::ErrorKind::InvalidData;
    let mut remaining = 512 * 1024 * 1024_u64;
    if archive.len() > 4096 {
        return Err(invalid.into());
    }
    fs::DirBuilder::new().mode(0o700).create(directory)?;
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        let relative = Path::new(entry.name().strip_prefix(&prefix).ok_or(invalid)?);
        let mode = entry.unix_mode().unwrap_or_default();
        let kind = mode & 0o170000;
        if relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
            || (kind != 0 && kind != if entry.is_dir() { 0o040000 } else { 0o100000 })
            || entry.encrypted()
            || !matches!(
                entry.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
        {
            return Err(invalid.into());
        }
        let path = directory.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(path)?;
            continue;
        }
        let size = entry.size();
        remaining = remaining.checked_sub(size).ok_or(invalid)?;
        fs::create_dir_all(path.parent().ok_or(invalid)?)?;
        let mut output = fs::File::create_new(path)?;
        if io::copy(&mut entry.take(size + 1), &mut output)? != size {
            return Err(invalid.into());
        }
        if mode & 0o777 != 0 {
            output.set_permissions(fs::Permissions::from_mode(mode & 0o777))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::{Cursor, Write};
    use std::os::unix::fs::PermissionsExt;
    use tokio_tungstenite::tungstenite::http::Response;

    fn archive(extra: Option<&str>) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for name in std::iter::once("chrome-headless-shell").chain(extra) {
            zip.start_file(
                format!("chrome-headless-shell-test/{name}"),
                zip::write::SimpleFileOptions::default().unix_permissions(0o755),
            )
            .unwrap();
            zip.write_all(b"browser").unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[tokio::test]
    async fn only_publishes_a_verified_browser_and_reuses_it_offline() {
        let home = tempfile::tempdir().unwrap();
        let bytes = archive(None);
        let release = Release {
            platform: "test",
            bytes: bytes.len() as u64,
            sha256: &hex::encode(Sha256::digest(&bytes)),
        };
        let fetch = || async { Ok(Response::new(bytes.clone()).into()) };

        for bad in [
            Release {
                bytes: release.bytes - 1,
                ..release
            },
            Release {
                sha256: "wrong",
                ..release
            },
        ] {
            assert!(install(home.path(), bad, fetch()).await.is_err());
        }
        let unsafe_zip = archive(Some("../outside"));
        let unsafe_release = Release {
            bytes: unsafe_zip.len() as u64,
            sha256: &hex::encode(Sha256::digest(&unsafe_zip)),
            ..release
        };
        assert!(
            install(home.path(), unsafe_release, async {
                Ok(Response::new(unsafe_zip).into())
            })
            .await
            .is_err()
        );

        let path = install(home.path(), release, fetch()).await.unwrap();
        assert!(path.starts_with(home.path()));
        assert_eq!(std::fs::read(&path).unwrap(), b"browser");
        assert_ne!(path.metadata().unwrap().permissions().mode() & 0o100, 0);
        let cached = install(home.path(), release, async { panic!("re-downloaded") })
            .await
            .unwrap();
        assert_eq!(cached, path);

        std::fs::write(path.with_file_name("leftover"), b"stale").unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(install(home.path(), release, fetch()).await.unwrap(), path);
        assert!(!path.with_file_name("leftover").exists());
    }
}
