#import <AVFoundation/AVFoundation.h>
#import <UIKit/UIKit.h>

typedef void (*T3QRFinish)(void *context, int status, const char *utf8);
enum { T3QRScanned, T3QRCancelled, T3QRDenied, T3QRUnavailable };

@interface T3QRScanner : UIViewController <AVCaptureMetadataOutputObjectsDelegate>
@property(nonatomic) void *context;
@property(nonatomic) T3QRFinish finish;
@end

@implementation T3QRScanner {
    dispatch_queue_t _cameraQueue;
    AVCaptureVideoPreviewLayer *_preview;
}

- (void)viewDidLoad {
    [super viewDidLoad];
    _cameraQueue = dispatch_queue_create("t3.qr.camera", DISPATCH_QUEUE_SERIAL);
    self.view.backgroundColor = UIColor.blackColor;
    _preview = [AVCaptureVideoPreviewLayer layer];
    _preview.videoGravity = AVLayerVideoGravityResizeAspectFill;
    [self.view.layer addSublayer:_preview];

    UILabel *instruction = [UILabel new];
    instruction.text = @"Point your camera at the T3 Code pairing QR code.";
    instruction.textColor = UIColor.whiteColor;
    instruction.font = [UIFont preferredFontForTextStyle:UIFontTextStyleHeadline];
    instruction.adjustsFontForContentSizeCategory = YES;
    instruction.textAlignment = NSTextAlignmentCenter;
    instruction.numberOfLines = 0;

    UIButton *cancel = [UIButton buttonWithType:UIButtonTypeSystem];
    UIButtonConfiguration *style = [UIButtonConfiguration filledButtonConfiguration];
    style.title = @"Cancel";
    style.buttonSize = UIButtonConfigurationSizeLarge;
    cancel.configuration = style;
    [cancel addTarget:self action:@selector(cancel) forControlEvents:UIControlEventTouchUpInside];

    UIStackView *controls = [[UIStackView alloc] initWithArrangedSubviews:@[instruction, cancel]];
    controls.axis = UILayoutConstraintAxisVertical;
    controls.spacing = 16;
    controls.layoutMarginsRelativeArrangement = YES;
    controls.layoutMargins = UIEdgeInsetsMake(16, 16, 16, 16);
    controls.backgroundColor = [UIColor colorWithWhite:0 alpha:0.75];
    controls.layer.cornerRadius = 20;
    controls.translatesAutoresizingMaskIntoConstraints = NO;
    [self.view addSubview:controls];
    UILayoutGuide *safe = self.view.safeAreaLayoutGuide;
    [NSLayoutConstraint activateConstraints:@[
        [controls.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor constant:16],
        [controls.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor constant:-16],
        [controls.bottomAnchor constraintEqualToAnchor:safe.bottomAnchor constant:-16],
    ]];
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(backgrounded:)
        name:UIApplicationDidEnterBackgroundNotification object:nil];
}

- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    _preview.frame = self.view.bounds;
}

- (void)requestCamera {
    if (!self.finish) return;
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL granted) {
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!self.finish) return;
            if (!granted) {
                [self complete:T3QRDenied payload:nil];
                return;
            }
            dispatch_async(self->_cameraQueue, ^{
                AVCaptureSession *session = [self makeSession];
                dispatch_async(dispatch_get_main_queue(), ^{
                    [self showSession:session];
                });
            });
        });
    }];
}

- (AVCaptureSession *)makeSession {
    AVCaptureDevice *camera = [AVCaptureDevice defaultDeviceWithDeviceType:AVCaptureDeviceTypeBuiltInWideAngleCamera
                                                                mediaType:AVMediaTypeVideo
                                                                 position:AVCaptureDevicePositionBack];
    if (!camera) return nil;
    AVCaptureDeviceInput *input = [AVCaptureDeviceInput deviceInputWithDevice:camera error:nil];
    AVCaptureSession *session = [AVCaptureSession new];
    if (!input || ![session canAddInput:input]) return nil;
    [session addInput:input];
    AVCaptureMetadataOutput *output = [AVCaptureMetadataOutput new];
    if (![session canAddOutput:output]) return nil;
    [session addOutput:output];
    if (![output.availableMetadataObjectTypes containsObject:AVMetadataObjectTypeQRCode]) return nil;
    output.metadataObjectTypes = @[AVMetadataObjectTypeQRCode];
    [output setMetadataObjectsDelegate:self queue:dispatch_get_main_queue()];
    return session;
}

