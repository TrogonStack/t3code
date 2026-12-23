#import <UIKit/UIKit.h>
#import <QuickLook/QuickLook.h>
#import <AVKit/AVKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <WebKit/WebKit.h>
#import <ImageIO/ImageIO.h>

// Quick Look replaces its bar buttons while it loads a file.
@interface T3QuickLook : QLPreviewController
@property(nonatomic, strong) UIBarButtonItem *done;
@end
@implementation T3QuickLook
- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    if (self.navigationItem.leftBarButtonItem != self.done) self.navigationItem.leftBarButtonItem = self.done;
}
@end

@interface T3DraftPreview : UIViewController <QLPreviewControllerDataSource, QLPreviewControllerDelegate, QLPreviewItem, NSURLSessionDataDelegate, AVAssetResourceLoaderDelegate, WKNavigationDelegate>
@property(nonatomic, strong) NSURL *previewItemURL;
@property(nonatomic, strong) NSString *previewItemTitle;
@property(nonatomic, copy) NSString *failure;
@property(nonatomic, strong) UILabel *message;
@property(nonatomic, strong) NSURLSession *network;
@property(nonatomic, strong) NSURL *asset;
@property(nonatomic, strong) NSURL *viewer;
@property(nonatomic, strong) NSMutableDictionary<NSNumber *, AVAssetResourceLoadingRequest *> *ranges;
@property(nonatomic, strong) AVPlayer *player;
@property(nonatomic, weak) UIActivityIndicatorView *spinner;
@end

@implementation T3DraftPreview
- (void)dealloc {
    if (_previewItemURL) {
        [NSFileManager.defaultManager removeItemAtURL:_previewItemURL.URLByDeletingLastPathComponent error:nil];
    }
}
- (NSInteger)numberOfPreviewItemsInPreviewController:(QLPreviewController *)controller { return 1; }
- (id<QLPreviewItem>)previewController:(QLPreviewController *)controller previewItemAtIndex:(NSInteger)index { return self; }
- (BOOL)previewController:(QLPreviewController *)controller shouldOpenURL:(NSURL *)url forPreviewItem:(id<QLPreviewItem>)item { return NO; }
- (void)stop {
    [_player pause];
    [_network invalidateAndCancel];
    _network = nil;
    [_ranges removeAllObjects];
}
- (void)viewDidDisappear:(BOOL)animated {
    [super viewDidDisappear:animated];
    if (self.navigationController.isBeingDismissed || !self.navigationController.presentingViewController) [self stop];
}
- (void)closePreview {
    [self stop];
    [self.navigationController dismissViewControllerAnimated:YES completion:nil];
}
- (void)viewDidLoad {
    [super viewDidLoad];
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(didBackground:) name:UIApplicationDidEnterBackgroundNotification object:nil];
    self.view.backgroundColor = UIColor.systemBackgroundColor;
    self.navigationItem.leftBarButtonItem = [[UIBarButtonItem alloc] initWithBarButtonSystemItem:UIBarButtonSystemItemDone target:self action:@selector(closePreview)];
    self.message = [[UILabel alloc] initWithFrame:CGRectInset(self.view.bounds,18,0)];
    self.message.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    self.message.textAlignment = NSTextAlignmentCenter;
    self.message.numberOfLines = 0;
    [self.view addSubview:self.message];
    UIActivityIndicatorView *spinner = [[UIActivityIndicatorView alloc] initWithActivityIndicatorStyle:UIActivityIndicatorViewStyleMedium];
    spinner.center = self.view.center;
    spinner.autoresizingMask = UIViewAutoresizingFlexibleLeftMargin | UIViewAutoresizingFlexibleRightMargin | UIViewAutoresizingFlexibleTopMargin | UIViewAutoresizingFlexibleBottomMargin;
    [spinner startAnimating];
    [self.view addSubview:spinner];
    self.spinner = spinner;
}
- (void)didBackground:(NSNotification *)notification {
    [self stop];
    [self.navigationController dismissViewControllerAnimated:NO completion:nil];
}
- (void)ready:(BOOL)ok {
    [self.spinner stopAnimating];
    if (!ok || ![QLPreviewController canPreviewItem:self]) {
        self.message.text = self.failure;
        return;
    }
    T3QuickLook *preview = [T3QuickLook new];
    preview.done = [[UIBarButtonItem alloc] initWithBarButtonSystemItem:UIBarButtonSystemItemDone target:self action:@selector(closePreview)];
    preview.dataSource = self;
    preview.delegate = self;
    [self.navigationController pushViewController:preview animated:NO];
    preview.navigationItem.hidesBackButton = YES;
}

- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
        willPerformHTTPRedirection:(NSHTTPURLResponse *)response newRequest:(NSURLRequest *)request
        completionHandler:(void (^)(NSURLRequest *))completion {
    completion(nil);
}

// AVFoundation gets a local placeholder. Its range requests go only to the
// original signed URL, using an ephemeral session with redirects disabled.
- (BOOL)resourceLoader:(AVAssetResourceLoader *)loader shouldWaitForLoadingOfRequestedResource:(AVAssetResourceLoadingRequest *)request {
    if (!self.network || ![request.request.URL.scheme isEqualToString:@"t3-draft"]) return NO;
    AVAssetResourceLoadingDataRequest *data = request.dataRequest;
    long long start = MAX(data.currentOffset, data.requestedOffset);
    if (start < 0 || data.requestedOffset < 0 || data.requestedLength > LLONG_MAX - data.requestedOffset) return NO;
    long long end = data ? data.requestedOffset + data.requestedLength - 1 : 1;
    NSString *range = data.requestsAllDataToEndOfResource
        ? [NSString stringWithFormat:@"bytes=%lld-",start]
        : [NSString stringWithFormat:@"bytes=%lld-%lld",start,end];
    NSMutableURLRequest *http = [NSMutableURLRequest requestWithURL:self.asset];
    [http setValue:range forHTTPHeaderField:@"Range"];
    [http setValue:@"identity" forHTTPHeaderField:@"Accept-Encoding"];
    NSURLSessionDataTask *task = [self.network dataTaskWithRequest:http];
    self.ranges[@(task.taskIdentifier)] = request;
    [task resume];
    return YES;
}
- (void)resourceLoader:(AVAssetResourceLoader *)loader didCancelLoadingRequest:(AVAssetResourceLoadingRequest *)request {
    NSNumber *key = [self.ranges allKeysForObject:request].firstObject;
    if (!key) return;
    [self.ranges removeObjectForKey:key];
    [self.network getAllTasksWithCompletionHandler:^(NSArray<__kindof NSURLSessionTask *> *tasks) {
        for (NSURLSessionTask *task in tasks) if (task.taskIdentifier == key.unsignedIntegerValue) [task cancel];
    }];
}
- (void)URLSession:(NSURLSession *)session dataTask:(NSURLSessionDataTask *)task didReceiveResponse:(NSURLResponse *)response completionHandler:(void (^)(NSURLSessionResponseDisposition))completion {
    NSHTTPURLResponse *http = (NSHTTPURLResponse *)response;
    AVAssetResourceLoadingRequest *request = self.ranges[@(task.taskIdentifier)];
    long long first=0,last=0,total = response.expectedContentLength;
    NSString *range = [http valueForHTTPHeaderField:@"Content-Range"];
    BOOL partial = http.statusCode == 206 && range && sscanf(range.UTF8String,"bytes %lld-%lld/%lld",&first,&last,&total)==3
        && first>=0 && last>=first && last<total;
    if (!request || (!partial && http.statusCode!=200) || total<=0 ||
        first!=MAX(request.dataRequest.currentOffset,request.dataRequest.requestedOffset)) {
        completion(NSURLSessionResponseCancel);
        return;
    }
    AVAssetResourceLoadingContentInformationRequest *info=request.contentInformationRequest;
    info.contentLength=total;
    info.contentType=[UTType typeWithFilenameExtension:self.previewItemTitle.pathExtension].identifier;
    info.byteRangeAccessSupported=partial;
    completion(NSURLSessionResponseAllow);
}
- (void)URLSession:(NSURLSession *)session dataTask:(NSURLSessionDataTask *)task didReceiveData:(NSData *)data {
    AVAssetResourceLoadingRequest *request = self.ranges[@(task.taskIdentifier)];
    AVAssetResourceLoadingDataRequest *sink = request.dataRequest;
    if (!request || request.isCancelled) return;
    long long remaining = sink.requestedLength - (sink.currentOffset - sink.requestedOffset);
    if (sink.requestsAllDataToEndOfResource || remaining > (long long)data.length) {
        [sink respondWithData:data];
    } else {
        if (remaining > 0) [sink respondWithData:[data subdataWithRange:NSMakeRange(0,(NSUInteger)remaining)]];
        [self.ranges removeObjectForKey:@(task.taskIdentifier)];
        [request finishLoading];
        [task cancel];
    }
}
- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task didCompleteWithError:(NSError *)error {
    AVAssetResourceLoadingRequest *request=self.ranges[@(task.taskIdentifier)];
    [self.ranges removeObjectForKey:@(task.taskIdentifier)];
    if (!request || request.isCancelled) return;
    if (error) [request finishLoadingWithError:error];
    else [request finishLoading];
}
- (void)play {
    self.ranges = [NSMutableDictionary dictionary];
    NSURL *local = [[NSURL URLWithString:@"t3-draft://media/preview"] URLByAppendingPathExtension:self.previewItemTitle.pathExtension];
    AVURLAsset *asset = [AVURLAsset URLAssetWithURL:local options:nil];
    [asset.resourceLoader setDelegate:self queue:dispatch_get_main_queue()];
    AVPlayerViewController *player = [AVPlayerViewController new];
    player.allowsPictureInPicturePlayback = NO;
    self.player = [AVPlayer playerWithPlayerItem:[AVPlayerItem playerItemWithAsset:asset]];
    player.player = self.player;
    [self.spinner stopAnimating];
    [self addChildViewController:player];
    player.view.frame = self.view.bounds;
    player.view.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    [self.view addSubview:player.view];
    [player didMoveToParentViewController:self];
    [self.player play];
}

