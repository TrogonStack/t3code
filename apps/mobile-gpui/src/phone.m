#import <Foundation/Foundation.h>
#import <UIKit/UIKit.h>
#import <UserNotifications/UserNotifications.h>

bool t3_reduce_motion(void) {
    return UIAccessibilityIsReduceMotionEnabled();
}

bool t3_twelve_hour(void) {
    NSString *hour = [NSDateFormatter dateFormatFromTemplate:@"j" options:0 locale:NSLocale.currentLocale];
    return [hour containsString:@"a"];
}

const char *t3_day_pattern(bool year) {
    NSString *pattern = [NSDateFormatter dateFormatFromTemplate:year ? @"yMd" : @"Md" options:0 locale:NSLocale.currentLocale];
    return pattern.UTF8String;
}

void t3_selection_tick(void) {
    if (!NSThread.isMainThread || UIApplication.sharedApplication.applicationState != UIApplicationStateActive) return;
    static UISelectionFeedbackGenerator *feedback;
    if (!feedback) feedback = [UISelectionFeedbackGenerator new];
    [feedback selectionChanged];
}

void t3_outcome(bool success) {
    if (!NSThread.isMainThread || UIApplication.sharedApplication.applicationState != UIApplicationStateActive) return;
    static UINotificationFeedbackGenerator *feedback;
    if (!feedback) feedback = [UINotificationFeedbackGenerator new];
    [feedback notificationOccurred:success ? UINotificationFeedbackTypeSuccess : UINotificationFeedbackTypeError];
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
                const char *cancel, const char *accept, bool danger,
                void *context, void (*finish)(void *, bool)) {
    UIViewController *parent = host.window.rootViewController;
    while (!*cancel && parent.presentedViewController) parent = parent.presentedViewController;
    if (!parent || parent.presentedViewController || !parent.view.window) {
        finish(context, false);
        return;
    }
    T3Confirmation *reply = [T3Confirmation new];
    reply.context = context;
    reply.finish = finish;
    UIAlertController *alert = [UIAlertController
        alertControllerWithTitle:[NSString stringWithUTF8String:title]
        message:*message ? [NSString stringWithUTF8String:message] : nil
        preferredStyle:UIAlertControllerStyleAlert];
    if (*cancel) {
        [alert addAction:[UIAlertAction actionWithTitle:[NSString stringWithUTF8String:cancel]
            style:UIAlertActionStyleCancel handler:^(__unused UIAlertAction *action) { [reply answer:false]; }]];
    }
    [alert addAction:[UIAlertAction actionWithTitle:[NSString stringWithUTF8String:accept]
        style:danger ? UIAlertActionStyleDestructive : UIAlertActionStyleDefault handler:^(__unused UIAlertAction *action) { [reply answer:true]; }]];
    [parent presentViewController:alert animated:YES completion:nil];
}

void t3_open_link(const char *text, void *context, void (*finish)(void *, bool)) {
    NSString *string = [NSString stringWithUTF8String:text];
    NSURL *url = string ? [NSURL URLWithString:string] : nil;
    if (!url) {
        finish(context, false);
        return;
    }
    [UIApplication.sharedApplication openURL:url options:@{} completionHandler:^(BOOL opened) {
        dispatch_async(dispatch_get_main_queue(), ^{ finish(context, opened); });
    }];
}

void t3_share(UIView *host, const char *text) {
    UIViewController *parent = host.window.rootViewController;
    NSString *message = [NSString stringWithUTF8String:text];
    if (!message || !parent.view.window || parent.presentedViewController) return;
    NSCharacterSet *space = NSCharacterSet.whitespaceAndNewlineCharacterSet;
    BOOL bare = [message hasPrefix:@"https://"] && [message rangeOfCharacterFromSet:space].location == NSNotFound;
    NSURL *link = bare ? [NSURL URLWithString:message] : nil;
    UIActivityViewController *sheet = [[UIActivityViewController alloc]
        initWithActivityItems:@[link ?: message] applicationActivities:nil];
    sheet.popoverPresentationController.sourceView = parent.view;
    [parent presentViewController:sheet animated:YES completion:nil];
}

