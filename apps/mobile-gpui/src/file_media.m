#import <AVFoundation/AVFoundation.h>
#import <AVKit/AVKit.h>
#import <Photos/Photos.h>
#import <UIKit/UIKit.h>
#import <WebKit/WebKit.h>

void t3_file_place(UIView *host, uint64_t identifier, const float *rects, UIView *(^make)(void));

typedef NS_ENUM(int, T3FileEvent) {
    T3FileProgress,
    T3FileLoaded,
    T3FileFailed,
    T3FileStatus,
    T3FileLinked,
    T3FilePlaying,
    T3FilePaused,
    T3FileSaved,
};

void t3_file_event(uint64_t identifier, int kind, double value, double other, const char *text);

static void tell(uint64_t identifier, T3FileEvent kind, double value, double other, NSString *text) {
    t3_file_event(identifier, kind, value, other, text.UTF8String ?: "");
}

static BOOL isPDF(NSURL *url) {
    return [url.path.pathExtension.lowercaseString isEqualToString:@"pdf"];
}

static BOOL isWeb(NSURL *url) {
    return [@[@"http", @"https"] containsObject:url.scheme.lowercaseString ?: @""];
}

// A file of this device, such as an entry of an archive.
static BOOL isShown(NSURL *url) {
    return isWeb(url) || url.isFileURL;
}

static BOOL sameSite(NSURL *a, NSURL *b) {
    NSNumber *(^port)(NSURL *) = ^(NSURL *url) {
        return url.port ?: @([url.scheme.lowercaseString isEqualToString:@"https"] ? 443 : 80);
    };
    return [a.scheme.lowercaseString isEqualToString:b.scheme.lowercaseString ?: @""]
        && [a.host.lowercaseString isEqualToString:b.host.lowercaseString ?: @""]
        && [port(a) isEqual:port(b)];
}

// The page of the server that shows a book.
static BOOL isBook(NSURL *url) {
    return [url.path isEqualToString:@"/epub-preview.html"];
}

static NSString *withoutFragment(NSURL *url) {
    return [url.absoluteString componentsSeparatedByString:@"#"].firstObject;
}

static NSString *const loadingKey = @"estimatedProgress";

// A web view of a file. A PDF that the file links to opens over it, and the file stays loaded.
@interface T3FilePage : UIView <WKNavigationDelegate, WKUIDelegate>
@property(nonatomic) uint64_t identifier;
@property(nonatomic, strong) NSURL *url;
@property(nonatomic, strong) WKWebView *web;
@property(nonatomic, strong) WKWebView *linked;
@property(nonatomic) BOOL loaded;
@end

static NSMapTable<NSNumber *, T3FilePage *> *filePages(void) {
    static NSMapTable *pages;
    if (!pages) pages = [NSMapTable strongToWeakObjectsMapTable];
    return pages;
}

@implementation T3FilePage
- (instancetype)initWithURL:(NSURL *)url identifier:(uint64_t)identifier {
    self = [super init];
    self.identifier = identifier;
    self.url = url;
    self.web = [self open:url];
    self.web.alpha = 0;
    [filePages() setObject:self forKey:@(identifier)];
    return self;
}

- (WKWebView *)open:(NSURL *)url {
    WKWebViewConfiguration *configuration = [WKWebViewConfiguration new];
    configuration.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
    configuration.allowsInlineMediaPlayback = YES;
    if (@available(iOS 15.4, *)) configuration.preferences.elementFullscreenEnabled = YES;
    WKWebView *web = [[WKWebView alloc] initWithFrame:self.bounds configuration:configuration];
    web.navigationDelegate = self;
    web.UIDelegate = self;
    web.allowsBackForwardNavigationGestures = YES;
    web.opaque = NO;
    web.backgroundColor = UIColor.clearColor;
    web.scrollView.contentInsetAdjustmentBehavior = UIScrollViewContentInsetAdjustmentNever;
    [web addObserver:self forKeyPath:loadingKey options:0 context:nil];
    [self addSubview:web];
    if (url.isFileURL) [web loadFileURL:url allowingReadAccessToURL:url];
    else [web loadRequest:[NSURLRequest requestWithURL:url]];
    return web;
}

- (void)drop:(WKWebView *)web {
    [web removeObserver:self forKeyPath:loadingKey];
    web.navigationDelegate = nil;
    [web stopLoading];
    [web removeFromSuperview];
}

- (void)dealloc {
    if (_linked) [self drop:_linked];
    if (_web) [self drop:_web];
}

- (void)layoutSubviews {
    [super layoutSubviews];
    self.web.frame = self.bounds;
    self.linked.frame = self.bounds;
}

