#import <UIKit/UIKit.h>
#import <objc/runtime.h>
#import <WebKit/WebKit.h>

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

#import <PDFKit/PDFKit.h>

// Only the loader knows the signed URL. Pages and response headers see a
// per-view scheme, with no application cookie jar or native message bridge.
@interface T3WorkspaceLoader : NSObject <WKURLSchemeHandler, NSURLSessionTaskDelegate>
@property(nonatomic, strong) NSURL *base;
@property(nonatomic, strong) NSURLSession *session;
@property(nonatomic, strong) NSMapTable *jobs;
@end

@implementation T3WorkspaceLoader
- (instancetype)init {
    if ((self = [super init])) {
        _jobs = [NSMapTable strongToStrongObjectsMapTable];
        NSURLSessionConfiguration *config = NSURLSessionConfiguration.ephemeralSessionConfiguration;
        config.HTTPCookieStorage = nil;
        config.URLCredentialStorage = nil;
        config.URLCache = nil;
        config.timeoutIntervalForRequest = 30;
        _session = [NSURLSession sessionWithConfiguration:config delegate:self delegateQueue:nil];
    }
    return self;
}

- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
        willPerformHTTPRedirection:(NSHTTPURLResponse *)response newRequest:(NSURLRequest *)request
        completionHandler:(void (^)(NSURLRequest *))completion {
    completion(nil);
}

- (NSURL *)resolve:(NSURL *)local {
    if (![local.scheme isEqualToString:@"t3-document"] || ![local.host isEqualToString:@"workspace"]
        || local.user || local.password || local.port || local.path.length < 2) return nil;
    NSURL *file = self.base;
    for (NSString *part in [local.path substringFromIndex:1].pathComponents) {
        if (!part.length || [part hasPrefix:@"."] || [part containsString:@"\\"] || [part containsString:@"/"]) return nil;
        file = [file URLByAppendingPathComponent:part isDirectory:NO];
    }
    return file;
}

- (NSURLSessionDownloadTask *)download:(NSURL *)url completion:(void (^)(NSData *, NSString *))completion {
    NSURLSessionDownloadTask *job = [self.session downloadTaskWithURL:url completionHandler:^(NSURL *tmp, NSURLResponse *response, NSError *error) {
        NSData *data = nil;
        NSNumber *size = nil;
        if (!error && [(NSHTTPURLResponse *)response statusCode] == 200 &&
            [tmp getResourceValue:&size forKey:NSURLFileSizeKey error:nil] && size.unsignedLongLongValue <= 100*1024*1024) {
            data = [NSData dataWithContentsOfURL:tmp options:NSDataReadingMappedIfSafe error:nil];
        }
        dispatch_async(dispatch_get_main_queue(), ^{ completion(data, response.MIMEType); });
    }];
    [job resume];
    return job;
}

- (void)webView:(WKWebView *)web startURLSchemeTask:(id<WKURLSchemeTask>)task {
    NSURL *local = task.request.URL;
    NSURL *url = [self resolve:local];
    NSError *error = [NSError errorWithDomain:NSURLErrorDomain code:NSURLErrorCannotLoadFromNetwork userInfo:nil];
    if (!url || ![task.request.HTTPMethod isEqualToString:@"GET"] || self.jobs.count >= 64) {
        [task didFailWithError:error];
        return;
    }
    NSURLSessionDownloadTask *job = [self download:url completion:^(NSData *data, NSString *mime) {
        if (![self.jobs objectForKey:task]) return;
        if (!data || !mime) {
            [self.jobs removeObjectForKey:task];
            [task didFailWithError:error];
            return;
        }
        NSDictionary *headers = @{
            @"Content-Type": mime, @"Content-Length": @(data.length).stringValue,
            @"Referrer-Policy": @"no-referrer", @"Cache-Control": @"no-store",
            @"Access-Control-Allow-Origin": @"*",
            @"Content-Security-Policy": @"sandbox allow-scripts; default-src 'none'; script-src t3-document: 'unsafe-inline'; style-src t3-document: 'unsafe-inline'; img-src t3-document: data: blob:; font-src t3-document: data:; media-src t3-document: data: blob:; form-action 'none'; base-uri 'none'"
        };
        [task didReceiveResponse:[[NSHTTPURLResponse alloc] initWithURL:local statusCode:200 HTTPVersion:@"HTTP/1.1" headerFields:headers]];
        if ([self.jobs objectForKey:task]) [task didReceiveData:data];
        if ([self.jobs objectForKey:task]) {
            [self.jobs removeObjectForKey:task];
            [task didFinish];
        }
    }];
    [self.jobs setObject:job forKey:task];
}

- (void)webView:(WKWebView *)web stopURLSchemeTask:(id<WKURLSchemeTask>)task {
    [[self.jobs objectForKey:task] cancel];
    [self.jobs removeObjectForKey:task];
}
@end