- (void)webView:(WKWebView *)view decidePolicyForNavigationAction:(WKNavigationAction *)action decisionHandler:(void (^)(WKNavigationActionPolicy))decision {
    NSURL *url=action.request.URL;
    BOOL local=[url.absoluteString isEqualToString:@"about:blank"] || [url.absoluteString isEqualToString:@"about:srcdoc"];
    decision(([self.viewer isEqual:url] || (local && !action.targetFrame.mainFrame)) ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
}
- (void)webView:(WKWebView *)view didFinishNavigation:(WKNavigation *)navigation {
    [view evaluateJavaScript:@"!!document.getElementById('t3-epub-preview')" completionHandler:^(id value,NSError *error){
        [self.spinner stopAnimating];
        if (![value boolValue]) { [view removeFromSuperview]; [self ready:NO]; }
    }];
}
- (void)webView:(WKWebView *)view didFailNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    [view removeFromSuperview]; [self ready:NO];
}
- (void)webView:(WKWebView *)view didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    [view removeFromSuperview]; [self ready:NO];
}
- (void)readBook {
    WKWebViewConfiguration *config=[WKWebViewConfiguration new];
    config.websiteDataStore=WKWebsiteDataStore.nonPersistentDataStore;
    config.mediaTypesRequiringUserActionForPlayback=WKAudiovisualMediaTypeAll;
    WKWebView *book=[[WKWebView alloc] initWithFrame:self.view.bounds configuration:config];
    book.autoresizingMask=UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    book.navigationDelegate=self;
    [self.view addSubview:book];
    [book loadRequest:[NSURLRequest requestWithURL:self.viewer]];
}
@end

static NSURL *draftFile(NSString *ext) {
    NSURL *base = [NSURL fileURLWithPath:NSTemporaryDirectory() isDirectory:YES];
    static dispatch_once_t cleanup;
    dispatch_once(&cleanup, ^{
        for (NSURL *entry in [NSFileManager.defaultManager contentsOfDirectoryAtURL:base includingPropertiesForKeys:nil options:0 error:nil]) {
            if ([entry.lastPathComponent hasPrefix:@"t3-draft-"] &&
                [[NSUUID alloc] initWithUUIDString:[entry.lastPathComponent substringFromIndex:9]]) {
                [NSFileManager.defaultManager removeItemAtURL:entry error:nil];
            }
        }
    });
    NSURL *dir = [base URLByAppendingPathComponent:[@"t3-draft-" stringByAppendingString:NSUUID.UUID.UUIDString] isDirectory:YES];
    if (![NSFileManager.defaultManager createDirectoryAtURL:dir withIntermediateDirectories:NO attributes:@{NSFilePosixPermissions:@0700} error:nil]) return nil;
    return [[dir URLByAppendingPathComponent:@"preview"] URLByAppendingPathExtension:ext];
}

