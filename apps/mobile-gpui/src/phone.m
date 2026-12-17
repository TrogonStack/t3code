#import <Foundation/Foundation.h>
#import <UIKit/UIKit.h>
#import <UserNotifications/UserNotifications.h>

bool t3_reduce_motion(void) {
    return UIAccessibilityIsReduceMotionEnabled();
}

// The window can go away without a button being pressed. Release the Rust
// sender exactly once, treating a dismissed alert as a cancellation.
@interface T3Confirmation : NSObject
@property(nonatomic) void *context;
@property(nonatomic) void (*finish)(void *, bool);
@end

@implementation T3Confirmation
- (void)answer:(bool)accepted {
    if (!_finish) return;
    _finish(_context, accepted);
    _finish = NULL;
}
- (void)dealloc {
    if (_finish) _finish(_context, false);
}
@end

void t3_confirm(UIView *host, const char *title, const char *message,
                const char *cancel, const char *accept,
                void *context, void (*finish)(void *, bool)) {
    UIViewController *parent = host.window.rootViewController;
    if (!parent || parent.presentedViewController || !parent.view.window) {
        finish(context, false);
        return;
    }
    T3Confirmation *reply = [T3Confirmation new];
    reply.context = context;
    reply.finish = finish;
    UIAlertController *alert = [UIAlertController
        alertControllerWithTitle:[NSString stringWithUTF8String:title]
        message:[NSString stringWithUTF8String:message]
        preferredStyle:UIAlertControllerStyleAlert];
    [alert addAction:[UIAlertAction actionWithTitle:[NSString stringWithUTF8String:cancel]
        style:UIAlertActionStyleCancel handler:^(__unused UIAlertAction *action) { [reply answer:false]; }]];
    [alert addAction:[UIAlertAction actionWithTitle:[NSString stringWithUTF8String:accept]
        style:UIAlertActionStyleDefault handler:^(__unused UIAlertAction *action) { [reply answer:true]; }]];
    [parent presentViewController:alert animated:YES completion:nil];
}

// GPUI draws the raster in its scrolling layer. No UIKit subview has to follow a recycled row.
bool t3_system_symbol(const char *name, float size, bool semibold, uint32_t rgb,
                      void *context, void (*callback)(void *, const uint8_t *, size_t)) {
    UIImageSymbolConfiguration *config = [UIImageSymbolConfiguration configurationWithPointSize:size
        weight:semibold ? UIImageSymbolWeightSemibold : UIImageSymbolWeightRegular];
    UIImage *symbol = [UIImage systemImageNamed:[NSString stringWithUTF8String:name] withConfiguration:config];
    if (!symbol) return false;
    UIColor *color = [UIColor colorWithRed:((rgb >> 16) & 255) / 255.0
                                    green:((rgb >> 8) & 255) / 255.0
                                     blue:(rgb & 255) / 255.0 alpha:1];
    UIGraphicsImageRenderer *renderer = [[UIGraphicsImageRenderer alloc] initWithSize:symbol.size];
    NSData *png = [renderer PNGDataWithActions:^(__unused UIGraphicsImageRendererContext *ctx) {
        [[symbol imageWithTintColor:color renderingMode:UIImageRenderingModeAlwaysOriginal]
            drawAtPoint:CGPointZero];
    }];
    if (!png.length) return false;
    callback(context, png.bytes, png.length);
    return true;
}

const char *t3_language(void) {
    NSString *tag = NSLocale.preferredLanguages.firstObject;
    NSString *language = [tag componentsSeparatedByString:@"-"].firstObject;
    if ([language isEqualToString:@"pt"]) return "pt-BR";
    for (NSString *code in @[@"es", @"zh", @"fr", @"de", @"ja", @"ko", @"pl", @"ru", @"sv"]) {
        if ([language isEqualToString:code]) return code.UTF8String;
    }
    return "en";
}

void t3_authorize_notifications(void *context, void (*finish)(void *, bool)) {
    [UNUserNotificationCenter.currentNotificationCenter
        requestAuthorizationWithOptions:UNAuthorizationOptionAlert | UNAuthorizationOptionSound
        completionHandler:^(BOOL allowed, NSError *error) { finish(context, allowed && !error); }];
}

@interface T3ActivityAlerts : NSObject <UNUserNotificationCenterDelegate>
@end

@implementation T3ActivityAlerts
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions))complete {
    complete(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionSound);
}
@end

void t3_activity_alert(void) {
    // iOS hides foreground alerts by default. The center holds its delegate weakly.
    static T3ActivityAlerts *alerts;
    UNUserNotificationCenter *center = UNUserNotificationCenter.currentNotificationCenter;
    if (!center.delegate) {
        if (!alerts) alerts = [T3ActivityAlerts new];
        center.delegate = alerts;
    }
    UNMutableNotificationContent *content = [UNMutableNotificationContent new];
    content.title = @"T3 Code";
    content.body = @"A thread finished or needs your attention.";
    content.sound = UNNotificationSound.defaultSound;
    UNNotificationRequest *request = [UNNotificationRequest requestWithIdentifier:NSUUID.UUID.UUIDString
                                                                       content:content trigger:nil];
    [center addNotificationRequest:request withCompletionHandler:nil];
}
