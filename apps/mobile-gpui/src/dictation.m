#import <AVFoundation/AVFoundation.h>
#import <Speech/Speech.h>
#import <UIKit/UIKit.h>
#include <stdatomic.h>
#include <math.h>

// The tap can outlive cancellation. Only share a scalar with the UI, never the session.
@interface T3Meter : NSObject {
@public
    _Atomic(float) amplitude;
}
@end
@implementation T3Meter
@end

typedef void (*T3DictationCallback)(void *context, int status, const char *text);
enum {
    T3Recording, T3Transcript, T3SpeechDenied, T3MicDenied, T3LocalUnavailable,
    T3MicUnavailable, T3Interrupted, T3NoSpeech
};

@interface T3Dictation : NSObject
@property(nonatomic, strong) T3Meter *meter;
- (void)start:(void *)context callback:(T3DictationCallback)callback;
- (void)finish;
- (void)cancel;
@end

@implementation T3Dictation {
    void *_context;
    T3DictationCallback _callback;
    SFSpeechRecognizer *_recognizer;
    SFSpeechAudioBufferRecognitionRequest *_request;
    SFSpeechRecognitionTask *_task;
    AVAudioEngine *_engine;
    BOOL _active;
    BOOL _tapped;
}

- (void)stopMicrophone {
    [_engine stop];
    if (_tapped) {
        [_engine.inputNode removeTapOnBus:0];
        _tapped = NO;
    }
    _engine = nil;
    if (_active) {
        [AVAudioSession.sharedInstance setActive:NO
            withOptions:AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation error:nil];
        _active = NO;
    }
}

- (void)cancel {
    _callback = NULL;
    [NSNotificationCenter.defaultCenter removeObserver:self];
    [self stopMicrophone];
    [_task cancel];
    _task = nil;
    _request = nil;
    _recognizer = nil;
}

- (void)complete:(int)status text:(NSString *)text {
    T3DictationCallback callback = _callback;
    if (!callback) return;
    [self cancel];
    callback(_context, status, text.UTF8String);
}

- (void)interrupted:(NSNotification *)notification {
    if (NSThread.isMainThread) {
        [self complete:T3Interrupted text:nil];
    } else {
        dispatch_async(dispatch_get_main_queue(), ^{
            [self complete:T3Interrupted text:nil];
        });
    }
}

- (void)finish {
    if (!_callback || !_engine) return;
    // Releasing the audio route can produce a configuration change while Speech finalizes.
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center removeObserver:self name:AVAudioEngineConfigurationChangeNotification object:_engine];
    [center removeObserver:self name:AVAudioSessionInterruptionNotification object:nil];
    [self stopMicrophone];
    [_request endAudio];
    // A missing final recognition result must not block the editor indefinitely.
    __weak T3Dictation *weakSelf = self;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
        [weakSelf complete:T3NoSpeech text:nil];
    });
}

- (BOOL)startMicrophone {
    AVAudioSession *audio = AVAudioSession.sharedInstance;
    if (![audio setCategory:AVAudioSessionCategoryRecord mode:AVAudioSessionModeMeasurement
            options:AVAudioSessionCategoryOptionAllowBluetoothHFP error:nil] ||
        ![audio setActive:YES error:nil]) return NO;
    _active = YES;
    _engine = [AVAudioEngine new];
    AVAudioInputNode *input = _engine.inputNode;
    AVAudioFormat *format = [input outputFormatForBus:0];
    if (!format.channelCount || format.sampleRate <= 0) return NO;

    SFSpeechAudioBufferRecognitionRequest *request = _request;
    T3Meter *meter = self.meter = [T3Meter new];
    AVAudioNodeTapBlock tap = ^(AVAudioPCMBuffer *buffer, __unused AVAudioTime *time) {
        [request appendAudioPCMBuffer:buffer];
        if (!buffer.floatChannelData || !buffer.frameLength) return;
        const float *samples = buffer.floatChannelData[0];
        const NSUInteger stride = buffer.stride;
        float power = 0;
        for (NSUInteger i = 0; i < buffer.frameLength; i++) {
            float sample = samples[i * stride];
            power += sample * sample;
        }
        atomic_store_explicit(&meter->amplitude, sqrtf(power / buffer.frameLength), memory_order_relaxed);
    };
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 270000
    if (@available(iOS 27, *)) {
        if (![input installTapOnBus:0 bufferSize:1024 format:format error:nil block:tap]) return NO;
    } else
#endif
    {
        [input installTapOnBus:0 bufferSize:1024 format:format block:tap];
    }
    _tapped = YES;
    [_engine prepare];
    return [_engine startAndReturnError:nil];
}