bool t3_attachment_preview(UIView *host, const char *path, const char *name, const char *failure) {
    UIViewController *root = host.window.rootViewController;
    if (!root || root.presentedViewController || !root.view.window) return false;
    NSString *title = [NSString stringWithUTF8String:name];
    NSString *ext = title.pathExtension.lowercaseString;
    // Keep the staged path opaque. User filenames never become paths and markup stays text.
    if (![@[@"jpg", @"jpeg", @"png", @"webp", @"heic", @"gif", @"avif", @"bmp", @"tiff", @"pdf",
            @"mp4", @"m4v", @"mov", @"mp3", @"m4a", @"wav", @"aac", @"aiff", @"caf", @"flac",
            @"doc", @"docx", @"ppt", @"pptx", @"xls", @"xlsx", @"csv", @"pages", @"numbers", @"key"]
            containsObject:ext]) ext = @"txt";
    NSURL *source = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
    NSURL *file = draftFile(ext);
    if (!file) return false;
    NSFileManager *manager = NSFileManager.defaultManager;
    if (![manager linkItemAtURL:source toURL:file error:nil] ||
        ![manager setAttributes:@{NSFileProtectionKey:NSFileProtectionComplete} ofItemAtPath:file.path error:nil]) {
        [manager removeItemAtURL:file.URLByDeletingLastPathComponent error:nil];
        return false;
    }
    T3DraftPreview *sheet = [T3DraftPreview new];
    sheet.previewItemURL = file;
    sheet.previewItemTitle = title;
    sheet.title = title;
    sheet.failure = [NSString stringWithUTF8String:failure];
    [root presentViewController:[[UINavigationController alloc] initWithRootViewController:sheet]
                       animated:YES completion:^{ [sheet ready:YES]; }];
    return true;
}

bool t3_attachment_share(UIView *host, const char *path, const char *name) {
    UIViewController *root = host.window.rootViewController;
    if (!root.view.window || root.presentedViewController) return false;
    NSString *title = [[NSString stringWithUTF8String:name] stringByReplacingOccurrencesOfString:@"/" withString:@":"];
    if (!title.length || [title hasPrefix:@"."] || strlen(title.fileSystemRepresentation) > 200) {
        title = [@"file" stringByAppendingPathExtension:title.pathExtension.length ? title.pathExtension : @"txt"];
    }
    NSURL *folder = draftFile(@"txt").URLByDeletingLastPathComponent;
    if (!folder) return false;
    NSURL *source = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
    NSURL *file = [folder URLByAppendingPathComponent:title isDirectory:NO];
    NSFileManager *manager = NSFileManager.defaultManager;
    if (![manager linkItemAtURL:source toURL:file error:nil]) {
        [manager removeItemAtURL:folder error:nil];
        return false;
    }
    UIActivityViewController *sheet = [[UIActivityViewController alloc] initWithActivityItems:@[file] applicationActivities:nil];
    sheet.popoverPresentationController.sourceView = root.view;
    sheet.completionWithItemsHandler = ^(__unused UIActivityType type, BOOL completed, __unused NSArray *items, __unused NSError *error) {
        // Closing one activity returns to the sheet, which still needs the file.
        if (completed || !type) [manager removeItemAtURL:folder error:nil];
    };
    [root presentViewController:sheet animated:YES completion:nil];
    return true;
}
typedef void (*T3Thumbnail)(void *, const uint8_t *, size_t);
static void sendThumbnail(CGImageRef image, void *context, T3Thumbnail send) {
    NSData *png = nil;
    if (image) {
        // GPUI ignores the color profile of a PNG, so convert the pixels to sRGB.
        UIGraphicsImageRendererFormat *format = [UIGraphicsImageRendererFormat new];
        format.scale = 1;
        format.preferredRange = UIGraphicsImageRendererFormatRangeStandard;
        CGRect whole = CGRectMake(0, 0, CGImageGetWidth(image), CGImageGetHeight(image));
        png = [[[UIGraphicsImageRenderer alloc] initWithSize:whole.size format:format]
            PNGDataWithActions:^(__unused UIGraphicsImageRendererContext *ctx) {
                [[UIImage imageWithCGImage:image] drawInRect:whole];
            }];
    }
    send(context, png.bytes, png.length);
}

