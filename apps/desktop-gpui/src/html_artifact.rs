//! Interactive HTML artifacts rendered in an isolated, ephemeral WebKit view.
//!
//! The view receives bytes fetched through the environment's signed asset route, never the signed
//! URL itself. A per-view scheme handler serves a static wrapper and the artifact, both with
//! response policies that deny network access and native bridges. The artifact frame is sandboxed
//! without `allow-same-origin`, so its origin is opaque even though the wrapper is trusted.

mod reference;
pub(crate) use reference::{Reference, reference};
use std::sync::Arc;

pub(crate) const MAX_ARTIFACT_BYTES: usize = 25 * 1024 * 1024;

pub(crate) const SCHEME: &str = "t3-html-artifact";
pub(crate) const WRAPPER_URL: &str = "t3-html-artifact://bundle/wrapper";
pub(crate) const ARTIFACT_URL: &str = "t3-html-artifact://bundle/artifact";

pub(crate) const WRAPPER_CSP: &str = "default-src 'none'; script-src 'none'; style-src 'unsafe-inline'; frame-src t3-html-artifact:; object-src 'none'; base-uri 'none'; form-action 'none'";
pub(crate) const ARTIFACT_CSP: &str = "sandbox allow-scripts allow-forms; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; media-src data:; connect-src 'none'; frame-src 'none'; child-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; manifest-src 'none'; worker-src 'none'";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Artifact {
    pub(crate) html: Arc<str>,
}

#[derive(Clone, Debug)]
pub(crate) struct Reply(async_channel::Sender<Option<Artifact>>);

impl PartialEq for Reply {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_channel(&other.0)
    }
}

impl Eq for Reply {}

impl Reply {
    pub(crate) fn channel() -> (Self, async_channel::Receiver<Option<Artifact>>) {
        let (sender, receiver) = async_channel::bounded(1);
        (Self(sender), receiver)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    pub(crate) async fn closed(&self) {
        self.0.closed().await;
    }

    pub(crate) fn finish(self, artifact: Option<Artifact>) {
        let _ = self.0.try_send(artifact);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SchemeResource {
    Wrapper,
    Artifact,
    NotFound,
}

pub(crate) fn scheme_resource(url: &str) -> SchemeResource {
    match url {
        WRAPPER_URL => SchemeResource::Wrapper,
        ARTIFACT_URL => SchemeResource::Artifact,
        _ => SchemeResource::NotFound,
    }
}

/// Only the wrapper's main frame and the artifact child frame may navigate.
pub(crate) fn navigation_allowed(url: &str, target_main_frame: Option<bool>) -> bool {
    match target_main_frame {
        Some(true) => url == WRAPPER_URL,
        Some(false) => url == ARTIFACT_URL,
        None => false,
    }
}

pub(crate) fn response_allowed(url: &str, mime_type: Option<&str>) -> bool {
    mime_type
        .and_then(|mime| mime.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/html"))
        && !matches!(scheme_resource(url), SchemeResource::NotFound)
}

/// No script, handler, or variable page data lives in the wrapper.
pub(crate) fn wrapper_html() -> String {
    format!(
        r##"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
html,body{{margin:0;width:100%;height:100%;overflow:hidden;background:transparent}}
iframe{{display:block;width:100%;height:100%;border:0;background:transparent}}
</style>
</head>
<body>
<iframe title="HTML artifact" src="{ARTIFACT_URL}" sandbox="allow-scripts allow-forms" referrerpolicy="no-referrer"></iframe>
</body>
</html>"##
    )
}

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub(crate) use macos::ArtifactWebView;

#[cfg(all(target_os = "macos", not(test)))]
pub(crate) use macos::restricted_ui_delegate;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_fixed_scheme_resources_exist() {
        assert_eq!(scheme_resource(WRAPPER_URL), SchemeResource::Wrapper);
        assert_eq!(scheme_resource(ARTIFACT_URL), SchemeResource::Artifact);
        for url in [
            "t3-html-artifact://bundle/wrapper?next=https://example.com",
            "t3-html-artifact://bundle/other",
            "t3-html-artifact://other/wrapper",
            "https://example.com/",
            "file:///etc/passwd",
        ] {
            assert_eq!(scheme_resource(url), SchemeResource::NotFound, "{url}");
        }
    }

    #[test]
    fn navigation_is_limited_to_the_wrapper_and_artifact_frames() {
        assert!(navigation_allowed(WRAPPER_URL, Some(true)));
        assert!(navigation_allowed(ARTIFACT_URL, Some(false)));
        assert!(!navigation_allowed(ARTIFACT_URL, Some(true)));
        assert!(!navigation_allowed(WRAPPER_URL, Some(false)));
        assert!(!navigation_allowed(ARTIFACT_URL, None));
        assert!(!navigation_allowed("https://example.com", Some(false)));
        assert!(!navigation_allowed("file:///etc/passwd", Some(true)));
    }

    #[test]
    fn wrapper_and_artifact_policies_are_opaque_and_offline() {
        let wrapper = wrapper_html();
        assert!(wrapper.contains(r#"sandbox="allow-scripts allow-forms""#));
        assert!(!wrapper.contains("allow-same-origin"));
        assert!(!wrapper.contains("<script"));
        assert!(WRAPPER_CSP.contains("script-src 'none'"));
        assert!(WRAPPER_CSP.contains("frame-src t3-html-artifact:"));
        assert!(ARTIFACT_CSP.contains("sandbox allow-scripts allow-forms"));
        assert!(!ARTIFACT_CSP.contains("allow-same-origin"));
        assert!(!ARTIFACT_CSP.contains("allow-popups"));
        assert!(!ARTIFACT_CSP.contains("allow-downloads"));
        for directive in [
            "default-src 'none'",
            "connect-src 'none'",
            "frame-src 'none'",
            "object-src 'none'",
            "base-uri 'none'",
            "form-action 'none'",
            "worker-src 'none'",
        ] {
            assert!(ARTIFACT_CSP.contains(directive), "{directive}");
        }
    }

    #[test]
    fn response_policy_rejects_downloads_and_foreign_urls() {
        assert!(response_allowed(
            ARTIFACT_URL,
            Some("text/html; charset=utf-8")
        ));
        assert!(response_allowed(ARTIFACT_URL, Some("text/html")));
        assert!(!response_allowed("https://example.com", Some("text/html")));
        assert!(!response_allowed(WRAPPER_URL, Some("application/pdf")));
    }

    #[test]
    fn artifact_reply_cancels_when_its_receiver_is_dropped() {
        let (reply, receiver) = Reply::channel();
        assert!(!reply.is_closed());
        drop(receiver);
        assert!(reply.is_closed());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_view_has_no_script_bridge_or_host_file_loading() {
        let source = include_str!("html_artifact/macos.rs");
        for forbidden in [
            "addScriptMessageHandler",
            "addUserScript",
            "evaluateJavaScript",
            "loadFileURL",
            "loadHTMLString",
        ] {
            assert!(!source.contains(forbidden), "{forbidden}");
        }
        assert!(source.contains("nonPersistentDataStore"));
        assert!(source.contains("runOpenPanelWithParameters"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn artifact_urls_are_valid_foundation_urls() {
        use objc2_foundation::{NSString, NSURL};
        for url in [WRAPPER_URL, ARTIFACT_URL] {
            assert!(
                NSURL::URLWithString(&NSString::from_str(url)).is_some(),
                "{url}"
            );
        }
    }
}