// GPUI ignores a PNG's color profile, so a Display P3 raster would show the wrong colors.
static UIGraphicsImageRendererFormat *T3PlainFormat(void) {
    UIGraphicsImageRendererFormat *format = [UIGraphicsImageRendererFormat preferredFormat];
    format.preferredRange = UIGraphicsImageRendererFormatRangeStandard;
    return format;
}

// GPUI draws the raster in its scrolling layer. No UIKit subview has to follow a recycled row.
bool t3_system_symbol(const char *name, float size, bool semibold, uint32_t rgb,
                      void *context, void (*callback)(void *, const uint8_t *, size_t)) {
    // The original app shows a 14 pt symbol scaled into a square image view, which also centers it.
    UIImageSymbolConfiguration *config = [UIImageSymbolConfiguration configurationWithPointSize:UIFont.systemFontSize
        weight:semibold ? UIImageSymbolWeightSemibold : UIImageSymbolWeightRegular];
    UIImage *symbol = [UIImage systemImageNamed:[NSString stringWithUTF8String:name] withConfiguration:config];
    if (!symbol) return false;
    UIColor *color = [UIColor colorWithRed:((rgb >> 16) & 255) / 255.0
                                    green:((rgb >> 8) & 255) / 255.0
                                     blue:(rgb & 255) / 255.0 alpha:1];
    UIImageView *view = [[UIImageView alloc] initWithFrame:CGRectMake(0, 0, size, size)];
    view.contentMode = UIViewContentModeScaleAspectFit;
    view.image = [symbol imageWithTintColor:color renderingMode:UIImageRenderingModeAlwaysOriginal];
    [view layoutIfNeeded];
    UIGraphicsImageRenderer *renderer = [[UIGraphicsImageRenderer alloc] initWithSize:view.bounds.size format:T3PlainFormat()];
    NSData *png = [renderer PNGDataWithActions:^(UIGraphicsImageRendererContext *ctx) {
        [view.layer renderInContext:ctx.CGContext];
    }];
    if (!png.length) return false;
    callback(context, png.bytes, png.length);
    return true;
}

void t3_switch_image(bool on, uint32_t rgb, void *context,
                     void (*callback)(void *, const uint8_t *, size_t, float, float)) {
    if (!NSThread.isMainThread) return;
    UISwitch *control = [[UISwitch alloc] initWithFrame:CGRectZero];
    control.onTintColor = [UIColor colorWithRed:((rgb >> 16) & 255) / 255.0
                                         green:((rgb >> 8) & 255) / 255.0
                                          blue:(rgb & 255) / 255.0 alpha:1];
    [control setOn:on animated:NO];
    [control sizeToFit];
    [control layoutIfNeeded];
    CGSize size = control.bounds.size;
    if (size.width <= 0 || size.height <= 0) return;

    UIGraphicsImageRenderer *renderer = [[UIGraphicsImageRenderer alloc] initWithSize:size format:T3PlainFormat()];
    __block BOOL complete = NO;
    NSData *png = [renderer PNGDataWithActions:^(__unused UIGraphicsImageRendererContext *ctx) {
        complete = [control drawViewHierarchyInRect:control.bounds afterScreenUpdates:YES];
    }];
    if (complete && png.length) callback(context, png.bytes, png.length, size.width, size.height);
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

const char *t3_app_version(void) {
    static NSString *label;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        NSBundle *app = NSBundle.mainBundle;
        NSString *version = [app objectForInfoDictionaryKey:@"CFBundleShortVersionString"];
        NSString *build = [app objectForInfoDictionaryKey:@"CFBundleVersion"];
        label = build.length ? [NSString stringWithFormat:@"%@ (%@)", version ?: @"?", build] : version;
    });
    return label.UTF8String;
}

#import <SafariServices/SafariServices.h>

void t3_present_legal(UIView *host) {
    UIViewController *parent = host.window.rootViewController;
    if (!parent.view.window || parent.presentedViewController) return;
    NSURL *url = [NSURL URLWithString:@"https://t3.codes/legal"];
    SFSafariViewController *controller = [[SFSafariViewController alloc] initWithURL:url];
    controller.modalPresentationStyle = UIModalPresentationFullScreen;
    [parent presentViewController:controller animated:YES completion:nil];
}