- (void)record {
    if (!_callback) return;
    // Speech can ignore requiresOnDeviceRecognition for an unsupported locale.
    if (!_recognizer.supportsOnDeviceRecognition || !_recognizer.available) {
        [self complete:T3LocalUnavailable text:nil];
        return;
    }
    _request = [SFSpeechAudioBufferRecognitionRequest new];
    _request.requiresOnDeviceRecognition = YES;
    _request.shouldReportPartialResults = NO;
    _request.taskHint = SFSpeechRecognitionTaskHintDictation;
    __weak T3Dictation *weakSelf = self;
    _task = [_recognizer recognitionTaskWithRequest:_request
        resultHandler:^(SFSpeechRecognitionResult *result, NSError *error) {
            if (!result.isFinal && !error) return;
            NSString *text = result.isFinal ? result.bestTranscription.formattedString : nil;
            dispatch_async(dispatch_get_main_queue(), ^{
                [weakSelf complete:text.length ? T3Transcript : T3NoSpeech text:text];
            });
        }];
    if (!_task || ![self startMicrophone]) {
        [self complete:T3MicUnavailable text:nil];
        return;
    }
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center addObserver:self selector:@selector(interrupted:) name:AVAudioSessionInterruptionNotification object:nil];
    [center addObserver:self selector:@selector(interrupted:) name:AVAudioEngineConfigurationChangeNotification object:_engine];
    _callback(_context, T3Recording, NULL);
}

- (void)start:(void *)context callback:(T3DictationCallback)callback {
    _context = context;
    _callback = callback;
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(interrupted:)
        name:UIApplicationDidEnterBackgroundNotification object:nil];
    _recognizer = [SFSpeechRecognizer new];
    if (!_recognizer.supportsOnDeviceRecognition) {
        [self complete:T3LocalUnavailable text:nil];
        return;
    }
    [SFSpeechRecognizer requestAuthorization:^(SFSpeechRecognizerAuthorizationStatus status) {
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!self->_callback) return;
            if (status != SFSpeechRecognizerAuthorizationStatusAuthorized) {
                [self complete:T3SpeechDenied text:nil];
                return;
            }
            [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) {
                dispatch_async(dispatch_get_main_queue(), ^{
                    if (granted) [self record];
                    else [self complete:T3MicDenied text:nil];
                });
            }];
        });
    }];
}
@end

bool t3_dictation_available(void) {
    static bool available;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        available = [SFSpeechRecognizer new].supportsOnDeviceRecognition;
    });
    return available;
}

void *t3_dictation_start(void *context, T3DictationCallback callback) {
    T3Dictation *session = [T3Dictation new];
    [session start:context callback:callback];
    return (__bridge_retained void *)session;
}

void t3_dictation_finish(void *session) {
    [(__bridge T3Dictation *)session finish];
}

float t3_dictation_amplitude(void *session) {
    T3Meter *meter = [(__bridge T3Dictation *)session meter];
    return meter ? atomic_load_explicit(&meter->amplitude, memory_order_relaxed) : 0;
}

void t3_dictation_cancel(void *session) {
    [(__bridge_transfer T3Dictation *)session cancel];
}
