#import <UIKit/UIKit.h>
#import <objc/runtime.h>
#import <WebKit/WebKit.h>

// A web view in the feed that tells whether it still scrolls up (1) or down (2) by itself.
@protocol T3ScrollsInside
- (NSUInteger)scrollEdges;
@end

// The viewport is a fixed iframe. Its scrolling dimensions are invisible
// to the outer UIScrollView. Keep the edge channel out of the page world.
void T3ReportScrollEdges(WKUserContentController *controller, id<WKScriptMessageHandler> handler, NSString *page) {
    WKContentWorld *world = [WKContentWorld worldWithName:@"T3ArtifactScroll"];
    NSString *script = [NSString stringWithFormat:
        @"(()=>{if(window===top||parent!==top||!(%@))return;"
         "let last;function report(){const y=window.scrollY;"
         "const max=Math.max(document.documentElement.scrollHeight,document.body?.scrollHeight||0)-innerHeight;"
         "const edges=(y>1?1:0)|(max-y>1?2:0);"
         "if(edges!==last){last=edges;window.webkit.messageHandlers.edges.postMessage(edges)}}"
         "addEventListener('scroll',report,{passive:true});addEventListener('resize',report);"
         "const observer=new ResizeObserver(report);observer.observe(document.documentElement);"
         "if(document.body)observer.observe(document.body);report()})()", page];
    [controller addScriptMessageHandler:handler contentWorld:world name:@"edges"];
    [controller addUserScript:[[WKUserScript alloc] initWithSource:script
        injectionTime:WKUserScriptInjectionTimeAtDocumentEnd forMainFrameOnly:NO inContentWorld:world]];
}

@interface T3Document : UIViewController <WKNavigationDelegate>
@end

