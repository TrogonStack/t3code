#import <UIKit/UIKit.h>
#import <ImageIO/ImageIO.h>
#import <Photos/Photos.h>

static NSTimeInterval T3FrameDelay(CGImageSourceRef source, size_t index) {
    NSDictionary *props = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(source, index, NULL));
    NSDictionary *gif = props[(id)kCGImagePropertyGIFDictionary];
    NSDictionary *png = props[(id)kCGImagePropertyPNGDictionary];
    NSNumber *delay = gif[(id)kCGImagePropertyGIFUnclampedDelayTime] ?: gif[(id)kCGImagePropertyGIFDelayTime]
        ?: png[(id)kCGImagePropertyAPNGUnclampedDelayTime] ?: png[(id)kCGImagePropertyAPNGDelayTime];
    double seconds = delay.doubleValue;
    return isfinite(seconds) && seconds >= 0.011 ? seconds : 0.1;
}

static UIImage *T3Animation(CGImageSourceRef source, NSOperation *operation) {
    size_t count = CGImageSourceGetCount(source);
    size_t remaining = 64 * 1024 * 1024;
    if (count < 2 || count > 4096) return nil;
    NSDictionary *options = @{
        (id)kCGImageSourceCreateThumbnailFromImageAlways:@YES,
        (id)kCGImageSourceCreateThumbnailWithTransform:@YES,
        (id)kCGImageSourceThumbnailMaxPixelSize:@1024
    };
    NSMutableArray<UIImage *> *frames = [NSMutableArray array];
    NSMutableArray<NSNumber *> *delays = [NSMutableArray array];
    double total = 0;
    for (size_t i = 0; i < count; ++i) {
        @autoreleasepool {
            if (operation.cancelled) return nil;
            CGImageRef cg = CGImageSourceCreateThumbnailAtIndex(source, i, (__bridge CFDictionaryRef)options);
            if (!cg) continue;
            size_t height = CGImageGetHeight(cg), stride = CGImageGetBytesPerRow(cg);
            if (!height || !stride || stride > remaining / height ||
                (i == 0 && stride * height > remaining / count)) {
                CGImageRelease(cg);
                return nil;
            }
            remaining -= stride * height;
            [frames addObject:[UIImage imageWithCGImage:cg]];
            CGImageRelease(cg);
            double delay = T3FrameDelay(source, i);
            [delays addObject:@(delay)];
            total += delay;
        }
    }
    if (frames.count < 2 || !isfinite(total)) return nil;
    // UIKit uses equal time steps. Repeat references to preserve variable delays.
    double tick = MAX(0.02, total / 1000.);
    NSMutableArray *timeline = [NSMutableArray array];
    for (NSUInteger i = 0; i < frames.count; ++i) {
        long repeats = MAX(1L, lround(delays[i].doubleValue / tick));
        for (long j = 0; j < repeats; ++j) [timeline addObject:frames[i]];
    }
    return [UIImage animatedImageWithImages:timeline duration:timeline.count * tick];
}

@interface T3GalleryPage : UIScrollView <UIScrollViewDelegate>
@property(nonatomic,strong) UIImageView *picture;
@property(nonatomic,strong) UIActivityIndicatorView *spinner;
@property(nonatomic,strong) UILabel *error;
@property(nonatomic,strong) NSURL *file;
@property(nonatomic,strong) NSOperation *decode;
@property(nonatomic) BOOL needsAnimation;
@end

@implementation T3GalleryPage
- (instancetype)initWithFrame:(CGRect)frame {
    if (!(self = [super initWithFrame:frame])) return nil;
    self.delegate = self;
    self.maximumZoomScale = 5;
    self.contentInsetAdjustmentBehavior = UIScrollViewContentInsetAdjustmentNever;
    self.showsHorizontalScrollIndicator = self.showsVerticalScrollIndicator = NO;
    _picture = [UIImageView new];
    _picture.contentMode = UIViewContentModeScaleAspectFit;
    [self addSubview:_picture];
    _spinner = [[UIActivityIndicatorView alloc] initWithActivityIndicatorStyle:UIActivityIndicatorViewStyleLarge];
    [_spinner startAnimating];
    [self addSubview:_spinner];
    _error = [UILabel new];
    _error.text = @"Couldn’t load image";
    _error.textColor = UIColor.secondaryLabelColor;
    [_error sizeToFit];
    _error.hidden = YES;
    [self addSubview:_error];
    return self;
}

