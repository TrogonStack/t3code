#import <AVFoundation/AVFoundation.h>
#import <MediaPlayer/MediaPlayer.h>
#import <UIKit/UIKit.h>

static NSUInteger soundTurn;

void T3TakeSound(void) {
    soundTurn++;
    AVAudioSession *session = AVAudioSession.sharedInstance;
    [session setCategory:AVAudioSessionCategoryPlayback error:nil];
    [session setActive:YES error:nil];
}

/// Gives the sound back to other apps, unless this one plays or records again by then.
void T3LeaveSound(void) {
    NSUInteger turn = soundTurn;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        __block BOOL idle = NO;
        dispatch_sync(dispatch_get_main_queue(), ^{ idle = turn == soundTurn; });
        AVAudioSession *session = AVAudioSession.sharedInstance;
        if (!idle || ![session.category isEqualToString:AVAudioSessionCategoryPlayback]) return;
        // This can wait for the audio hardware, so it stays off the main thread.
        [session setActive:NO withOptions:AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation error:nil];
    });
}

@interface T3Voice : NSObject <AVSpeechSynthesizerDelegate>
@property(nonatomic, strong) AVPlayer *player;
@property(nonatomic, strong) AVSpeechSynthesizer *speaker;
@property(nonatomic, strong) AVSpeechUtterance *words;
@property(nonatomic, copy) NSString *artist;
@property(nonatomic) BOOL background, begun, plays, ended, interrupted;
@property(nonatomic) float rate;
@property(nonatomic) NSUInteger spoken;
@property(nonatomic, strong) id resume, stop;
@end