- (void)back {
    if (!self.linked) return;
    [self drop:self.linked];
    self.linked = nil;
    self.web.hidden = NO;
    tell(self.identifier, T3FileProgress, 0, 0, nil);
    tell(self.identifier, T3FileLinked, 0, 0, nil);
}

- (void)observeValueForKeyPath:(NSString *)path ofObject:(id)web change:(NSDictionary *)change context:(void *)context {
    if (web != (self.linked ?: self.web)) return;
    double progress = [web isLoading] ? MAX(0.05, [web estimatedProgress]) : 0;
    tell(self.identifier, T3FileProgress, progress, 0, nil);
}

- (void)webView:(WKWebView *)web decidePolicyForNavigationAction:(WKNavigationAction *)action
        decisionHandler:(void (^)(WKNavigationActionPolicy))decision {
    NSURL *url = action.request.URL;
    if (isBook(self.url)) {
        BOOL own = [@[@"about:srcdoc", @"about:blank"] containsObject:url.absoluteString ?: @""]
            || [withoutFragment(url) isEqualToString:withoutFragment(self.url)];
        return decision(own || !action.targetFrame ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
    }
    if (action.targetFrame && !action.targetFrame.mainFrame) return decision(WKNavigationActionPolicyAllow);
    if (web == self.web && !isPDF(self.url) && isWeb(url) && isPDF(url)) {
        decision(WKNavigationActionPolicyCancel);
        if (!self.linked) {
            self.linked = [self open:url];
            self.web.hidden = YES;
            tell(self.identifier, T3FileLinked, 1, 0, nil);
        }
        return;
    }
    if (web == self.web && isWeb(url) && !sameSite(url, self.url)) {
        decision(WKNavigationActionPolicyCancel);
        [UIApplication.sharedApplication openURL:url options:@{} completionHandler:nil];
        return;
    }
    decision(WKNavigationActionPolicyAllow);
}

- (WKWebView *)webView:(WKWebView *)web createWebViewWithConfiguration:(WKWebViewConfiguration *)configuration
                forNavigationAction:(WKNavigationAction *)action windowFeatures:(WKWindowFeatures *)features {
    if (!isBook(self.url)) [web loadRequest:action.request];
    else if (isWeb(action.request.URL))
        [UIApplication.sharedApplication openURL:action.request.URL options:@{} completionHandler:nil];
    return nil;
}

- (void)webView:(WKWebView *)web decidePolicyForNavigationResponse:(WKNavigationResponse *)response
        decisionHandler:(void (^)(WKNavigationResponsePolicy))decision {
    NSHTTPURLResponse *http = [response.response isKindOfClass:NSHTTPURLResponse.class] ? (id)response.response : nil;
    if (response.forMainFrame && http.statusCode >= 400) {
        decision(WKNavigationResponsePolicyCancel);
        tell(self.identifier, T3FileStatus, http.statusCode, 0, nil);
        return;
    }
    decision(WKNavigationResponsePolicyAllow);
}

- (void)webView:(WKWebView *)web didFinishNavigation:(WKNavigation *)navigation {
    web.alpha = 1;
    if (!isBook(self.url)) return tell(self.identifier, T3FileLoaded, 0, 0, nil);
    uint64_t identifier = self.identifier;
    [web evaluateJavaScript:@"document.getElementById('t3-epub-preview') !== null"
          completionHandler:^(id found, NSError *error) {
        tell(identifier, [found boolValue] ? T3FileLoaded : T3FileFailed, 0, 0, nil);
    }];
}

- (void)webView:(WKWebView *)web didFailNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    // WebKit ends a load it was told to cancel with the code 102.
    if (error.code == NSURLErrorCancelled || ([error.domain isEqualToString:@"WebKitErrorDomain"] && error.code == 102)) return;
    tell(self.identifier, T3FileFailed, 0, 0, error.localizedDescription);
}

- (void)webView:(WKWebView *)web didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    [self webView:web didFailNavigation:navigation withError:error];
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)web {
    [web reload];
}
@end

void t3_file_page(UIView *host, uint64_t identifier, const float *rects, const char *address) {
    t3_file_place(host, identifier, rects, ^UIView * {
        NSURL *url = [NSURL URLWithString:@(address)];
        return isShown(url) ? [[T3FilePage alloc] initWithURL:url identifier:identifier] : nil;
    });
}

void t3_file_page_back(uint64_t identifier) {
    [[filePages() objectForKey:@(identifier)] back];
}

static void playAloud(void) {
    AVAudioSession *session = AVAudioSession.sharedInstance;
    if (![session.category isEqualToString:AVAudioSessionCategoryPlayAndRecord])
        [session setCategory:AVAudioSessionCategoryPlayback error:nil];
    [session setActive:YES error:nil];
}