@interface T3WorkspaceDocument : T3Document
@property(nonatomic, strong) T3WorkspaceLoader *loader;
@property(nonatomic, copy) NSString *failure;
@property(nonatomic, strong) UIActivityIndicatorView *spinner;
@property(nonatomic, strong) NSURLSessionTask *pdfJob;
@end

@implementation T3WorkspaceDocument
- (void)dealloc {
    [self.loader.jobs removeAllObjects];
    [self.loader.session invalidateAndCancel];
}

- (void)viewWillAppear:(BOOL)animated {
    [super viewWillAppear:animated];
    [self.pdfJob cancel];
    self.pdfJob = nil;
}

- (void)readPDF:(NSURL *)url page:(NSInteger)page {
    UIViewController *reader = [UIViewController new];
    reader.title = url.lastPathComponent;
    reader.view.backgroundColor = UIColor.systemBackgroundColor;
    UIActivityIndicatorView *spinner = [[UIActivityIndicatorView alloc] initWithActivityIndicatorStyle:UIActivityIndicatorViewStyleMedium];
    spinner.center = reader.view.center;
    spinner.autoresizingMask = UIViewAutoresizingFlexibleLeftMargin | UIViewAutoresizingFlexibleRightMargin |
                               UIViewAutoresizingFlexibleTopMargin | UIViewAutoresizingFlexibleBottomMargin;
    [reader.view addSubview:spinner];
    [spinner startAnimating];
    [self.navigationController pushViewController:reader animated:YES];
    __weak T3WorkspaceDocument *weakSelf = self;
    self.pdfJob = [self.loader download:url completion:^(NSData *bytes, NSString *mime) {
        T3WorkspaceDocument *sheet = weakSelf;
        if (sheet.navigationController.topViewController != reader) return;
        [spinner removeFromSuperview];
        PDFDocument *pdf = bytes.length >= 5 && memcmp(bytes.bytes, "%PDF-", 5) == 0 ? [[PDFDocument alloc] initWithData:bytes] : nil;
        if (!pdf.pageCount) {
            UILabel *error = [UILabel new];
            error.textAlignment = NSTextAlignmentCenter;
            error.numberOfLines = 0;
            error.text = sheet.failure;
            reader.view = error;
            return;
        }
        PDFView *view = [[PDFView alloc] initWithFrame:reader.view.bounds];
        view.document = pdf;
        view.autoScales = YES;
        reader.view = view;
        if (page > 1 && page <= (NSInteger)pdf.pageCount) [view goToPage:[pdf pageAtIndex:page-1]];
    }];
}

- (void)webView:(WKWebView *)web decidePolicyForNavigationAction:(WKNavigationAction *)action
        decisionHandler:(void (^)(WKNavigationActionPolicy))decision {
    NSURL *local = action.request.URL;
    NSURL *url = [self.loader resolve:local];
    BOOL page = !action.targetFrame || action.targetFrame.mainFrame;
    BOOL clicked = page && action.navigationType == WKNavigationTypeLinkActivated;
    BOOL external = ([@[@"http", @"https"] containsObject:local.scheme.lowercaseString] && local.host.length && !local.user && !local.password);
    BOOL pdf = [local.pathExtension.lowercaseString isEqualToString:@"pdf"];
    if (page && pdf && (url || (clicked && external))) {
        decision(WKNavigationActionPolicyCancel);
        NSURLComponents *fragment = [NSURLComponents new];
        fragment.query = local.fragment;
        NSInteger pageNumber = 1;
        for (NSURLQueryItem *item in fragment.queryItems) if ([item.name isEqualToString:@"page"]) pageNumber = item.value.integerValue;
        if (self.navigationController.topViewController == self) [self readPDF:(url ?: local) page:pageNumber];
        return;
    }
    if (url && action.targetFrame.mainFrame) {
        decision(WKNavigationActionPolicyAllow);
        return;
    }
    decision(WKNavigationActionPolicyCancel);
    if (clicked && external) [UIApplication.sharedApplication openURL:local options:@{} completionHandler:nil];
    if (clicked && url && !action.targetFrame) [web loadRequest:[NSURLRequest requestWithURL:local]];
}

- (void)webView:(WKWebView *)web didStartProvisionalNavigation:(WKNavigation *)navigation {
    self.navigationItem.prompt = nil;
    [self.spinner startAnimating];
}
- (void)webView:(WKWebView *)web didFinishNavigation:(WKNavigation *)navigation {
    [self.spinner stopAnimating];
}
- (void)webView:(WKWebView *)web didFailNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    [self.spinner stopAnimating];
    if (error.code != NSURLErrorCancelled) self.navigationItem.prompt = self.failure;
}
- (void)webView:(WKWebView *)web didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    [self webView:web didFailNavigation:navigation withError:error];
}
@end

