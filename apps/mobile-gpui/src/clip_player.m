#import <AVFoundation/AVFoundation.h>
#import <AVKit/AVKit.h>
#import <UIKit/UIKit.h>

@interface T3Clip : NSObject <AVPlayerViewControllerDelegate, UIGestureRecognizerDelegate>
@property(nonatomic, strong) AVPlayer *player;
@property(nonatomic, strong) NSURL *alias;
@property(nonatomic, strong) UIView *frame;
@property(nonatomic, strong) AVPlayerViewController *screen;
@property(nonatomic) BOOL ended, painted, full;
@end

@protocol T3ClipScrollHost
- (void)handleScroll:(UIPanGestureRecognizer *)pan;
@end

@implementation T3Clip
- (void)finished:(NSNotification *)note {
    self.ended = YES;
}
- (void)background:(NSNotification *)note {
    [self pause];
}
- (void)play {
    AVAudioSession *session = AVAudioSession.sharedInstance;
    [session setCategory:AVAudioSessionCategoryPlayback error:nil];
    [session setActive:YES error:nil];
    if (self.ended) {
        self.ended = NO;
        [self.player seekToTime:kCMTimeZero toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero];
    }
    [self.player play];
}
- (void)pause {
    [self.player pause];
    // Handing the session back can wait for the audio hardware, so it stays off the main thread.
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        [AVAudioSession.sharedInstance setActive:NO
            withOptions:AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation error:nil];
    });
}
- (void)close {
    [NSNotificationCenter.defaultCenter removeObserver:self];
    [self pause];
    if (self.full) [self.screen dismissViewControllerAnimated:NO completion:nil];
    [self.screen willMoveToParentViewController:nil];
    [self.frame removeFromSuperview];
    [self.screen removeFromParentViewController];
    if (self.alias) [NSFileManager.defaultManager removeItemAtURL:self.alias error:nil];
}
- (void)scroll:(UIPanGestureRecognizer *)pan {
    id<T3ClipScrollHost> host = (id<T3ClipScrollHost>)self.frame.superview;
    if ([(id)host respondsToSelector:@selector(handleScroll:)]) [host handleScroll:pan];
}
- (BOOL)gestureRecognizerShouldBegin:(UIPanGestureRecognizer *)pan {
    CGPoint velocity = [pan velocityInView:pan.view];
    return fabs(velocity.y) >= fabs(velocity.x);
}
- (void)playerViewController:(AVPlayerViewController *)screen
    willBeginFullScreenPresentationWithAnimationCoordinator:(id<UIViewControllerTransitionCoordinator>)coordinator {
    self.full = YES;
}
- (void)playerViewController:(AVPlayerViewController *)screen
    willEndFullScreenPresentationWithAnimationCoordinator:(id<UIViewControllerTransitionCoordinator>)coordinator {
    BOOL playing = self.player.timeControlStatus != AVPlayerTimeControlStatusPaused;
    [coordinator animateAlongsideTransition:nil completion:^(id<UIViewControllerTransitionCoordinatorContext> done) {
        if (done.isCancelled) return;
        self.full = NO;
        // UIKit pauses a player that shrinks back into its page.
        if (playing) [self.player play];
    }];
}
@end

static NSString *text(const uint8_t *bytes, size_t length) {
    return [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding];
}

void *t3_clip_open(const uint8_t *source, size_t length, const uint8_t *extension, size_t extensionLength) {
    NSString *place = text(source, length);
    NSString *kind = text(extension, extensionLength);
    if (!place.length) return NULL;
    T3Clip *clip = [T3Clip new];
    NSURL *url;
    if ([place hasPrefix:@"/"]) {
        url = [NSURL fileURLWithPath:place];
        // AVFoundation tells the format of a file by its extension, which a download does not have.
        NSURL *alias = kind.length ? [url URLByAppendingPathExtension:kind] : nil;
        if (alias && ([NSFileManager.defaultManager fileExistsAtPath:alias.path] ||
                      [NSFileManager.defaultManager linkItemAtURL:url toURL:alias error:nil])) {
            clip.alias = alias;
            url = alias;
        }
    } else {
        url = [NSURL URLWithString:place];
    }
    if (!url) return NULL;
    clip.player = [AVPlayer playerWithURL:url];
    clip.player.actionAtItemEnd = AVPlayerActionAtItemEndPause;
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center addObserver:clip selector:@selector(finished:)
        name:AVPlayerItemDidPlayToEndTimeNotification object:clip.player.currentItem];
    [center addObserver:clip selector:@selector(background:)
        name:UIApplicationDidEnterBackgroundNotification object:nil];
    [clip play];
    return (__bridge_retained void *)clip;
}

void t3_clip_play(void *handle, bool play) {
    T3Clip *clip = (__bridge T3Clip *)handle;
    if (play) [clip play];
    else [clip pause];
}

/// 0 stands still, 1 plays, 2 cannot be played. `times` gets the position and the length.
int t3_clip_state(void *handle, double *times) {
    T3Clip *clip = (__bridge T3Clip *)handle;
    AVPlayerItem *item = clip.player.currentItem;
    double length = CMTimeGetSeconds(item.duration);
    double position = CMTimeGetSeconds(clip.player.currentTime);
    times[1] = isfinite(length) && length > 0 ? length : 0;
    times[0] = clip.ended ? times[1] : isfinite(position) && position > 0 ? position : 0;
    if (item.status == AVPlayerItemStatusFailed) return 2;
    return clip.player.timeControlStatus == AVPlayerTimeControlStatusPaused ? 0 : 1;
}

void t3_clip_show(void *handle, UIView *host, const float *r, float radius) {
    T3Clip *clip = (__bridge T3Clip *)handle;
    if (!clip.screen) {
        clip.screen = [AVPlayerViewController new];
        clip.screen.player = clip.player;
        clip.screen.delegate = clip;
        clip.screen.updatesNowPlayingInfoCenter = NO;
        clip.screen.view.layer.cornerCurve = kCACornerCurveContinuous;
        clip.screen.view.clipsToBounds = YES;
        clip.frame = [UIView new];
        clip.frame.clipsToBounds = YES;
        UIPanGestureRecognizer *pan = [[UIPanGestureRecognizer alloc] initWithTarget:clip action:@selector(scroll:)];
        pan.maximumNumberOfTouches = 1;
        pan.delegate = clip;
        [clip.frame addGestureRecognizer:pan];
    }
    clip.painted = YES;
    if (clip.full) return;
    if (clip.frame.superview != host) {
        UIViewController *root = host.window.rootViewController;
        if (root && clip.screen.parentViewController != root) [root addChildViewController:clip.screen];
        [clip.frame addSubview:clip.screen.view];
        [host insertSubview:clip.frame atIndex:0];
        if (root) [clip.screen didMoveToParentViewController:root];
    }
    [UIView performWithoutAnimation:^{
        clip.screen.view.layer.cornerRadius = radius;
        clip.frame.frame = CGRectMake(r[4], r[5], r[6], r[7]);
        clip.screen.view.frame = CGRectMake(r[0] - r[4], r[1] - r[5], r[2], r[3]);
    }];
}

void t3_clip_end_frame(void *handle) {
    T3Clip *clip = (__bridge T3Clip *)handle;
    if (!clip.painted && !clip.full && clip.frame.superview) {
        [clip pause];
        [clip.frame removeFromSuperview];
    }
    clip.painted = NO;
}

void t3_clip_close(void *handle) {
    [(__bridge_transfer T3Clip *)handle close];
}