void t3_attachment_thumbnail(const char *path, bool video, float longest, void *context, T3Thumbnail send) {
    NSURL *file = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
    if (video) {
        AVAssetImageGenerator *generator = [[AVAssetImageGenerator alloc] initWithAsset:[AVURLAsset URLAssetWithURL:file options:nil]];
        generator.maximumSize = CGSizeMake(longest,longest);
        generator.appliesPreferredTrackTransform = YES;
        [generator generateCGImagesAsynchronouslyForTimes:@[[NSValue valueWithCMTime:kCMTimeZero]]
            completionHandler:^(CMTime requested, CGImageRef image, CMTime actual, AVAssetImageGeneratorResult result, NSError *error) {
                sendThumbnail(image, context, send);
            }];
        return;
    }
    static dispatch_queue_t decode;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ decode = dispatch_queue_create("app.t3code.attachment-thumbnails", DISPATCH_QUEUE_SERIAL); });
    dispatch_async(decode, ^{
        @autoreleasepool {
            CGImageSourceRef source = CGImageSourceCreateWithURL((__bridge CFURLRef)file, NULL);
            NSDictionary *options = @{(__bridge NSString *)kCGImageSourceCreateThumbnailFromImageAlways:@YES,
                                      (__bridge NSString *)kCGImageSourceCreateThumbnailWithTransform:@YES,
                                      (__bridge NSString *)kCGImageSourceThumbnailMaxPixelSize:@(longest)};
            CGImageRef image = source ? CGImageSourceCreateThumbnailAtIndex(source, 0, (__bridge CFDictionaryRef)options) : NULL;
            sendThumbnail(image, context, send);
            if (image) CGImageRelease(image);
            if (source) CFRelease(source);
        }
    });
}

bool t3_draft_asset(UIView *host, const char *name, const char *failure, const char *asset) {
    UIViewController *root = host.window.rootViewController;
    if (!root || root.presentedViewController || !root.view.window) return false;
    NSURL *url=[NSURL URLWithString:[NSString stringWithUTF8String:asset]];
    if (![@[@"http",@"https"] containsObject:url.scheme] || url.user || url.password || ![url.path hasPrefix:@"/api/assets/"]) return false;
    T3DraftPreview *sheet=[T3DraftPreview new];
    sheet.previewItemTitle=[NSString stringWithUTF8String:name];
    sheet.title=sheet.previewItemTitle;
    sheet.failure=[NSString stringWithUTF8String:failure];
    sheet.asset=url;
    NSString *ext=sheet.title.pathExtension.lowercaseString;
    if ([ext isEqualToString:@"epub"]) {
        NSURLComponents *parts=[NSURLComponents componentsWithURL:url resolvingAgainstBaseURL:NO];
        NSURLComponents *params=[NSURLComponents new];
        params.queryItems=@[[NSURLQueryItem queryItemWithName:@"file" value:parts.percentEncodedPath],
                            [NSURLQueryItem queryItemWithName:@"name" value:sheet.title]];
        parts.path=@"/epub-preview.html";
        parts.percentEncodedFragment=[params.percentEncodedQuery stringByReplacingOccurrencesOfString:@"+" withString:@"%2B"];
        sheet.viewer=parts.URL;
        if (!sheet.viewer) return false;
    }
    UINavigationController *nav=[[UINavigationController alloc] initWithRootViewController:sheet];
    [root presentViewController:nav animated:YES completion:^{
        if (sheet.viewer) { [sheet readBook]; return; }
        NSURLSessionConfiguration *config=NSURLSessionConfiguration.ephemeralSessionConfiguration;
        config.URLCredentialStorage=nil;
        config.HTTPCookieStorage=nil;
        config.URLCache=nil;
        sheet.network=[NSURLSession sessionWithConfiguration:config delegate:sheet delegateQueue:NSOperationQueue.mainQueue];
        UTType *type=[UTType typeWithFilenameExtension:ext];
        if (![ext isEqualToString:@"pdf"] && ![type conformsToType:UTTypeImage]) {
            [sheet play];
            return;
        }
        // URLSession spools to disk, so the entire document never crosses the Rust bridge.
        [[sheet.network downloadTaskWithURL:url completionHandler:^(NSURL *tmp,NSURLResponse *response,NSError *error){
            [sheet.network finishTasksAndInvalidate];
            sheet.network=nil;
            if (!tmp || error || ((NSHTTPURLResponse *)response).statusCode!=200) { [sheet ready:NO]; return; }
            NSURL *file=draftFile(ext);
            sheet.previewItemURL=file;
            NSFileManager *fm=NSFileManager.defaultManager;
            BOOL ok=file && [fm setAttributes:@{NSFileProtectionKey:NSFileProtectionComplete} ofItemAtPath:tmp.path error:nil]
                         && [fm moveItemAtURL:tmp toURL:file error:nil];
            [sheet ready:ok];
        }] resume];
    }];
    return true;
}