- (void)showSession:(AVCaptureSession *)session {
    if (!self.finish) return;
    if (!session) {
        [self complete:T3QRUnavailable payload:nil];
        return;
    }
    _preview.session = session;
    for (NSString *event in @[AVCaptureSessionRuntimeErrorNotification, AVCaptureSessionWasInterruptedNotification]) {
        [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(interrupted:)
                                                   name:event object:session];
    }
    dispatch_async(_cameraQueue, ^{
        [session startRunning];
    });
}

- (void)captureOutput:(AVCaptureOutput *)output
    didOutputMetadataObjects:(NSArray<AVMetadataObject *> *)objects
             fromConnection:(AVCaptureConnection *)connection {
    for (AVMetadataObject *object in objects) {
        if (![object isKindOfClass:AVMetadataMachineReadableCodeObject.class]) continue;
        NSString *value = ((AVMetadataMachineReadableCodeObject *)object).stringValue;
        const char *utf8 = value.UTF8String;
        if (!utf8 || strlen(utf8) != [value lengthOfBytesUsingEncoding:NSUTF8StringEncoding]) {
            value = @"";
        }
        [self complete:T3QRScanned payload:value];
        return;
    }
}

- (void)interrupted:(NSNotification *)notification {
    dispatch_async(dispatch_get_main_queue(), ^{
        [self complete:T3QRUnavailable payload:nil];
    });
}

- (void)backgrounded:(NSNotification *)notification {
    [self cancel];
}

- (void)cancel {
    [self complete:T3QRCancelled payload:nil];
}

- (void)viewDidDisappear:(BOOL)animated {
    [super viewDidDisappear:animated];
    [self cancel];
}

- (void)complete:(int)status payload:(NSString *)payload {
    T3QRFinish finish = self.finish;
    if (!finish) return;
    self.finish = NULL;
    [NSNotificationCenter.defaultCenter removeObserver:self];
    AVCaptureSession *session = _preview.session;
    void (^deliver)(void) = ^{ finish(self.context, status, payload.UTF8String); };
    void (^stop)(void) = ^{
        if (!session) {
            deliver();
            return;
        }
        dispatch_async(self->_cameraQueue, ^{
            AVCaptureMetadataOutput *output = (AVCaptureMetadataOutput *)session.outputs.firstObject;
            [output setMetadataObjectsDelegate:nil queue:NULL];
            [session stopRunning];
            dispatch_async(dispatch_get_main_queue(), deliver);
        });
    };
    if (self.presentingViewController && !self.isBeingDismissed) {
        [self dismissViewControllerAnimated:NO completion:stop];
    } else {
        stop();
    }
}
@end

static void presentScanner(void *context, T3QRFinish finish) {
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (scene.activationState != UISceneActivationStateForegroundActive ||
            ![scene isKindOfClass:UIWindowScene.class]) continue;
        UIViewController *root = ((UIWindowScene *)scene).keyWindow.rootViewController;
        if (!root.viewIfLoaded.window || root.presentedViewController) continue;
        T3QRScanner *scanner = [T3QRScanner new];
        scanner.modalPresentationStyle = UIModalPresentationFullScreen;
        scanner.context = context;
        scanner.finish = finish;
        [root presentViewController:scanner animated:NO completion:^{
            [scanner requestCamera];
        }];
        if (!scanner.presentingViewController) [scanner complete:T3QRUnavailable payload:nil];
        return;
    }
    finish(context, T3QRUnavailable, NULL);
}

void t3_scan_qr(void *context, T3QRFinish finish) {
    // Present after GPUI finishes dispatching the tap and dismissing the keyboard.
    dispatch_async(dispatch_get_main_queue(), ^{
        presentScanner(context, finish);
    });
}
