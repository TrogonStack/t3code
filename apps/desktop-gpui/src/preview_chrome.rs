use std::path::{Path, PathBuf};

pub fn supported() -> bool {
    false
}

pub async fn executable() -> Result<PathBuf, &'static str> {
    Err("Chrome Headless Shell is unavailable.")
}

#[derive(Clone, Copy)]
struct Release<'a> {
    platform: &'static str,
    bytes: u64,
    sha256: &'a str,
}

async fn install(
    _home: &Path,
    _release: Release<'_>,
    _response: impl Future<Output = Result<reqwest::Response, &'static str>>,
) -> Result<PathBuf, &'static str> {
    Err("Chrome Headless Shell is unavailable.")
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
    }
}