- (void)fit {
    self.zoomScale = 1;
    CGSize size = self.bounds.size;
    CGSize image = _picture.image.size;
    if (image.width && image.height) {
        CGFloat scale = MIN(size.width / image.width, size.height / image.height);
        _picture.frame = CGRectMake(0, 0, image.width * scale, image.height * scale);
    }
    self.contentSize = _picture.frame.size;
    _spinner.center = _error.center = CGPointMake(size.width / 2, size.height / 2);
    [self scrollViewDidZoom:self];
    self.contentOffset = CGPointMake(-self.contentInset.left, -self.contentInset.top);
    _spinner.center = _error.center = CGPointMake(CGRectGetMidX(self.bounds), CGRectGetMidY(self.bounds));
}

- (void)scrollViewDidZoom:(UIScrollView *)scroll {
    CGFloat x = MAX(0, (self.bounds.size.width - self.contentSize.width) / 2);
    CGFloat y = MAX(0, (self.bounds.size.height - self.contentSize.height) / 2);
    self.contentInset = UIEdgeInsetsMake(y, x, y, x);
}

- (UIView *)viewForZoomingInScrollView:(UIScrollView *)scroll {
    return _picture.image ? _picture : nil;
}

- (void)finish:(UIImage *)image {
    [_spinner stopAnimating];
    _error.hidden = image != nil;
    _picture.image = image;
    [self fit];
}

- (void)evict {
    [_decode cancel];
    _decode = nil;
    self.zoomScale = 1;
    _picture.image = nil;
}
@end

@interface T3Gallery : UIViewController <UIScrollViewDelegate>
@property(nonatomic) uint64_t identifier;
@property(nonatomic) NSUInteger index;
@property(nonatomic,strong) NSArray<NSString *> *names;
@property(nonatomic,strong) NSURL *directory;
@property(nonatomic,strong) UIScrollView *pager;
@property(nonatomic,strong) NSArray<T3GalleryPage *> *pages;
@property(nonatomic,strong) NSOperationQueue *queue;
@property(nonatomic,strong) UIBarButtonItem *saveItem;
@property(nonatomic,strong) UIBarButtonItem *shareItem;
@end

static __weak T3Gallery *currentGallery;

@implementation T3Gallery
- (void)dealloc {
    [_queue cancelAllOperations];
    for (T3GalleryPage *page in _pages) page.decode = nil;
    if (_directory) [NSFileManager.defaultManager removeItemAtURL:_directory error:nil];
}

- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.blackColor;
    _queue = [NSOperationQueue new];
    _queue.maxConcurrentOperationCount = 1;
    _pager = [UIScrollView new];
    _pager.pagingEnabled = YES;
    _pager.showsHorizontalScrollIndicator = NO;
    _pager.contentInsetAdjustmentBehavior = UIScrollViewContentInsetAdjustmentNever;
    [self.view addSubview:_pager];
    NSMutableArray *pages = [NSMutableArray array];
    for (NSUInteger i = 0; i < _names.count; i++) {
        T3GalleryPage *page = [[T3GalleryPage alloc] initWithFrame:CGRectZero];
        [_pager addSubview:page];
        [pages addObject:page];
    }
    _pages = pages;
    self.navigationItem.leftBarButtonItem = [[UIBarButtonItem alloc]
        initWithBarButtonSystemItem:UIBarButtonSystemItemClose target:self action:@selector(close)];
    _saveItem = [[UIBarButtonItem alloc] initWithImage:[UIImage systemImageNamed:@"square.and.arrow.down"]
        style:UIBarButtonItemStylePlain target:self action:@selector(save)];
    _saveItem.accessibilityLabel = @"Save to Photos";
    _shareItem = [[UIBarButtonItem alloc]
        initWithBarButtonSystemItem:UIBarButtonSystemItemAction target:self action:@selector(share)];
    self.toolbarItems = @[UIBarButtonItem.flexibleSpaceItem, _saveItem, _shareItem];
    UITapGestureRecognizer *single = [[UITapGestureRecognizer alloc] initWithTarget:self action:@selector(toggleBars)];
    UITapGestureRecognizer *twice = [[UITapGestureRecognizer alloc] initWithTarget:self action:@selector(zoom:)];
    twice.numberOfTapsRequired = 2;
    [single requireGestureRecognizerToFail:twice];
    [_pager addGestureRecognizer:single];
    [_pager addGestureRecognizer:twice];
    UISwipeGestureRecognizer *down = [[UISwipeGestureRecognizer alloc] initWithTarget:self action:@selector(swipeDown)];
    down.direction = UISwipeGestureRecognizerDirectionDown;
    [_pager addGestureRecognizer:down];
    [self refresh];
}

- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    if (CGRectEqualToRect(_pager.frame, self.view.bounds)) return;
    _pager.delegate = nil;
    _pager.frame = self.view.bounds;
    CGSize size = _pager.bounds.size;
    _pager.contentSize = CGSizeMake(size.width * _pages.count, size.height);
    NSUInteger i = 0;
    for (T3GalleryPage *page in _pages) {
        page.frame = CGRectMake(i++ * size.width, 0, size.width, size.height);
        [page fit];
    }
    _pager.contentOffset = CGPointMake(_index * size.width, 0);
    _pager.delegate = self;
}

- (void)scrollViewDidScroll:(UIScrollView *)scroll {
    if (!scroll.bounds.size.width) return;
    NSInteger index = lround(scroll.contentOffset.x / scroll.bounds.size.width);
    if (index < 0 || index >= (NSInteger)_pages.count || index == (NSInteger)_index) return;
    [_pages[_index] setZoomScale:1 animated:NO];
    _index = index;
    [self refresh];
}

- (void)refresh {
    self.title = _names[_index];
    if (_pages.count > 1) {
        NSString *count = [NSString stringWithFormat:@"%lu of %lu", (unsigned long)_index+1, (unsigned long)_pages.count];
        if (@available(iOS 26.0, *)) self.navigationItem.subtitle = count;
        else self.title = [NSString stringWithFormat:@"%@  ·  %@", self.title, count];
    }
    [self refreshActions];
    for (NSUInteger i = 0; i < _pages.count; i++) {
        T3GalleryPage *page = _pages[i];
        if (i + 1 < _index || i > _index + 1) {
            [page evict];
            continue;
        }
        BOOL current = i == _index;
        if (!current && page.picture.image.images.count) {
            page.picture.image = page.picture.image.images.firstObject;
            page.needsAnimation = YES;
        }
        if (!page.file || page.decode || !page.error.hidden ||
            (page.picture.image && !(current && page.needsAnimation))) continue;
        if (!page.picture.image) [page.spinner startAnimating];
        NSURL *file = page.file;
        __weak T3Gallery *viewer = self;
        NSBlockOperation *operation = [NSBlockOperation new];
        __weak NSOperation *requested = operation;
        [operation addExecutionBlock:^{
            CGImageSourceRef source = CGImageSourceCreateWithURL((__bridge CFURLRef)file,
                (__bridge CFDictionaryRef)@{(id)kCGImageSourceShouldCache:@NO});
            BOOL multiple = source && CGImageSourceGetCount(source) > 1;
            UIImage *animation = multiple && current ? T3Animation(source, requested) : nil;
            NSDictionary *options = @{
                (id)kCGImageSourceCreateThumbnailFromImageAlways:@YES,
                (id)kCGImageSourceCreateThumbnailWithTransform:@YES,
                (id)kCGImageSourceThumbnailMaxPixelSize:@3072,
                (id)kCGImageSourceShouldCacheImmediately:@YES
            };
            CGImageRef cg = source && !animation && !requested.cancelled
                ? CGImageSourceCreateThumbnailAtIndex(source, 0, (__bridge CFDictionaryRef)options) : NULL;
            UIImage *image = cg ? [UIImage imageWithCGImage:cg] : animation;
            if (cg) CGImageRelease(cg);
            if (source) CFRelease(source);
            dispatch_async(dispatch_get_main_queue(), ^{
                T3Gallery *gallery = viewer;
                if (!gallery || !requested || page.decode != requested) return;
                page.decode = nil;
                BOOL selected = gallery.index == i;
                page.needsAnimation = multiple && (!current || (!selected && animation != nil));
                UIImage *display = !selected && animation ? animation.images.firstObject : image;
                if (page.picture.image && display) page.picture.image = display;
                else [page finish:display];
                if (selected && page.needsAnimation && display) [gallery refresh];
                [gallery refreshActions];
            });
        }];
        page.decode = operation;
        [_queue addOperation:operation];
    }
}

