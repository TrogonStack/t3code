#import "native.h"
#import <Network/Network.h>
#import <objc/message.h>
#import <objc/runtime.h>

// WebKit resolves loopback itself, before any proxy. Pages load under this name instead, which is
// as long as `localhost` so the tunnel can swap the two in place.
static NSString *const standIn = @"t3lo.test";

@interface T3StreamWeb : WKWebView
@property(nonatomic) BOOL typing;
@end
@implementation T3StreamWeb
@end

@implementation T3Fill
- (void)layoutSubviews {
    [super layoutSubviews];
    for (UIView *child in self.subviews) child.frame = self.bounds;
}
@end

// A page that asks for the keyboard after the finger has lifted is refused by WebKit.
static void letPagesOpenTheKeyboard(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        Class content = NSClassFromString(@"WKContentView");
        SEL name = NSSelectorFromString(
            @"_elementDidFocus:userIsInteracting:blurPreviousNode:activityStateChanges:userObject:");
        Method method = content ? class_getInstanceMethod(content, name) : NULL;
        if (!method) return;
        typedef void (*Focus)(id, SEL, void *, BOOL, BOOL, uintptr_t, id);
        Focus original = (Focus)method_getImplementation(method);
        method_setImplementation(method, imp_implementationWithBlock(
            ^(UIView *view, void *node, BOOL touched, BOOL blur, uintptr_t changes, id object) {
                UIView *web = view;
                while (web && ![web isKindOfClass:T3StreamWeb.class]) web = web.superview;
                original(view, name, node, touched || ((T3StreamWeb *)web).typing, blur, changes, object);
            }));
    });
}

static BOOL isLoopback(NSString *host) {
    host = host.lowercaseString;
    return [host isEqualToString:@"localhost"] || [host hasSuffix:@".localhost"] ||
        [host hasPrefix:@"127."] || [host isEqualToString:@"::1"] || [host isEqualToString:@"[::1]"];
}

static NSURL *withHost(NSURL *url, NSString *host) {
    NSURLComponents *parts = [NSURLComponents componentsWithURL:url resolvingAgainstBaseURL:YES];
    parts.host = host;
    return parts.URL ?: url;
}

static NSURL *carried(NSURL *url) {
    return isLoopback(url.host) ? withHost(url, standIn) : url;
}

static NSURL *shown(NSURL *url) {
    return [url.host.lowercaseString isEqualToString:standIn] ? withHost(url, @"localhost") : url;
}

static NSArray<NSString *> *watched(void) {
    return @[ @"URL", @"title", @"loading", @"canGoBack", @"themeColor",
              @"underPageBackgroundColor", @"scrollView.contentOffset" ];
}

@interface T3PreviewPage () <WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler>
@end

@implementation T3PreviewPage {
    T3StreamWeb *_web;
    WKWebView *_pdf;
    UIView *_pdfCover;
    NSString *_pdfAddress;
    T3Json *_pdfWords, *_pdfTheme;
    NSNumber *_run;
    NSNumber *_port;
    NSURL *_wanted, *_failed;
    CGFloat _last, _scrolled, _told;
}

static NSMutableDictionary<NSNumber *, T3PreviewPage *> *pages(void) {
    static NSMutableDictionary *pages;
    if (!pages) pages = [NSMutableDictionary dictionary];
    return pages;
}

+ (instancetype)find:(uint64_t)identifier {
    return pages()[@(identifier)];
}

+ (instancetype)make:(uint64_t)identifier {
    T3PreviewPage *page = [self find:identifier];
    if (page) return page;
    page = [self new];
    page->_identifier = identifier;
    page->_view = [T3Fill new];
    page->_view.clipsToBounds = YES;
    pages()[@(identifier)] = page;
    return page;
}

- (void)tell:(NSString *)type with:(NSDictionary *)more {
    NSMutableDictionary *event = [@{@"type": type, @"run": _run ?: @0} mutableCopy];
    [event addEntriesFromDictionary:more ?: @{}];
    T3Tell(_identifier, event);
}