@implementation T3Voice
- (void)watch {
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center addObserver:self selector:@selector(leaving:)
        name:UIApplicationWillResignActiveNotification object:nil];
    [center addObserver:self selector:@selector(interruption:)
        name:AVAudioSessionInterruptionNotification object:nil];
    if (self.player)
        [center addObserver:self selector:@selector(finished:)
            name:AVPlayerItemDidPlayToEndTimeNotification object:self.player.currentItem];
}
- (void)finished:(NSNotification *)note {
    dispatch_async(dispatch_get_main_queue(), ^{ self.ended = YES; });
}
- (void)leaving:(NSNotification *)note {
    if (!self.background) [self pause];
}
- (void)interruption:(NSNotification *)note {
    NSDictionary *info = note.userInfo;
    BOOL began = [info[AVAudioSessionInterruptionTypeKey] unsignedIntegerValue] == AVAudioSessionInterruptionTypeBegan;
    BOOL resume = [info[AVAudioSessionInterruptionOptionKey] unsignedIntegerValue] &
        AVAudioSessionInterruptionOptionShouldResume;
    dispatch_async(dispatch_get_main_queue(), ^{
        if (began) {
            self.interrupted = self.plays;
            [self pause];
        } else if (self.interrupted) {
            self.interrupted = NO;
            if (resume && self.background) [self play];
        }
    });
}
- (void)play {
    if (!self.background && UIApplication.sharedApplication.applicationState != UIApplicationStateActive) return;
    T3TakeSound();
    self.plays = YES;
    if (self.player) {
        self.player.rate = self.rate;
        if (self.background) [self showControls];
    } else if (self.speaker.isPaused) {
        [self.speaker continueSpeaking];
    } else if (!self.begun) {
        self.begun = YES;
        [self.speaker speakUtterance:self.words];
    }
}
- (void)pause {
    if (!self.plays) return;
    self.plays = NO;
    [self.player pause];
    [self.speaker pauseSpeakingAtBoundary:AVSpeechBoundaryImmediate];
    if (!self.background) T3LeaveSound();
}
- (void)showControls {
    MPNowPlayingInfoCenter.defaultCenter.nowPlayingInfo = @{
        MPMediaItemPropertyTitle: @"T3 Code",
        MPMediaItemPropertyArtist: self.artist,
        MPNowPlayingInfoPropertyPlaybackRate: @(self.rate),
    };
    if (self.resume) return;
    MPRemoteCommandCenter *remote = MPRemoteCommandCenter.sharedCommandCenter;
    __weak T3Voice *voice = self;
    self.resume = [remote.playCommand addTargetWithHandler:^(MPRemoteCommandEvent *event) {
        [voice play];
        return MPRemoteCommandHandlerStatusSuccess;
    }];
    self.stop = [remote.pauseCommand addTargetWithHandler:^(MPRemoteCommandEvent *event) {
        [voice pause];
        return MPRemoteCommandHandlerStatusSuccess;
    }];
}
- (void)close {
    [NSNotificationCenter.defaultCenter removeObserver:self];
    self.plays = NO;
    [self.player pause];
    self.speaker.delegate = nil;
    [self.speaker stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
    if (self.resume) {
        MPRemoteCommandCenter *remote = MPRemoteCommandCenter.sharedCommandCenter;
        [remote.playCommand removeTarget:self.resume];
        [remote.pauseCommand removeTarget:self.stop];
        MPNowPlayingInfoCenter.defaultCenter.nowPlayingInfo = nil;
    }
    T3LeaveSound();
}
- (void)speechSynthesizer:(AVSpeechSynthesizer *)speaker
    willSpeakRangeOfSpeechString:(NSRange)range utterance:(AVSpeechUtterance *)words {
    dispatch_async(dispatch_get_main_queue(), ^{ self.spoken = range.location; });
}
- (void)speechSynthesizer:(AVSpeechSynthesizer *)speaker didFinishSpeechUtterance:(AVSpeechUtterance *)words {
    dispatch_async(dispatch_get_main_queue(), ^{ self.ended = YES; });
}
@end

static NSString *text(const uint8_t *bytes, size_t length) {
    return [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding];
}

/// Plays a sound of the environment, from its address or a file.
void *t3_voice_open(const uint8_t *source, size_t length, const uint8_t *artist, size_t artistLength,
    float rate, bool background) {
    NSString *place = text(source, length);
    NSURL *url = [place hasPrefix:@"/"] ? [NSURL fileURLWithPath:place] : [NSURL URLWithString:place ?: @""];
    if (!url) return NULL;
    T3Voice *voice = [T3Voice new];
    AVPlayerItem *item = [AVPlayerItem playerItemWithURL:url];
    item.audioTimePitchAlgorithm = AVAudioTimePitchAlgorithmTimeDomain;
    voice.player = [AVPlayer playerWithPlayerItem:item];
    voice.player.actionAtItemEnd = AVPlayerActionAtItemEndPause;
    voice.artist = text(artist, artistLength) ?: @"";
    voice.rate = rate;
    voice.background = background;
    [voice watch];
    return (__bridge_retained void *)voice;
}

/// Says `words` with a voice of the phone.
void *t3_voice_say(const uint8_t *words, size_t length, const uint8_t *name, size_t nameLength,
    float rate, bool background) {
    NSString *string = text(words, length);
    if (!string) return NULL;
    T3Voice *voice = [T3Voice new];
    voice.words = [AVSpeechUtterance speechUtteranceWithString:string];
    voice.words.rate = rate;
    NSString *identifier = text(name, nameLength);
    // A voice can be removed from the phone after it was chosen.
    if (identifier.length) voice.words.voice = [AVSpeechSynthesisVoice voiceWithIdentifier:identifier];
    voice.speaker = [AVSpeechSynthesizer new];
    voice.speaker.usesApplicationAudioSession = YES;
    voice.speaker.delegate = voice;
    voice.background = background;
    [voice watch];
    return (__bridge_retained void *)voice;
}

void t3_voice_play(void *handle, bool play) {
    T3Voice *voice = (__bridge T3Voice *)handle;
    voice.interrupted = NO;
    if (play) [voice play];
    else [voice pause];
}

/// 0 stands still, 1 plays, 2 cannot be played, 3 is over, 4 waits for sound. `at` gets the
/// seconds of a sound, or the UTF-16 offset of the word that the phone says.
int t3_voice_state(void *handle, double *at) {
    T3Voice *voice = (__bridge T3Voice *)handle;
    if (!voice.player) {
        *at = voice.spoken;
        return voice.ended ? 3 : voice.plays ? 1 : 0;
    }
    AVPlayer *player = voice.player;
    double seconds = CMTimeGetSeconds(player.currentTime);
    *at = isfinite(seconds) && seconds > 0 ? seconds : 0;
    if (player.currentItem.status == AVPlayerItemStatusFailed) return 2;
    if (voice.ended) return 3;
    if (!voice.plays) return 0;
    if (player.timeControlStatus == AVPlayerTimeControlStatusPlaying) return 1;
    // A route that goes away, such as a headset, pauses the player without a word.
    if (player.timeControlStatus == AVPlayerTimeControlStatusPaused) {
        double length = CMTimeGetSeconds(player.currentItem.duration);
        if (isfinite(length) && length > 0 && seconds >= length - 0.2) return 4;
        [voice pause];
        return 0;
    }
    return 4;
}

void t3_voice_seek(void *handle, double seconds) {
    T3Voice *voice = (__bridge T3Voice *)handle;
    voice.ended = NO;
    [voice.player seekToTime:CMTimeMakeWithSeconds(seconds, 1000)
        toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero];
}

void t3_voice_rate(void *handle, float rate) {
    T3Voice *voice = (__bridge T3Voice *)handle;
    voice.rate = rate;
    if (voice.plays) voice.player.rate = rate;
}

void t3_voice_close(void *handle) {
    [(__bridge_transfer T3Voice *)handle close];
}

void t3_voice_each(void *context, void (*found)(void *, const char *, const char *)) {
    for (AVSpeechSynthesisVoice *voice in AVSpeechSynthesisVoice.speechVoices) {
        NSString *name = [NSString stringWithFormat:@"%@ (%@)", voice.name, voice.language];
        found(context, voice.identifier.UTF8String, name.UTF8String);
    }
}