@interface T3FileVideo : UIView
@property(nonatomic) uint64_t identifier;
@property(nonatomic, strong) AVPlayerViewController *player;
@end

@implementation T3FileVideo
- (instancetype)initWithURL:(NSURL *)url identifier:(uint64_t)identifier {
    self = [super init];
    self.identifier = identifier;
    self.backgroundColor = UIColor.blackColor;
    self.layer.cornerRadius = 10;
    self.clipsToBounds = YES;
    self.player = [AVPlayerViewController new];
    self.player.player = [AVPlayer playerWithURL:url];
    [self.player.player addObserver:self forKeyPath:@"currentItem.status" options:0 context:nil];
    [self addSubview:self.player.view];
    playAloud();
    [self.player.player play];
    return self;
}

- (void)dealloc {
    [_player.player removeObserver:self forKeyPath:@"currentItem.status"];
}

- (void)observeValueForKeyPath:(NSString *)path ofObject:(id)player change:(NSDictionary *)change context:(void *)context {
    AVPlayerItem *item = [player currentItem];
    if (item.status != AVPlayerItemStatusFailed) return;
    uint64_t identifier = self.identifier;
    NSString *reason = item.error.localizedDescription;
    dispatch_async(dispatch_get_main_queue(), ^{ tell(identifier, T3FileFailed, 0, 0, reason); });
}

- (void)didMoveToWindow {
    [super didMoveToWindow];
    UIViewController *root = self.window.rootViewController;
    if (root && !self.player.parentViewController) {
        [root addChildViewController:self.player];
        [self.player didMoveToParentViewController:root];
    }
}

- (void)willMoveToSuperview:(UIView *)parent {
    [super willMoveToSuperview:parent];
    if (parent) return;
    [self.player.player pause];
    [self.player willMoveToParentViewController:nil];
    [self.player removeFromParentViewController];
}

- (void)layoutSubviews {
    [super layoutSubviews];
    self.player.view.frame = self.bounds;
}
@end

void t3_file_video(UIView *host, uint64_t identifier, const float *rects, const char *address) {
    t3_file_place(host, identifier, rects, ^UIView * {
        NSURL *url = [NSURL URLWithString:@(address)];
        return isWeb(url) ? [[T3FileVideo alloc] initWithURL:url identifier:identifier] : nil;
    });
}

void t3_file_poster(const char *address, float longest, void *context,
                    void (*send)(void *, const uint8_t *, size_t)) {
    NSURL *url = [NSURL URLWithString:@(address)];
    AVURLAsset *asset = isWeb(url) ? [AVURLAsset URLAssetWithURL:url options:nil] : nil;
    if (!asset) return send(context, NULL, 0);
    AVAssetImageGenerator *generator = [AVAssetImageGenerator assetImageGeneratorWithAsset:asset];
    generator.appliesPreferredTrackTransform = YES;
    generator.maximumSize = CGSizeMake(longest, longest);
    [generator generateCGImagesAsynchronouslyForTimes:@[[NSValue valueWithCMTime:kCMTimeZero]]
        completionHandler:^(CMTime asked, CGImageRef image, CMTime actual, AVAssetImageGeneratorResult result, NSError *error) {
            // The block holds the generator, which stops its work when it is released.
            (void)generator;
            NSData *data = image ? UIImagePNGRepresentation([UIImage imageWithCGImage:image]) : nil;
            send(context, data.bytes, data.length);
        }];
}

@interface T3FileAudio : NSObject
@property(nonatomic) uint64_t identifier;
@property(nonatomic, strong) AVPlayer *player;
@property(nonatomic, strong) id ticks;
@end

static NSMutableDictionary<NSNumber *, T3FileAudio *> *fileSounds(void) {
    static NSMutableDictionary *sounds;
    if (!sounds) sounds = [NSMutableDictionary dictionary];
    return sounds;
}

@implementation T3FileAudio
- (instancetype)initWithURL:(NSURL *)url identifier:(uint64_t)identifier {
    self = [super init];
    self.identifier = identifier;
    self.player = [AVPlayer playerWithURL:url];
    [self.player addObserver:self forKeyPath:@"currentItem.status" options:0 context:nil];
    [self.player addObserver:self forKeyPath:@"timeControlStatus" options:0 context:nil];
    __weak T3FileAudio *weakSelf = self;
    self.ticks = [self.player addPeriodicTimeObserverForInterval:CMTimeMakeWithSeconds(0.5, 600)
        queue:dispatch_get_main_queue() usingBlock:^(CMTime time) { [weakSelf report:time]; }];
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center addObserver:self selector:@selector(pause) name:UIApplicationDidEnterBackgroundNotification object:nil];
    [center addObserver:self selector:@selector(pause) name:AVPlayerItemDidPlayToEndTimeNotification object:self.player.currentItem];
    return self;
}