- (void)refreshActions {
    BOOL ready = _pages[_index].picture.image != nil;
    _saveItem.enabled = ready;
    _shareItem.enabled = ready;
}

- (void)toggleBars {
    BOOL hidden = !self.navigationController.navigationBarHidden;
    [self.navigationController setNavigationBarHidden:hidden animated:YES];
    [self.navigationController setToolbarHidden:hidden animated:YES];
}

- (void)zoom:(UITapGestureRecognizer *)gesture {
    T3GalleryPage *page = _pages[_index];
    if (!page.picture.image) return;
    if (page.zoomScale > 1) {
        [page setZoomScale:1 animated:YES];
        return;
    }
    CGPoint p = [gesture locationInView:page.picture];
    CGFloat w = page.bounds.size.width / 3, h = page.bounds.size.height / 3;
    [page zoomToRect:CGRectMake(p.x-w/2, p.y-h/2, w, h) animated:YES];
}

- (void)swipeDown {
    if (_pages[_index].zoomScale <= 1) [self close];
}

- (void)close {
    self.identifier = 0;
    [self dismissViewControllerAnimated:YES completion:nil];
}

- (void)save {
    NSURL *file = _pages[_index].file;
    if (!file) return;
    // Closing the viewer deletes its files, possibly before Photos has read them.
    NSFileManager *manager = NSFileManager.defaultManager;
    NSURL *copy = [manager.temporaryDirectory URLByAppendingPathComponent:
        [NSString stringWithFormat:@"t3-save-%@.%@", NSUUID.UUID.UUIDString, file.pathExtension]];
    NSError *error = nil;
    if (![manager copyItemAtURL:file toURL:copy error:&error]) {
        [self showSaveError:error.localizedDescription];
        return;
    }
    PHAssetResourceCreationOptions *options = [PHAssetResourceCreationOptions new];
    options.originalFilename = _names[_index];
    __weak T3Gallery *viewer = self;
    [PHPhotoLibrary requestAuthorizationForAccessLevel:PHAccessLevelAddOnly handler:^(PHAuthorizationStatus status) {
        if (status != PHAuthorizationStatusAuthorized && status != PHAuthorizationStatusLimited) {
            [manager removeItemAtURL:copy error:nil];
            dispatch_async(dispatch_get_main_queue(), ^{
                [viewer showSaveError:@"Allow T3 Code to add photos in Settings."];
            });
            return;
        }
        [PHPhotoLibrary.sharedPhotoLibrary performChanges:^{
            [[PHAssetCreationRequest creationRequestForAsset] addResourceWithType:PHAssetResourceTypePhoto
                fileURL:copy options:options];
        } completionHandler:^(BOOL saved, NSError *failure) {
            [manager removeItemAtURL:copy error:nil];
            dispatch_async(dispatch_get_main_queue(), ^{
                if (saved) [viewer confirmSaved];
                else [viewer showSaveError:failure.localizedDescription];
            });
        }];
    }];
}

- (void)confirmSaved {
    [[UINotificationFeedbackGenerator new] notificationOccurred:UINotificationFeedbackTypeSuccess];
    UIAccessibilityPostNotification(UIAccessibilityAnnouncementNotification, @"Saved to Photos");
    _saveItem.image = [UIImage systemImageNamed:@"checkmark"];
    __weak T3Gallery *viewer = self;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 1500 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
        viewer.saveItem.image = [UIImage systemImageNamed:@"square.and.arrow.down"];
    });
}