bool t3_workspace_document(UIView *host, const char *name, const char *asset, const char *back, const char *failure) {
    UIViewController *root = host.window.rootViewController;
    if (!root.view.window || root.presentedViewController) return false;
    NSURL *url = [NSURL URLWithString:[NSString stringWithUTF8String:asset]];
    if (![@[@"http",@"https"] containsObject:url.scheme] || url.user || url.password ||
        ![url.path hasPrefix:@"/api/assets/"] || url.pathComponents.count != 5) return false;
    T3WorkspaceDocument *sheet = [T3WorkspaceDocument new];
    sheet.title = [NSString stringWithUTF8String:name];
    sheet.failure = [NSString stringWithUTF8String:failure];
    sheet.navigationItem.leftBarButtonItem = [[UIBarButtonItem alloc] initWithBarButtonSystemItem:UIBarButtonSystemItemDone target:sheet action:@selector(close)];
    sheet.navigationItem.backButtonTitle = [NSString stringWithUTF8String:back];
    sheet.spinner = [[UIActivityIndicatorView alloc] initWithActivityIndicatorStyle:UIActivityIndicatorViewStyleMedium];
    sheet.navigationItem.rightBarButtonItem = [[UIBarButtonItem alloc] initWithCustomView:sheet.spinner];
    sheet.loader = [T3WorkspaceLoader new];
    sheet.loader.base = url.URLByDeletingLastPathComponent;
    WKWebViewConfiguration *config = [WKWebViewConfiguration new];
    config.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
    config.allowsInlineMediaPlayback = YES;
    [config setURLSchemeHandler:sheet.loader forURLScheme:@"t3-document"];
    WKWebView *web = [[WKWebView alloc] initWithFrame:CGRectZero configuration:config];
    web.navigationDelegate = sheet;
    web.allowsBackForwardNavigationGestures = YES;
    web.allowsLinkPreview = NO;
    sheet.view = web;
    [NSNotificationCenter.defaultCenter addObserver:sheet selector:@selector(background:)
        name:UIApplicationDidEnterBackgroundNotification object:nil];
    [root presentViewController:[[UINavigationController alloc] initWithRootViewController:sheet] animated:YES completion:nil];
    NSURL *entry = [[NSURL URLWithString:@"t3-document://workspace/"] URLByAppendingPathComponent:url.lastPathComponent];
    [web loadRequest:[NSURLRequest requestWithURL:entry]];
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
        // The viewport is a fixed iframe. Its scrolling dimensions are invisible
        // to the outer UIScrollView. Keep the edge channel out of the page world.
        WKContentWorld *world = [WKContentWorld worldWithName:@"T3ArtifactScroll"];
        NSString *script =
            @"(()=>{if(window===top||parent!==top||location.href!=='about:srcdoc')return;"
             "let last;function report(){const y=window.scrollY;"
             "const max=Math.max(document.documentElement.scrollHeight,document.body?.scrollHeight||0)-innerHeight;"
             "const edges=(y>1?1:0)|(max-y>1?2:0);"
             "if(edges!==last){last=edges;window.webkit.messageHandlers.edges.postMessage(edges)}}"
             "addEventListener('scroll',report,{passive:true});addEventListener('resize',report);"
             "const observer=new ResizeObserver(report);observer.observe(document.documentElement);"
             "if(document.body)observer.observe(document.body);report()})()";
        WKUserContentController *controller = config.userContentController;
        [controller addScriptMessageHandler:self contentWorld:world name:@"edges"];
        [controller addUserScript:[[WKUserScript alloc] initWithSource:script
            injectionTime:WKUserScriptInjectionTimeAtDocumentEnd forMainFrameOnly:NO inContentWorld:world]];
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
@interface T3ArtifactClip : UIView
@property(nonatomic, strong) WKWebView *browser;
@property(nonatomic, strong) T3ArtifactSheet *policy;
@property(nonatomic) BOOL painted;
@end
@implementation T3ArtifactClip
@end

@interface T3ArtifactViews : NSObject <UIGestureRecognizerDelegate>
@property(nonatomic, strong) NSMutableDictionary<NSNumber *, T3ArtifactClip *> *clips;
@property(nonatomic, weak) T3ArtifactClip *drag;
@end

@protocol T3ArtifactScrollHost
- (void)handleScroll:(UIPanGestureRecognizer *)pan;
@end

@implementation T3ArtifactViews
- (BOOL)gestureRecognizer:(UIGestureRecognizer *)gesture shouldReceiveTouch:(UITouch *)touch {
    for (UIView *v = touch.view; v; v = v.superview) {
        if ([v isKindOfClass:T3ArtifactClip.class]) {
            self.drag = (T3ArtifactClip *)v;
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
    BOOL consumed = (self.drag.policy.scrollEdges & (dy > 0 ? 1 : 2)) != 0;
    [pan setTranslation:CGPointMake(0, consumed ? 0 : dy) inView:pan.view];
    if (!consumed || pan.state != UIGestureRecognizerStateChanged) {
        [(id<T3ArtifactScrollHost>)pan.view handleScroll:pan];
    }
}
@end

static char artifactViewsKey;

void t3_inline_artifact(UIView *host, uint64_t identifier, const float *r,
                        const uint8_t *body, size_t length) {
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