- (void)load:(T3Json *)command {
    NSString *html = T3Text(command[@"html"]);
    if (!html && _web && _local && [command[@"port"] isEqual:_port]) {
        _run = command[@"run"];
        [self open:T3Text(command[@"url"])];
        return;
    }
    [self stop];
    _run = command[@"run"];
    _local = html == nil;
    WKWebViewConfiguration *configuration = [WKWebViewConfiguration new];
    configuration.allowsInlineMediaPlayback = YES;
    configuration.allowsPictureInPictureMediaPlayback = YES;
    if (html) {
        configuration.mediaTypesRequiringUserActionForPlayback = WKAudiovisualMediaTypeNone;
        [configuration setValue:@YES forKey:@"allowUniversalAccessFromFileURLs"];
        WKUserContentController *scripts = configuration.userContentController;
        [scripts addScriptMessageHandler:self name:@"ReactNativeWebView"];
        [scripts addUserScript:[[WKUserScript alloc]
              initWithSource:@"window.ReactNativeWebView={postMessage:function(data){window.webkit."
                              "messageHandlers.ReactNativeWebView.postMessage(String(data));}};"
               injectionTime:WKUserScriptInjectionTimeAtDocumentStart
            forMainFrameOnly:YES]];
    } else if (@available(iOS 17.0, *)) {
        configuration.websiteDataStore = [self store:command];
    }
    _web = [[T3StreamWeb alloc] initWithFrame:_view.bounds configuration:configuration];
    _web.navigationDelegate = self;
    _web.UIDelegate = self;
    _web.opaque = NO;
    _web.backgroundColor = UIColor.clearColor;
    UIScrollView *scroll = _web.scrollView;
    scroll.backgroundColor = UIColor.clearColor;
    scroll.contentInsetAdjustmentBehavior = UIScrollViewContentInsetAdjustmentNever;
    [_view insertSubview:_web atIndex:0];
    if (html) {
        _web.typing = T3Yes(command[@"typing"]);
        if (_web.typing) letPagesOpenTheKeyboard();
        scroll.scrollEnabled = NO;
        scroll.bounces = NO;
        [_web loadHTMLString:html baseURL:[NSURL URLWithString:@"file:///"]];
        return;
    }
    _port = command[@"port"];
    _web.allowsBackForwardNavigationGestures = YES;
    if (@available(iOS 16.4, *)) _web.inspectable = YES;
    [self inset];
    scroll.contentOffset = CGPointMake(0, -_top);
    _last = -_top;
    for (NSString *key in watched()) [_web addObserver:self forKeyPath:key options:0 context:NULL];
    [self open:T3Text(command[@"url"])];
}

// Kept for the life of the app and never on disk, so cookies survive closing a page.
- (WKWebsiteDataStore *)store:(T3Json *)command API_AVAILABLE(ios(17.0)) {
    static NSMutableDictionary<NSString *, WKWebsiteDataStore *> *stores;
    if (!stores) stores = [NSMutableDictionary dictionary];
    NSString *key = T3Text(command[@"key"]) ?: @"";
    WKWebsiteDataStore *store = stores[key] ?: [WKWebsiteDataStore nonPersistentDataStore];
    stores[key] = store;
    NSString *port = [NSString stringWithFormat:@"%d", [command[@"port"] intValue]];
    nw_proxy_config_t proxy =
        nw_proxy_config_create_socksv5(nw_endpoint_create_host("127.0.0.1", port.UTF8String));
    nw_proxy_config_add_match_domain(proxy, standIn.UTF8String);
    nw_proxy_config_set_failover_allowed(proxy, false);
    store.proxyConfigurations = @[ proxy ];
    return store;
}

- (void)open:(NSString *)address {
    NSURL *url = [NSURL URLWithString:address ?: @""];
    if (!url) return;
    _failed = nil;
    _wanted = carried(url);
    [_web loadRequest:[NSURLRequest requestWithURL:_wanted]];
}

- (void)run:(NSString *)script {
    [_web evaluateJavaScript:script completionHandler:nil];
}

- (void)go:(NSString *)way {
    if ([way isEqualToString:@"back"]) {
        [_web goBack];
    } else if (_failed || !_web.URL) {
        NSURL *again = _failed ?: _wanted;
        _failed = nil;
        if (again) [_web loadRequest:[NSURLRequest requestWithURL:again]];
    } else {
        [_web reload];
    }
}

- (void)setTop:(CGFloat)top {
    if (_top == top) return;
    BOOL atTop = _web.scrollView.contentOffset.y <= -_top + 1;
    _top = top;
    if (!_local) return;
    [self inset];
    if (atTop) _web.scrollView.contentOffset = CGPointMake(0, -top);
}

- (void)setBottom:(CGFloat)bottom {
    if (_bottom == bottom) return;
    _bottom = bottom;
    if (_local) [self inset];
}

- (void)inset {
    _web.scrollView.contentInset = UIEdgeInsetsMake(_top, 0, 0, 0);
    _web.scrollView.verticalScrollIndicatorInsets = UIEdgeInsetsMake(_top, 0, _bottom, 0);
}

