#import <Photos/Photos.h>
#import <UIKit/UIKit.h>

// Releases the Rust sender exactly once, treating a dismissed alert as a cancellation.
@interface T3TextReply : NSObject
@property(nonatomic) void *context;
@property(nonatomic) void (*finish)(void *, const char *);
@end

@implementation T3TextReply
- (void)answer:(NSString *)text {
    if (!_finish) return;
    _finish(_context, text.UTF8String);
    _finish = NULL;
}
- (void)dealloc {
    if (_finish) _finish(_context, NULL);
}
@end

void t3_ask_text(UIView *host, const char *title, const char *message, const char *initial,
                 const char *cancel, const char *accept,
                 void *context, void (*finish)(void *, const char *)) {
    UIViewController *parent = host.window.rootViewController;
    if (!parent || parent.presentedViewController || !parent.view.window) {
        finish(context, NULL);
        return;
    }
    T3TextReply *reply = [T3TextReply new];
    reply.context = context;
    reply.finish = finish;
    UIAlertController *alert = [UIAlertController
        alertControllerWithTitle:[NSString stringWithUTF8String:title]
        message:[NSString stringWithUTF8String:message]
        preferredStyle:UIAlertControllerStyleAlert];
    NSString *text = [NSString stringWithUTF8String:initial];
    [alert addTextFieldWithConfigurationHandler:^(UITextField *field) { field.text = text; }];
    __weak UIAlertController *shown = alert;
    [alert addAction:[UIAlertAction actionWithTitle:[NSString stringWithUTF8String:cancel]
        style:UIAlertActionStyleCancel handler:^(__unused UIAlertAction *action) { [reply answer:nil]; }]];
    [alert addAction:[UIAlertAction actionWithTitle:[NSString stringWithUTF8String:accept]
        style:UIAlertActionStyleDefault handler:^(__unused UIAlertAction *action) {
            [reply answer:shown.textFields.firstObject.text ?: @""];
        }]];
    [parent presentViewController:alert animated:YES completion:nil];
}

// Calls `finish` once on the main queue, with NULL after the file is in the library.
void t3_save_to_photos(const char *path, const char *name, bool video,
                       void *context, void (*finish)(void *, const char *)) {
    void (^answer)(NSString *) = ^(NSString *failure) {
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!failure) {
                [[UINotificationFeedbackGenerator new] notificationOccurred:UINotificationFeedbackTypeSuccess];
            }
            finish(context, failure.UTF8String);
        });
    };
    NSURL *file = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
    PHAssetResourceCreationOptions *options = [PHAssetResourceCreationOptions new];
    options.originalFilename = [NSString stringWithUTF8String:name];
    PHAssetResourceType type = video ? PHAssetResourceTypeVideo : PHAssetResourceTypePhoto;
    [PHPhotoLibrary requestAuthorizationForAccessLevel:PHAccessLevelAddOnly handler:^(PHAuthorizationStatus status) {
        if (status != PHAuthorizationStatusAuthorized && status != PHAuthorizationStatusLimited) {
            answer(@"Allow T3 Code to add photos in Settings.");
            return;
        }
        [PHPhotoLibrary.sharedPhotoLibrary performChanges:^{
            [[PHAssetCreationRequest creationRequestForAsset] addResourceWithType:type fileURL:file options:options];
        } completionHandler:^(BOOL saved, NSError *failure) {
            answer(saved ? nil : failure.localizedDescription ?: @"");
        }];
    }];
}
