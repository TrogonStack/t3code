#![allow(non_snake_case, unsafe_op_in_unsafe_fn)]

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadOnly as _, define_class};
use objc2_foundation::{
    NSRect, NSString, NSURL, NSURLAuthenticationChallenge, NSURLAuthenticationMethodServerTrust,
    NSURLCredential, NSURLRequest, NSURLSessionAuthChallengeDisposition as Disposition,
};
use objc2_web_kit::{
    WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationResponse,
    WKNavigationResponsePolicy, WKUIDelegate, WKWebView, WKWebViewConfiguration,
    WKWebsiteDataStore,
};

pub(super) struct LocalPage {
    pub(super) native: gpui::NativeView,
    web: Retained<WKWebView>,
    _navigation: Retained<ProtocolObject<dyn WKNavigationDelegate>>,
    _ui: Retained<ProtocolObject<dyn WKUIDelegate>>,
}

impl LocalPage {
    pub(super) fn open(
        url: &url::Url,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> Option<Self> {
        let mtm = objc2::MainThreadMarker::new()?;
        let url = NSURL::URLWithString(&NSString::from_str(url.as_str()))?;
        let ui = crate::html_artifact::restricted_ui_delegate(mtm);
        // SAFETY: WKWebView and its host are created on the main thread. The page owns
        // the web view and both delegates for the lifetime of the mounted native element.
        unsafe {
            let configuration = WKWebViewConfiguration::new(mtm);
            configuration.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            let delegate: Retained<Navigation> = objc2::msg_send![Navigation::alloc(mtm), init];
            let navigation = ProtocolObject::from_retained(delegate);
            configuration
                .preferences()
                .setJavaScriptCanOpenWindowsAutomatically(false);
            configuration.setAllowsAirPlayForMediaPlayback(false);
            configuration.setMediaTypesRequiringUserActionForPlayback(
                objc2_web_kit::WKAudiovisualMediaTypes::All,
            );
            let web = WKWebView::initWithFrame_configuration(
                WKWebView::alloc(mtm),
                NSRect::default(),
                &configuration,
            );
            web.setAllowsLinkPreview(false);
            web.setUIDelegate(Some(&ui));
            web.setNavigationDelegate(Some(&navigation));
            let view = std::ptr::NonNull::new(Retained::as_ptr(&web) as *mut _)?;
            let native = gpui::NativeView::new(view, window, cx).ok()?;
            web.loadRequest(&NSURLRequest::requestWithURL(&url))?;
            Some(Self {
                native,
                web,
                _navigation: navigation,
                _ui: ui,
            })
        }
    }
}

impl Drop for LocalPage {
    fn drop(&mut self) {
        unsafe { self.web.stopLoading() };
    }
}

fn allowed(url: Option<Retained<NSURL>>) -> bool {
    url.and_then(|url| url.absoluteString())
        .is_some_and(|raw| crate::preview::page_url(&raw.to_string()).is_some())
}

define_class!(
    // SAFETY: stateless main-thread NSObject implementing WebKit's navigation callbacks.
    #[unsafe(super(NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "T3LocalPreviewNavigation"]
    struct Navigation;

    unsafe impl NSObjectProtocol for Navigation {}

    unsafe impl WKNavigationDelegate for Navigation {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        unsafe fn webView_decidePolicyForNavigationAction_decisionHandler(
            &self,
            _web: &WKWebView,
            action: &WKNavigationAction,
            decide: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let allow = action.targetFrame().is_some()
                && !action.shouldPerformDownload()
                && allowed(action.request().URL());
            decide.call((if allow {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        unsafe fn webView_decidePolicyForNavigationResponse_decisionHandler(
            &self,
            _web: &WKWebView,
            response: &WKNavigationResponse,
            decide: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            let allow = response.canShowMIMEType() && allowed(response.response().URL());
            decide.call((if allow {
                WKNavigationResponsePolicy::Allow
            } else {
                WKNavigationResponsePolicy::Cancel
            },));
        }

        #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
        unsafe fn webView_didReceiveAuthenticationChallenge_completionHandler(
            &self,
            _web: &WKWebView,
            challenge: &NSURLAuthenticationChallenge,
            decide: &block2::DynBlock<dyn Fn(Disposition, *mut NSURLCredential)>,
        ) {
            let method = challenge.protectionSpace().authenticationMethod();
            let disposition = if &*method == NSURLAuthenticationMethodServerTrust {
                Disposition::PerformDefaultHandling
            } else {
                Disposition::CancelAuthenticationChallenge
            };
            decide.call((disposition, std::ptr::null_mut()));
        }
    }
);