// Only the isolated, local document reaches Quick Look. No server ticket or host path does.
bool t3_draft_preview(UIView *host, const char *name, const char *failure,
                      const uint8_t *bytes, size_t length, bool binary,
                      void *context, void (*releaseBytes)(void *)) {
    UIViewController *root = host.window.rootViewController;
    if (!root || root.presentedViewController || !root.view.window || !length) return false;
    NSString *title = [NSString stringWithUTF8String:name];
    NSString *suffix = title.pathExtension.lowercaseString;
    UTType *type=[UTType typeWithFilenameExtension:suffix];
    if (binary && ![type conformsToType:UTTypeImage] && ![type conformsToType:UTTypeAudiovisualContent] && ![type conformsToType:UTTypePDF]) return false;
    T3DraftPreview *sheet = [T3DraftPreview new];
    sheet.previewItemTitle = title;
    sheet.title = title;
    sheet.failure = [NSString stringWithUTF8String:failure];
    UINavigationController *nav = [[UINavigationController alloc] initWithRootViewController:sheet];
    [root presentViewController:nav animated:YES completion:nil];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        @autoreleasepool {
            NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
            NSString *ext = binary ? suffix : @"txt";
            if (!binary && length < 1024*1024 && [@[@"md",@"markdown"] containsObject:suffix]) {
                NSString *source = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
                NSAttributedString *parsed = source ? [[NSAttributedString alloc] initWithMarkdownString:source options:nil baseURL:nil error:nil] : nil;
                if (parsed.length) {
                    // Copy only text and emphasis. Discard links, embedded attachments and markup.
                    NSMutableAttributedString *safe = [[NSMutableAttributedString alloc] initWithString:parsed.string attributes:@{NSFontAttributeName:[UIFont systemFontOfSize:16]}];
                    [parsed enumerateAttribute:NSInlinePresentationIntentAttributeName inRange:NSMakeRange(0,parsed.length) options:0 usingBlock:^(NSNumber *intent, NSRange range, __unused BOOL *stop){
                        NSUInteger flags = intent.unsignedIntegerValue;
                        UIFont *font = nil;
                        if (flags & NSInlinePresentationIntentCode) font = [UIFont monospacedSystemFontOfSize:15 weight:UIFontWeightRegular];
                        else if (flags & NSInlinePresentationIntentStronglyEmphasized) font = [UIFont boldSystemFontOfSize:16];
                        else if (flags & NSInlinePresentationIntentEmphasized) font = [UIFont italicSystemFontOfSize:16];
                        if (font) [safe addAttribute:NSFontAttributeName value:font range:range];
                    }];
                    NSData *rtf = [safe dataFromRange:NSMakeRange(0,safe.length) documentAttributes:@{NSDocumentTypeDocumentAttribute:NSRTFTextDocumentType} error:nil];
                    if (rtf) { data = rtf; ext = @"rtf"; }
                }
            }
            NSURL *file=draftFile(ext);
            BOOL ok=file && [data writeToURL:file options:NSDataWritingAtomic | NSDataWritingFileProtectionComplete error:nil];
            releaseBytes(context);
            dispatch_async(dispatch_get_main_queue(), ^{
                sheet.previewItemURL = file;
                [sheet ready:ok];
            });
        }
    });
    return true;
}