@implementation T3Document
- (void)close {
    [self.navigationController dismissViewControllerAnimated:YES completion:nil];
}
- (void)background:(NSNotification *)note {
    [self.navigationController dismissViewControllerAnimated:NO completion:nil];
}
- (void)webView:(WKWebView *)view decidePolicyForNavigationAction:(WKNavigationAction *)action
        decisionHandler:(void (^)(WKNavigationActionPolicy))decision {
    BOOL first = action.navigationType == WKNavigationTypeOther &&
        action.targetFrame.isMainFrame && [action.request.URL.absoluteString isEqualToString:@"about:blank"];
    decision(first ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
}
@end

bool t3_document_open(UIView *host, const uint8_t *name, size_t nameLen, const uint8_t *bytes, size_t length) {
    UIViewController *root = host.window.rootViewController;
    if (!root.view.window || root.presentedViewController) return false;
    NSString *html = [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding];
    if (!html) return false;
    T3Document *sheet = [T3Document new];
    sheet.title = [[NSString alloc] initWithBytes:name length:nameLen encoding:NSUTF8StringEncoding];
    sheet.navigationItem.leftBarButtonItem = [[UIBarButtonItem alloc]
        initWithBarButtonSystemItem:UIBarButtonSystemItemDone target:sheet action:@selector(close)];
    WKWebViewConfiguration *config = [WKWebViewConfiguration new];
    config.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
    config.defaultWebpagePreferences.allowsContentJavaScript = NO;
    WKWebView *web = [[WKWebView alloc] initWithFrame:CGRectZero configuration:config];
    web.navigationDelegate = sheet;
    sheet.view = web;
    [NSNotificationCenter.defaultCenter addObserver:sheet selector:@selector(background:)
        name:UIApplicationDidEnterBackgroundNotification object:nil];
    [root presentViewController:[[UINavigationController alloc] initWithRootViewController:sheet]
                       animated:YES completion:nil];
    [web loadHTMLString:html baseURL:nil];
    return true;
}

typedef void (*T3QuoteResult)(void *, size_t, size_t);

@interface T3ArtifactSheet : T3Document <WKUIDelegate, WKScriptMessageHandler, UITextViewDelegate>
@property(nonatomic, copy) NSString *retrySource;
@property(nonatomic) NSUInteger scrollEdges;
@property(nonatomic, copy) NSString *quoteLabel;
@property(nonatomic) T3QuoteResult quoted;
@property(nonatomic) void *quoteContext;
@end

@implementation T3ArtifactSheet
- (void)quote:(NSRange)range {
    T3QuoteResult quoted = self.quoted;
    self.quoted = NULL;
    if (quoted) quoted(self.quoteContext, range.location, range.length);
}
- (void)dealloc {
    if (_quoted) _quoted(_quoteContext, NSNotFound, 0);
}
- (UIMenu *)textView:(UITextView *)text editMenuForTextInRange:(NSRange)range
    suggestedActions:(NSArray<UIMenuElement *> *)actions API_AVAILABLE(ios(16.0)) {
    if (!self.quoted || !range.length) return nil;
    __weak T3ArtifactSheet *sheet = self;
    UIAction *quote = [UIAction actionWithTitle:self.quoteLabel image:nil identifier:nil
        handler:^(UIAction *action) {
            [sheet dismissViewControllerAnimated:YES completion:^{ [sheet quote:range]; }];
        }];
    return [UIMenu menuWithChildren:[@[quote] arrayByAddingObjectsFromArray:actions]];
}
- (void)userContentController:(WKUserContentController *)controller didReceiveScriptMessage:(WKScriptMessage *)message {
    if (!message.frameInfo.mainFrame && [message.body isKindOfClass:NSNumber.class]) {
        self.scrollEdges = [message.body unsignedIntegerValue] & 3;
    }
}
- (WKWebView *)browserForSource:(NSString *)source embedded:(BOOL)embedded {
    WKWebViewConfiguration *config = [WKWebViewConfiguration new];
    config.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
    config.dataDetectorTypes = WKDataDetectorTypeNone;
    config.preferences.javaScriptCanOpenWindowsAutomatically = NO;
    if (embedded) {
        T3ReportScrollEdges(config.userContentController, self, @"location.href==='about:srcdoc'");
    }
    WKWebView *browser = [[WKWebView alloc] initWithFrame:CGRectZero configuration:config];
    browser.navigationDelegate = self;
    browser.UIDelegate = self;
    browser.allowsLinkPreview = NO;
    self.retrySource = source;
    [browser loadHTMLString:source baseURL:nil];
    return browser;
}
- (void)webViewWebContentProcessDidTerminate:(WKWebView *)web {
    self.scrollEdges = 0;
    if (!self.retrySource) return;
    [web loadHTMLString:self.retrySource baseURL:nil];
    self.retrySource = nil;
}
- (void)webView:(WKWebView *)web decidePolicyForNavigationAction:(WKNavigationAction *)action
        decisionHandler:(void (^)(WKNavigationActionPolicy))decision {
    NSString *url = action.request.URL.absoluteString;
    BOOL internal = action.navigationType == WKNavigationTypeOther && action.targetFrame &&
        ([url isEqualToString:@"about:blank"] ||
         (!action.targetFrame.mainFrame && [url isEqualToString:@"about:srcdoc"]));
    decision(internal ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
}
- (void)webView:(WKWebView *)web requestMediaCapturePermissionForOrigin:(WKSecurityOrigin *)origin
        initiatedByFrame:(WKFrameInfo *)frame type:(WKMediaCaptureType)type
        decisionHandler:(void (^)(WKPermissionDecision))decision API_AVAILABLE(ios(15.0)) {
    decision(WKPermissionDecisionDeny);
}
- (void)viewDidDisappear:(BOOL)animated {
    [super viewDidDisappear:animated];
    if ([self.view isKindOfClass:WKWebView.class]) {
        [(WKWebView *)self.view stopLoading];
        self.view = nil;
    }
}
@end

bool t3_artifact(UIView *host, const uint8_t *title, size_t titleLen,
                 const uint8_t *body, size_t length, bool web,
                 const char *quoteLabel, void *quoteContext, T3QuoteResult quoted) {
    UIViewController *root = host.window.rootViewController;
    if (!root.view.window || root.presentedViewController) return false;
    NSString *source = [[NSString alloc] initWithBytes:body length:length encoding:NSUTF8StringEncoding];
    if (!source) return false;
    T3ArtifactSheet *sheet = [T3ArtifactSheet new];
    sheet.title = [[NSString alloc] initWithBytes:title length:titleLen encoding:NSUTF8StringEncoding];
    sheet.navigationItem.leftBarButtonItem = [[UIBarButtonItem alloc]
        initWithBarButtonSystemItem:UIBarButtonSystemItemDone target:sheet action:@selector(close)];
    if (web) {
        sheet.view = [sheet browserForSource:source embedded:NO];
    } else {
        UITextView *text = [UITextView new];
        text.editable = NO;
        text.selectable = YES;
        text.adjustsFontForContentSizeCategory = YES;
        text.font = [UIFont preferredFontForTextStyle:UIFontTextStyleBody];
        text.textContainerInset = UIEdgeInsetsMake(16, 16, 16, 16);
        text.text = source;
        text.delegate = sheet;
        sheet.view = text;
        if (quoteLabel) {
            sheet.quoteLabel = [NSString stringWithUTF8String:quoteLabel];
            sheet.quoteContext = quoteContext;
            sheet.quoted = quoted;
        }
    }
    [NSNotificationCenter.defaultCenter addObserver:sheet selector:@selector(background:)
        name:UIApplicationDidEnterBackgroundNotification object:nil];
    [root presentViewController:[[UINavigationController alloc] initWithRootViewController:sheet]
                       animated:YES completion:nil];
    return true;
}

// The wrapper clips at scroll boundaries while WebKit keeps its original viewport.
@interface T3ArtifactClip : UIView <T3ScrollsInside>
@property(nonatomic, strong) WKWebView *browser;
@property(nonatomic, strong) T3ArtifactSheet *policy;
@property(nonatomic) BOOL painted;
@end
@implementation T3ArtifactClip
- (NSUInteger)scrollEdges { return self.policy.scrollEdges; }
@end

@interface T3ArtifactViews : NSObject <UIGestureRecognizerDelegate>
@property(nonatomic, strong) NSMutableDictionary<NSNumber *, T3ArtifactClip *> *clips;
@property(nonatomic, weak) UIView<T3ScrollsInside> *drag;
@end

@protocol T3ArtifactScrollHost
- (void)handleScroll:(UIPanGestureRecognizer *)pan;
@end

@implementation T3ArtifactViews
- (BOOL)gestureRecognizer:(UIGestureRecognizer *)gesture shouldReceiveTouch:(UITouch *)touch {
    for (UIView *v = touch.view; v; v = v.superview) {
        if ([v conformsToProtocol:@protocol(T3ScrollsInside)]) {
            self.drag = (UIView<T3ScrollsInside> *)v;
            return YES;
        }
    }
    return NO;
}
- (BOOL)gestureRecognizerShouldBegin:(UIPanGestureRecognizer *)pan {
    CGPoint velocity = [pan velocityInView:pan.view];
    return fabs(velocity.y) >= fabs(velocity.x);
}
- (BOOL)gestureRecognizer:(UIGestureRecognizer *)gesture
        shouldRecognizeSimultaneouslyWithGestureRecognizer:(UIGestureRecognizer *)other {
    return self.drag && [other.view isDescendantOfView:self.drag];
}
- (void)scroll:(UIPanGestureRecognizer *)pan {
    CGFloat dy = [pan translationInView:pan.view].y;
    // GPUI resets translation after each dispatched step. Discard movement
    // consumed by WebKit so reaching an edge cannot jump the transcript.
    BOOL consumed = (self.drag.scrollEdges & (dy > 0 ? 1 : 2)) != 0;
    [pan setTranslation:CGPointMake(0, consumed ? 0 : dy) inView:pan.view];
    if (!consumed || pan.state != UIGestureRecognizerStateChanged) {
        [(id<T3ArtifactScrollHost>)pan.view handleScroll:pan];
    }
}
@end

static char artifactViewsKey;

static T3ArtifactViews *artifactViews(UIView *host) {
    T3ArtifactViews *views = objc_getAssociatedObject(host, &artifactViewsKey);
    if (!views) {
        views = [T3ArtifactViews new];
        views.clips = [NSMutableDictionary dictionary];
        objc_setAssociatedObject(host, &artifactViewsKey, views, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        // GPUI's MetalView owns this scroll action. Attach to the host so a
        // drag survives the originating card scrolling out of the virtual list.
        if ([host respondsToSelector:@selector(handleScroll:)]) {
            UIPanGestureRecognizer *pan = [[UIPanGestureRecognizer alloc] initWithTarget:views action:@selector(scroll:)];
            pan.maximumNumberOfTouches = 1;
            pan.cancelsTouchesInView = NO;
            pan.delegate = views;
            [host addGestureRecognizer:pan];
        }
    }
    return views;
}

void T3ScrollThrough(UIView *host) {
    artifactViews(host);
}

void t3_inline_artifact(UIView *host, uint64_t identifier, const float *r,
                        const uint8_t *body, size_t length) {
    T3ArtifactViews *views = artifactViews(host);
    T3ArtifactClip *clip = views.clips[@(identifier)];
    if (!clip) {
        NSString *source = [[NSString alloc] initWithBytes:body length:length encoding:NSUTF8StringEncoding];
        if (!source) return;
        clip = [T3ArtifactClip new];
        clip.clipsToBounds = YES;
        clip.policy = [T3ArtifactSheet new];
        clip.browser = [clip.policy browserForSource:source embedded:YES];
        clip.browser.opaque = NO;
        clip.browser.backgroundColor = UIColor.clearColor;
        clip.browser.scrollView.backgroundColor = UIColor.clearColor;
        clip.browser.scrollView.contentInsetAdjustmentBehavior = UIScrollViewContentInsetAdjustmentNever;
        clip.browser.scrollView.bounces = NO;
        clip.browser.scrollView.showsVerticalScrollIndicator = NO;
        clip.browser.scrollView.showsHorizontalScrollIndicator = NO;
        [clip addSubview:clip.browser];
        [host insertSubview:clip atIndex:0];
        views.clips[@(identifier)] = clip;
    }
    clip.painted = YES;
    [UIView performWithoutAnimation:^{
        clip.frame = CGRectMake(r[4], r[5], r[6], r[7]);
        clip.browser.frame = CGRectMake(r[0] - r[4], r[1] - r[5], r[2], r[3]);
    }];
}

void t3_inline_artifact_end(UIView *host) {
    T3ArtifactViews *views = objc_getAssociatedObject(host, &artifactViewsKey);
    for (NSNumber *key in views.clips.allKeys) {
        T3ArtifactClip *clip = views.clips[key];
        if (!clip.painted) {
            [clip.browser stopLoading];
            [clip removeFromSuperview];
            [views.clips removeObjectForKey:key];
        }
        clip.painted = NO;
    }
}