- (void)showSaveError:(NSString *)message {
    UIAlertController *alert = [UIAlertController alertControllerWithTitle:@"Could not save image"
        message:message ?: @"Photos could not save this image." preferredStyle:UIAlertControllerStyleAlert];
    [alert addAction:[UIAlertAction actionWithTitle:@"OK" style:UIAlertActionStyleDefault handler:nil]];
    [self presentViewController:alert animated:YES completion:nil];
}

- (void)share {
    NSURL *file = _pages[_index].file;
    if (!file) return;
    UIActivityViewController *sheet = [[UIActivityViewController alloc] initWithActivityItems:@[file] applicationActivities:nil];
    sheet.popoverPresentationController.barButtonItem = _shareItem;
    [self presentViewController:sheet animated:YES completion:nil];
}
@end

uint64_t t3_gallery_open(UIView *host, const uint8_t *names, size_t len, size_t index) {
    UIViewController *root = host.window.rootViewController;
    if (!root.view.window || root.presentedViewController) return 0;
    NSArray *titles = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:names length:len] options:0 error:nil];
    if (![titles isKindOfClass:NSArray.class] || index >= titles.count) return 0;
    T3Gallery *viewer = [T3Gallery new];
    NSURL *base = [NSURL fileURLWithPath:NSTemporaryDirectory() isDirectory:YES];
    static dispatch_once_t cleanup;
    dispatch_once(&cleanup, ^{
        for (NSURL *entry in [NSFileManager.defaultManager contentsOfDirectoryAtURL:base includingPropertiesForKeys:nil options:0 error:nil]) {
            NSString *name = entry.lastPathComponent;
            if ([name hasPrefix:@"t3-gallery-"] && [[NSUUID alloc] initWithUUIDString:[name substringFromIndex:@"t3-gallery-".length]]) {
                [NSFileManager.defaultManager removeItemAtURL:entry error:nil];
            }
        }
    });
    viewer.directory = [base
        URLByAppendingPathComponent:[@"t3-gallery-" stringByAppendingString:NSUUID.UUID.UUIDString] isDirectory:YES];
    if (![NSFileManager.defaultManager createDirectoryAtURL:viewer.directory withIntermediateDirectories:NO
        attributes:@{NSFilePosixPermissions:@0700, NSFileProtectionKey:NSFileProtectionComplete} error:nil]) return 0;
    static uint64_t next;
    viewer.identifier = ++next;
    viewer.names = titles;
    viewer.index = index;
    currentGallery = viewer;
    UINavigationController *nav = [[UINavigationController alloc] initWithRootViewController:viewer];
    nav.modalPresentationStyle = UIModalPresentationFullScreen;
    nav.overrideUserInterfaceStyle = UIUserInterfaceStyleDark;
    nav.toolbarHidden = NO;
    [viewer loadViewIfNeeded];
    [root presentViewController:nav animated:YES completion:nil];
    return viewer.identifier;
}

bool t3_gallery_active(uint64_t identifier) {
    return identifier && currentGallery.identifier == identifier;
}

void t3_gallery_provide(uint64_t identifier, size_t index, const char *path) {
    T3Gallery *viewer = currentGallery;
    if (!t3_gallery_active(identifier) || index >= viewer.pages.count) return;
    T3GalleryPage *page = viewer.pages[index];
    if (page.file) return;
    NSString *ext = viewer.names[index].pathExtension.lowercaseString;
    if (![@[@"jpg", @"jpeg", @"png", @"webp", @"heic", @"gif", @"avif", @"bmp", @"tiff"] containsObject:ext]) ext = @"img";
    NSURL *file = [viewer.directory URLByAppendingPathComponent:[NSString stringWithFormat:@"%lu.%@", (unsigned long)index, ext]];
    NSURL *source = path ? [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil] : nil;
    NSFileManager *manager = NSFileManager.defaultManager;
    if (!source || ![manager linkItemAtURL:source toURL:file error:nil] ||
        ![manager setAttributes:@{NSFileProtectionKey:NSFileProtectionComplete} ofItemAtPath:file.path error:nil]) {
        [page finish:nil];
        return;
    }
    page.file = file;
    [viewer refresh];
}
