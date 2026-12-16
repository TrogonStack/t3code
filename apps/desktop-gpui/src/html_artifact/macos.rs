#![allow(non_snake_case, unsafe_op_in_unsafe_fn)]

use super::*;
use gpui::{NativeView, Window};
use objc2::DefinedClass as _;
use objc2::MainThreadOnly as _;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread as _, define_class};
use objc2_foundation::{
    NSArray, NSDictionary, NSHTTPURLResponse, NSInteger, NSPoint, NSRect, NSSize, NSString, NSURL,
    NSURLRequest,
};
use objc2_web_kit::{
    WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKOpenPanelParameters, WKPermissionDecision, WKSecurityOrigin,
    WKUIDelegate, WKURLSchemeHandler, WKURLSchemeTask, WKWebView, WKWebViewConfiguration,
    WKWebpagePreferences, WKWebsiteDataStore,
};
use std::sync::Arc;

/// A WKWebView that can load only the artifact wrapper and its sandboxed child frame.
pub(crate) struct ArtifactWebView {
    pub(crate) native: NativeView,
    _web_view: Retained<WKWebView>,
    _navigation_delegate: Retained<ProtocolObject<dyn WKNavigationDelegate>>,
    _ui_delegate: Retained<ProtocolObject<dyn WKUIDelegate>>,
    _scheme_handler: Retained<ProtocolObject<dyn WKURLSchemeHandler>>,
}

impl ArtifactWebView {
    /// # Safety
    ///
    /// The caller must be on the main thread and the window must be able to host a native view.
    pub(crate) unsafe fn new(
        artifact: &Artifact,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Option<Self> {
        let mtm = objc2::MainThreadMarker::new()?;
        let handler = SchemeHandlerObject::new(mtm, artifact.html.clone());
        let configuration = WKWebViewConfiguration::new(mtm);
        configuration.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        let handler_object = ProtocolObject::from_retained(handler);
        unsafe {
            configuration.setURLSchemeHandler_forURLScheme(
                Some(&handler_object),
                &NSString::from_str(SCHEME),
            );
        }
        let preferences = objc2_web_kit::WKPreferences::new(mtm);
        unsafe {
            preferences.setJavaScriptCanOpenWindowsAutomatically(false);
            configuration.setPreferences(&preferences);
            let page_preferences = WKWebpagePreferences::new(mtm);
            page_preferences.setAllowsContentJavaScript(true);
            configuration.setDefaultWebpagePreferences(Some(&page_preferences));
            configuration.setAllowsAirPlayForMediaPlayback(false);
            configuration.setMediaTypesRequiringUserActionForPlayback(
                objc2_web_kit::WKAudiovisualMediaTypes::All,
            );
        }
        let web_view = unsafe {
            WKWebView::initWithFrame_configuration(
                WKWebView::alloc(mtm),
                NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.)),
                &configuration,
            )
        };
        unsafe {
            web_view.setAllowsBackForwardNavigationGestures(false);
            web_view.setAllowsLinkPreview(false);
        }
        let navigation = ProtocolObject::from_retained(NavigationDelegateObject::new(mtm));
        let ui = restricted_ui_delegate(mtm);
        unsafe {
            web_view.setNavigationDelegate(Some(&navigation));
            web_view.setUIDelegate(Some(&ui));
        }
        let url = NSURL::URLWithString(&NSString::from_str(WRAPPER_URL))?;
        let request = NSURLRequest::requestWithURL(&url);
        unsafe {
            web_view.loadRequest(&request);
        }
        let native = unsafe {
            let view = std::ptr::NonNull::new(Retained::as_ptr(&web_view) as *mut _)?;
            NativeView::new(view, window, cx)
        }
        .ok()?;
        Some(Self {
            native,
            _web_view: web_view,
            _navigation_delegate: navigation,
            _ui_delegate: ui,
            _scheme_handler: handler_object,
        })
    }
}