- (void)close {
    [NSNotificationCenter.defaultCenter removeObserver:self];
    [self.player pause];
    [self.player removeTimeObserver:self.ticks];
    [self.player removeObserver:self forKeyPath:@"currentItem.status"];
    [self.player removeObserver:self forKeyPath:@"timeControlStatus"];
}

- (double)length {
    double length = CMTimeGetSeconds(self.player.currentItem.duration);
    return isfinite(length) ? length : 0;
}

- (void)report:(CMTime)time {
    double at = CMTimeGetSeconds(time);
    tell(self.identifier, T3FileProgress, isfinite(at) ? at : 0, self.length, nil);
}

- (void)observeValueForKeyPath:(NSString *)path ofObject:(id)object change:(NSDictionary *)change context:(void *)context {
    __weak T3FileAudio *weakSelf = self;
    BOOL status = [path hasSuffix:@"status"];
    dispatch_async(dispatch_get_main_queue(), ^{
        T3FileAudio *sound = weakSelf;
        if (!sound || fileSounds()[@(sound.identifier)] != sound) return;
        AVPlayerItem *item = sound.player.currentItem;
        if (!status) {
            BOOL paused = sound.player.timeControlStatus == AVPlayerTimeControlStatusPaused;
            tell(sound.identifier, paused ? T3FilePaused : T3FilePlaying, 0, 0, nil);
        } else if (item.status == AVPlayerItemStatusReadyToPlay) {
            tell(sound.identifier, T3FileLoaded, sound.length, 0, nil);
        } else if (item.status == AVPlayerItemStatusFailed) {
            tell(sound.identifier, T3FileFailed, 0, 0, item.error.localizedDescription);
        }
    });
}

- (void)pause {
    [self.player pause];
}

- (void)seek:(double)seconds {
    CMTime time = CMTimeMakeWithSeconds(MAX(0, seconds), 600);
    __weak T3FileAudio *weakSelf = self;
    [self.player seekToTime:time toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero
          completionHandler:^(__unused BOOL finished) { [weakSelf report:time]; }];
}
@end

void t3_file_audio_open(uint64_t identifier, const char *address) {
    NSURL *url = [NSURL URLWithString:@(address)];
    if (isShown(url)) fileSounds()[@(identifier)] = [[T3FileAudio alloc] initWithURL:url identifier:identifier];
}

void t3_file_audio_play(uint64_t identifier, bool play) {
    T3FileAudio *sound = fileSounds()[@(identifier)];
    if (!play) return [sound pause];
    if (!sound) return;
    playAloud();
    [sound.player play];
}

void t3_file_audio_seek(uint64_t identifier, double seconds) {
    [fileSounds()[@(identifier)] seek:seconds];
}

void t3_file_audio_close(uint64_t identifier) {
    [fileSounds()[@(identifier)] close];
    [fileSounds() removeObjectForKey:@(identifier)];
}

void t3_file_save(uint64_t identifier, const char *source, const char *name, bool video) {
    // The page may close, which deletes its download, before Photos has read the file.
    NSFileManager *manager = NSFileManager.defaultManager;
    NSURL *copy = [manager.temporaryDirectory URLByAppendingPathComponent:
        [NSString stringWithFormat:@"t3-save-%@.%@", NSUUID.UUID.UUIDString, @(name).pathExtension]];
    void (^finish)(BOOL, NSString *) = ^(BOOL saved, NSString *reason) {
        [manager removeItemAtURL:copy error:nil];
        dispatch_async(dispatch_get_main_queue(), ^{ tell(identifier, T3FileSaved, saved, 0, reason); });
    };
    NSError *error = nil;
    if (![manager copyItemAtURL:[NSURL fileURLWithPath:@(source)] toURL:copy error:&error])
        return finish(NO, error.localizedDescription);
    PHAssetResourceCreationOptions *options = [PHAssetResourceCreationOptions new];
    options.originalFilename = @(name);
    [PHPhotoLibrary requestAuthorizationForAccessLevel:PHAccessLevelAddOnly handler:^(PHAuthorizationStatus status) {
        if (status != PHAuthorizationStatusAuthorized && status != PHAuthorizationStatusLimited)
            return finish(NO, @"denied");
        [PHPhotoLibrary.sharedPhotoLibrary performChanges:^{
            [[PHAssetCreationRequest creationRequestForAsset]
                addResourceWithType:video ? PHAssetResourceTypeVideo : PHAssetResourceTypePhoto
                            fileURL:copy options:options];
        } completionHandler:^(BOOL saved, NSError *failure) {
            finish(saved, failure.localizedDescription);
        }];
    }];
}