- (void)observeValueForKeyPath:(NSString *)key
                      ofObject:(id)object
                        change:(NSDictionary *)change
                       context:(void *)context {
    if ([key hasPrefix:@"scrollView"]) return [self followScroll];
    if ([key hasSuffix:@"Color"]) {
        UIColor *color = _web.themeColor ?: _web.underPageBackgroundColor;
        [_controller tinted:CGColorGetAlpha(color.CGColor) > 0 ? color : nil];
        return;
    }
    NSURL *url = _web.URL;
    [self tell:@"page" with:@{
        @"url": url ? shown(url).absoluteString : @"",
        @"loading": @(_web.loading),
        @"back": @(_web.canGoBack),
    }];
}

- (void)followScroll {
    UIScrollView *scroll = _web.scrollView;
    CGFloat top = -scroll.contentInset.top;
    CGFloat end = MAX(top, scroll.contentSize.height - scroll.bounds.size.height);
    CGFloat offset = MIN(MAX(scroll.contentOffset.y, top), end);
    CGFloat moved = offset - _last;
    _last = offset;
    if (offset <= top + 1) {
        _scrolled = 0;
    } else if (scroll.tracking || scroll.dragging || scroll.decelerating) {
        _scrolled = MAX(0, _scrolled + moved);
    } else {
        return;
    }
    if (fabs(_scrolled - _told) < 24 && !(_scrolled == 0 && _told != 0)) return;
    [_controller scrolled:_scrolled > 0 && _scrolled > _told];
    _told = _scrolled;
}

- (void)userContentController:(WKUserContentController *)scripts
      didReceiveScriptMessage:(WKScriptMessage *)message {
    NSString *body = T3Text(message.body);
    if (!body) return;
    id value = [NSJSONSerialization JSONObjectWithData:[body dataUsingEncoding:NSUTF8StringEncoding]
                                               options:0
                                                 error:nil];
    T3Json *data = T3Object(value);
    if (!data) return;
    if ([data[@"type"] isEqual:@"scroll"]) {
        [_controller scrolled:[data[@"direction"] isEqual:@"down"]];
        return;
    }
    [self tell:@"message" with:@{@"data": data}];
}