struct SchemeIvars {
    artifact: Arc<str>,
}

impl SchemeHandlerObject {
    fn new(mtm: objc2::MainThreadMarker, artifact: Arc<str>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(SchemeIvars { artifact });
        unsafe { objc2::msg_send![super(this), init] }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and SchemeHandler has no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "T3HtmlArtifactSchemeHandler"]
    #[ivars = SchemeIvars]
    struct SchemeHandlerObject;

    unsafe impl NSObjectProtocol for SchemeHandlerObject {}

    unsafe impl WKURLSchemeHandler for SchemeHandlerObject {
        #[unsafe(method(webView:startURLSchemeTask:))]
        unsafe fn webView_startURLSchemeTask(
            &self,
            _web_view: &WKWebView,
            task: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
            let Some(url) = task.request().URL() else {
                return;
            };
            let url_string = url.absoluteString().map(|value| value.to_string());
            match url_string.as_deref().map(scheme_resource) {
                Some(SchemeResource::Wrapper) => {
                    respond(task, &url, 200, WRAPPER_CSP, &wrapper_html())
                }
                Some(SchemeResource::Artifact) => {
                    respond(task, &url, 200, ARTIFACT_CSP, &self.ivars().artifact)
                }
                _ => respond(task, &url, 404, "default-src 'none'", ""),
            }
        }

        #[unsafe(method(webView:stopURLSchemeTask:))]
        unsafe fn webView_stopURLSchemeTask(
            &self,
            _web_view: &WKWebView,
            _task: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
        }
    }
);

struct NavigationIvars;

impl NavigationDelegateObject {
    fn new(mtm: objc2::MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(NavigationIvars);
        unsafe { objc2::msg_send![super(this), init] }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and NavigationDelegate has no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "T3HtmlArtifactNavigationDelegate"]
    #[ivars = NavigationIvars]
    struct NavigationDelegateObject;

    unsafe impl NSObjectProtocol for NavigationDelegateObject {}

    unsafe impl WKNavigationDelegate for NavigationDelegateObject {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        unsafe fn webView_decidePolicyForNavigationAction_decisionHandler(
            &self,
            _web_view: &WKWebView,
            action: &WKNavigationAction,
            decision_handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let allowed = action
                .request()
                .URL()
                .and_then(|url| url.absoluteString().map(|value| value.to_string()))
                .is_some_and(|url| {
                    navigation_allowed(&url, action.targetFrame().map(|frame| frame.isMainFrame()))
                });
            decision_handler.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        unsafe fn webView_decidePolicyForNavigationResponse_decisionHandler(
            &self,
            _web_view: &WKWebView,
            response: &WKNavigationResponse,
            decision_handler: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let response_url = response.response();
            let url = response_url
                .URL()
                .and_then(|url| url.absoluteString().map(|value| value.to_string()));
            let mime = response_url.MIMEType().map(|value| value.to_string());
            let allowed = url.is_some_and(|url| response_allowed(&url, mime.as_deref()));
            decision_handler.call((if allowed {
                WKNavigationResponsePolicy::Allow
            } else {
                WKNavigationResponsePolicy::Cancel
            },));
        }
    }
);

struct UiIvars;

pub(crate) fn restricted_ui_delegate(
    mtm: objc2::MainThreadMarker,
) -> Retained<ProtocolObject<dyn WKUIDelegate>> {
    ProtocolObject::from_retained(UiDelegateObject::new(mtm))
}

impl UiDelegateObject {
    fn new(mtm: objc2::MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(UiIvars);
        unsafe { objc2::msg_send![super(this), init] }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and UiDelegate has no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "T3HtmlArtifactUiDelegate"]
    #[ivars = UiIvars]
    struct UiDelegateObject;

    unsafe impl NSObjectProtocol for UiDelegateObject {}

