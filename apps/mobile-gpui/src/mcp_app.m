#import <UIKit/UIKit.h>
#import <WebKit/WebKit.h>

@protocol T3ScrollsInside
- (NSUInteger)scrollEdges;
@end

void T3ReportScrollEdges(WKUserContentController *controller, id<WKScriptMessageHandler> handler, NSString *page);
void T3ScrollThrough(UIView *host);

typedef NS_ENUM(int, T3AppEvent) {
    T3AppSaid,
    T3AppLoaded,
    T3AppGone,
    T3AppFailed,
};

void t3_mcp_app_event(uint64_t identifier, int kind, const char *text);

// The content controller keeps its handlers, so the handler must not keep the view.
@interface T3McpAppEar : NSObject <WKScriptMessageHandler>
@property(nonatomic) uint64_t identifier;
@property(nonatomic) NSUInteger edges;
@end

@implementation T3McpAppEar
- (void)userContentController:(WKUserContentController *)controller didReceiveScriptMessage:(WKScriptMessage *)message {
    if ([message.name isEqualToString:@"edges"]) {
        if (!message.frameInfo.mainFrame && [message.body isKindOfClass:NSNumber.class])
            self.edges = [message.body unsignedIntegerValue] & 3;
        return;
    }
    // Every frame can reach this handler, but only the page around the app may speak for it.
    if (message.frameInfo.mainFrame && [message.body isKindOfClass:NSString.class])
        t3_mcp_app_event(self.identifier, T3AppSaid, [message.body UTF8String] ?: "");
}
@end

@interface T3McpApp : UIView <T3ScrollsInside, WKNavigationDelegate>
@property(nonatomic) uint64_t identifier;
@property(nonatomic, strong) WKWebView *web;
@property(nonatomic, strong) T3McpAppEar *ear;
@property(nonatomic) BOOL painted;
@end

static NSMutableDictionary<NSNumber *, T3McpApp *> *apps(void) {
    static NSMutableDictionary *apps;
    if (!apps) apps = [NSMutableDictionary dictionary];
    return apps;
}

@implementation T3McpApp
- (instancetype)initWithPage:(NSString *)page label:(NSString *)label identifier:(uint64_t)identifier {
    self = [super init];
    self.clipsToBounds = YES;
    self.identifier = identifier;
    self.ear = [T3McpAppEar new];
    self.ear.identifier = identifier;
    WKWebViewConfiguration *configuration = [WKWebViewConfiguration new];
    configuration.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
    configuration.preferences.javaScriptCanOpenWindowsAutomatically = NO;
    [configuration.userContentController addScriptMessageHandler:self.ear name:@"t3McpApp"];
    T3ReportScrollEdges(configuration.userContentController, self.ear, @"true");
    self.web = [[WKWebView alloc] initWithFrame:CGRectZero configuration:configuration];
    self.web.navigationDelegate = self;
    self.web.allowsLinkPreview = NO;
    self.web.accessibilityLabel = label;
    self.web.opaque = NO;
    self.web.backgroundColor = UIColor.clearColor;
    self.web.scrollView.backgroundColor = UIColor.clearColor;
    self.web.scrollView.contentInsetAdjustmentBehavior = UIScrollViewContentInsetAdjustmentNever;
    self.web.scrollView.bounces = NO;
    [self addSubview:self.web];
    [self.web loadHTMLString:page baseURL:nil];
    return self;
}

- (void)dealloc {
    _web.navigationDelegate = nil;
    [_web stopLoading];
    [_web.configuration.userContentController removeAllScriptMessageHandlers];
}

- (NSUInteger)scrollEdges {
    return self.ear.edges;
}

- (void)webView:(WKWebView *)web decidePolicyForNavigationAction:(WKNavigationAction *)action
        decisionHandler:(void (^)(WKNavigationActionPolicy))decision {
    BOOL inside = action.targetFrame && !action.targetFrame.mainFrame;
    BOOL first = action.targetFrame.mainFrame && [action.request.URL.absoluteString isEqualToString:@"about:blank"];
    decision(inside || first ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
}

- (void)webView:(WKWebView *)web didFinishNavigation:(WKNavigation *)navigation {
    t3_mcp_app_event(self.identifier, T3AppLoaded, "");
}

- (void)webView:(WKWebView *)web didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    t3_mcp_app_event(self.identifier, T3AppFailed, "");
}

- (void)webView:(WKWebView *)web didFailNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    t3_mcp_app_event(self.identifier, T3AppFailed, "");
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)web {
    t3_mcp_app_event(self.identifier, T3AppGone, "");
}
@end

void t3_mcp_app(UIView *host, uint64_t identifier, const float *r, const uint8_t *page, size_t length,
                const char *label) {
    T3McpApp *app = apps()[@(identifier)];
    if (!app) {
        NSString *source = [[NSString alloc] initWithBytes:page length:length encoding:NSUTF8StringEncoding];
        if (!source) return;
        T3ScrollThrough(host);
        app = [[T3McpApp alloc] initWithPage:source label:@(label) identifier:identifier];
        [host insertSubview:app atIndex:0];
        apps()[@(identifier)] = app;
    }
    app.painted = YES;
    app.hidden = NO;
    [UIView performWithoutAnimation:^{
        app.frame = CGRectMake(r[4], r[5], r[6], r[7]);
        app.web.frame = CGRectMake(r[0] - r[4], r[1] - r[5], r[2], r[3]);
    }];
}

// An app that scrolled away keeps what it was doing, so it is only hidden.
void t3_mcp_apps_end(void) {
    for (T3McpApp *app in apps().allValues) {
        if (!app.painted) app.hidden = YES;
        app.painted = NO;
    }
}

void t3_mcp_app_tell(uint64_t identifier, const uint8_t *message, size_t length) {
    NSString *json = [[NSString alloc] initWithBytes:message length:length encoding:NSUTF8StringEncoding];
    if (!json) return;
    NSString *script = [NSString stringWithFormat:@"window.__t3McpAppReceive&&window.__t3McpAppReceive(%@);true;", json];
    [apps()[@(identifier)].web evaluateJavaScript:script completionHandler:nil];
}

void t3_mcp_app_close(uint64_t identifier) {
    [apps()[@(identifier)] removeFromSuperview];
    [apps() removeObjectForKey:@(identifier)];
}