- (void)webView:(WKWebView *)web
    decidePolicyForNavigationAction:(WKNavigationAction *)action
                    decisionHandler:(void (^)(WKNavigationActionPolicy))decide {
    NSURL *url = action.request.URL;
    if (web == _pdf) return decide(WKNavigationActionPolicyAllow);
    if (!_local) {
        BOOL own = [url.scheme isEqualToString:@"about"] || url.isFileURL;
        return decide(own ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
    }
    BOOL main = !action.targetFrame || action.targetFrame.mainFrame;
    if (!main || !isLoopback(url.host)) return decide(WKNavigationActionPolicyAllow);
    decide(WKNavigationActionPolicyCancel);
    NSMutableURLRequest *request = [action.request mutableCopy];
    request.URL = _wanted = carried(url);
    [web loadRequest:request];
}

- (WKWebView *)webView:(WKWebView *)web
    createWebViewWithConfiguration:(WKWebViewConfiguration *)configuration
               forNavigationAction:(WKNavigationAction *)action
                    windowFeatures:(WKWindowFeatures *)features {
    if (_local) [web loadRequest:action.request];
    return nil;
}

- (void)webView:(WKWebView *)web
    decidePolicyForNavigationResponse:(WKNavigationResponse *)answer
                      decisionHandler:(void (^)(WKNavigationResponsePolicy))decide {
    NSInteger status = [answer.response isKindOfClass:NSHTTPURLResponse.class]
        ? ((NSHTTPURLResponse *)answer.response).statusCode : 200;
    if (web != _pdf || status < 400) return decide(WKNavigationResponsePolicyAllow);
    decide(WKNavigationResponsePolicyCancel);
    NSString *text = [T3Text(_pdfWords[@"status"]) ?: @""
        stringByReplacingOccurrencesOfString:@"{statusCode}"
                                  withString:[NSString stringWithFormat:@"%ld", (long)status]];
    [self coverPdf:text];
}

- (void)webView:(WKWebView *)web didCommitNavigation:(WKNavigation *)navigation {
    if (web == _web) _failed = nil;
}

- (void)webView:(WKWebView *)web didFinishNavigation:(WKNavigation *)navigation {
    if (web != _pdf) return;
    [_pdfCover removeFromSuperview];
    _pdfCover = nil;
}

- (void)webView:(WKWebView *)web
    didFailProvisionalNavigation:(WKNavigation *)navigation
                       withError:(NSError *)error {
    [self webView:web failed:error];
}

- (void)webView:(WKWebView *)web
    didFailNavigation:(WKNavigation *)navigation
            withError:(NSError *)error {
    [self webView:web failed:error];
}

- (void)webView:(WKWebView *)web failed:(NSError *)error {
    BOOL replaced = [error.domain isEqualToString:NSURLErrorDomain] && error.code == NSURLErrorCancelled;
    // WebKit's own code for a load that this delegate stopped.
    BOOL refused = [error.domain isEqualToString:@"WebKitErrorDomain"] && error.code == 102;
    if (replaced || refused) return;
    if (web == _pdf) return [self coverPdf:error.localizedDescription ?: T3Text(_pdfWords[@"failed"])];
    NSURL *url = [NSURL URLWithString:T3Text(error.userInfo[NSURLErrorFailingURLStringErrorKey]) ?: @""];
    _failed = url ? carried(url) : _wanted;
    [self tell:@"failed" with:@{
        @"url": _failed ? shown(_failed).absoluteString : @"",
        @"debug": [NSString stringWithFormat:@"%@ %ld, port %@", error.domain, (long)error.code, _port],
    }];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)web {
    if (web == _pdf) return [self coverPdf:T3Text(_pdfWords[@"failed"])];
    if (_local) [web reload];
    else [self tell:@"crashed" with:nil];
}

- (void)showPdf:(NSString *)address words:(T3Json *)words theme:(T3Json *)theme {
    _pdfWords = words;
    _pdfTheme = theme;
    if (address == _pdfAddress || [address isEqualToString:_pdfAddress]) return;
    [self dropPdf];
    NSURL *url = [NSURL URLWithString:address ?: @""];
    if (!url) return;
    _pdfAddress = address;
    _pdf = [[WKWebView alloc] initWithFrame:_view.bounds];
    _pdf.navigationDelegate = self;
    _pdf.backgroundColor = T3Color(theme, @"card");
    [_view addSubview:_pdf];
    [self coverPdf:nil];
    [_pdf loadRequest:[NSURLRequest requestWithURL:url]];
}

- (void)coverPdf:(NSString *)failure {
    [_pdfCover removeFromSuperview];
    _pdfCover = [T3Fill new];
    _pdfCover.backgroundColor = T3Color(_pdfTheme, @"card");
    UIStackView *rows = [UIStackView new];
    rows.axis = UILayoutConstraintAxisVertical;
    rows.alignment = UIStackViewAlignmentCenter;
    rows.spacing = 7;
    UIView *middle = [UIView new];
    [middle addSubview:rows];
    [_pdfCover addSubview:middle];
    rows.translatesAutoresizingMaskIntoConstraints = NO;
    [NSLayoutConstraint activateConstraints:@[
        [rows.centerYAnchor constraintEqualToAnchor:middle.centerYAnchor],
        [rows.leadingAnchor constraintEqualToAnchor:middle.leadingAnchor constant:21],
        [rows.trailingAnchor constraintEqualToAnchor:middle.trailingAnchor constant:-21],
    ]];
    if (failure) {
        [rows addArrangedSubview:T3Label(_pdfTheme, T3Text(_pdfWords[@"title"]), 16, UIFontWeightBold, @"text")];
        [rows addArrangedSubview:T3Label(_pdfTheme, failure, 14, UIFontWeightRegular, @"muted")];
    } else {
        UIActivityIndicatorView *spinner = [UIActivityIndicatorView new];
        spinner.color = T3Color(_pdfTheme, @"text");
        [spinner startAnimating];
        [rows addArrangedSubview:spinner];
        [rows addArrangedSubview:T3Label(_pdfTheme, T3Text(_pdfWords[@"loading"]), 14, UIFontWeightRegular, @"muted")];
    }
    [_view addSubview:_pdfCover];
}

- (void)dropPdf {
    [_pdf stopLoading];
    _pdf.navigationDelegate = nil;
    [_pdf removeFromSuperview];
    [_pdfCover removeFromSuperview];
    _pdf = nil;
    _pdfCover = nil;
    _pdfAddress = nil;
}

// Without a page to run in, the stream's sockets close at once.
- (void)stop {
    [self dropPdf];
    if (_web && _local) {
        for (NSString *key in watched()) [_web removeObserver:self forKeyPath:key];
    }
    [_web stopLoading];
    [_web.configuration.userContentController removeAllScriptMessageHandlers];
    _web.navigationDelegate = nil;
    _web.UIDelegate = nil;
    [_web removeFromSuperview];
    _web = nil;
    _port = nil;
    _wanted = _failed = nil;
    _scrolled = _told = 0;
    [_controller scrolled:NO];
    [_controller tinted:nil];
}

- (void)forget {
    [self stop];
    [pages() removeObjectForKey:@(_identifier)];
}

@end