    unsafe impl WKUIDelegate for UiDelegateObject {
        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        unsafe fn webView_runJavaScriptAlertPanelWithMessage_initiatedByFrame_completionHandler(
            &self,
            _web_view: &WKWebView,
            _message: &NSString,
            _frame: &objc2_web_kit::WKFrameInfo,
            completion_handler: &block2::DynBlock<dyn Fn()>,
        ) {
            completion_handler.call(());
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        unsafe fn webView_runJavaScriptConfirmPanelWithMessage_initiatedByFrame_completionHandler(
            &self,
            _web_view: &WKWebView,
            _message: &NSString,
            _frame: &objc2_web_kit::WKFrameInfo,
            completion_handler: &block2::DynBlock<dyn Fn(objc2::runtime::Bool)>,
        ) {
            completion_handler.call((false.into(),));
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        unsafe fn webView_runJavaScriptTextInputPanelWithPrompt_defaultText_initiatedByFrame_completionHandler(
            &self,
            _web_view: &WKWebView,
            _prompt: &NSString,
            _default_text: Option<&NSString>,
            _frame: &objc2_web_kit::WKFrameInfo,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSString)>,
        ) {
            completion_handler.call((std::ptr::null_mut(),));
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        unsafe fn webView_requestMediaCapturePermissionForOrigin_initiatedByFrame_type_decisionHandler(
            &self,
            _web_view: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &objc2_web_kit::WKFrameInfo,
            _type: objc2_web_kit::WKMediaCaptureType,
            decision_handler: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            decision_handler.call((WKPermissionDecision::Deny,));
        }

        #[unsafe(method(webView:requestDeviceOrientationAndMotionPermissionForOrigin:initiatedByFrame:decisionHandler:))]
        unsafe fn webView_requestDeviceOrientationAndMotionPermissionForOrigin_initiatedByFrame_decisionHandler(
            &self,
            _web_view: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &objc2_web_kit::WKFrameInfo,
            decision_handler: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            decision_handler.call((WKPermissionDecision::Deny,));
        }

        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        unsafe fn webView_runOpenPanelWithParameters_initiatedByFrame_completionHandler(
            &self,
            _web_view: &WKWebView,
            _parameters: &WKOpenPanelParameters,
            _frame: &objc2_web_kit::WKFrameInfo,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
        ) {
            completion_handler.call((std::ptr::null_mut(),));
        }
    }
);

fn respond(
    task: &ProtocolObject<dyn WKURLSchemeTask>,
    url: &NSURL,
    status: NSInteger,
    csp: &str,
    body: &str,
) {
    let content_type = NSString::from_str("text/html; charset=utf-8");
    let content_security_policy = NSString::from_str(csp);
    let no_store = NSString::from_str("no-store");
    let no_referrer = NSString::from_str("no-referrer");
    let nosniff = NSString::from_str("nosniff");
    let content_length = NSString::from_str(&body.len().to_string());
    let headers = NSDictionary::from_slices(
        &[
            &*NSString::from_str("Content-Type"),
            &*NSString::from_str("Content-Security-Policy"),
            &*NSString::from_str("Cache-Control"),
            &*NSString::from_str("Referrer-Policy"),
            &*NSString::from_str("X-Content-Type-Options"),
            &*NSString::from_str("Content-Length"),
        ],
        &[
            &*content_type,
            &*content_security_policy,
            &*no_store,
            &*no_referrer,
            &*nosniff,
            &*content_length,
        ],
    );
    let response = NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
        NSHTTPURLResponse::alloc(),
        url,
        status,
        Some(&NSString::from_str("HTTP/1.1")),
        Some(&headers),
    );
    let Some(response) = response else {
        return;
    };
    unsafe {
        task.didReceiveResponse(&response);
        if status == 200 && !body.is_empty() {
            let data =
                objc2_foundation::NSData::dataWithBytes_length(body.as_ptr().cast(), body.len());
            task.didReceiveData(&data);
        }
        task.didFinish();
    }
}
