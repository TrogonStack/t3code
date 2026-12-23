#import "native.h"

static NSMutableDictionary<NSNumber *, T3PreviewController *> *controllers(void) {
    static NSMutableDictionary *controllers;
    if (!controllers) controllers = [NSMutableDictionary dictionary];
    return controllers;
}

static void watchApp(void) {
    static BOOL watching;
    if (watching) return;
    watching = YES;
    NSDictionary<NSNotificationName, NSString *> *kinds = @{
        UIApplicationDidEnterBackgroundNotification: @"background",
        UIApplicationWillEnterForegroundNotification: @"foreground",
    };
    [kinds enumerateKeysAndObjectsUsingBlock:^(NSNotificationName name, NSString *kind, BOOL *stop) {
        [NSNotificationCenter.defaultCenter addObserverForName:name object:nil queue:nil
                                                    usingBlock:^(NSNotification *_) { T3Tell(0, @{@"type": kind}); }];
    }];
}

static UIViewController *highest(UIViewController *top) {
    while (top.presentedViewController && !top.presentedViewController.beingDismissed) {
        top = top.presentedViewController;
    }
    return top;
}

void t3_preview_send(void *view, uint64_t identifier, const char *text) {
    T3Json *command = T3Object([NSJSONSerialization
        JSONObjectWithData:[NSData dataWithBytes:text length:strlen(text)] options:0 error:nil]);
    NSString *type = T3Text(command[@"type"]);
    NSNumber *key = @(identifier);
    T3PreviewPage *page = [T3PreviewPage find:identifier];
    T3PreviewController *controller = controllers()[key];
    if ([type isEqualToString:@"watch"]) {
        watchApp();
    } else if ([type isEqualToString:@"open"]) {
        UIViewController *root = ((__bridge UIView *)view).window.rootViewController;
        if (!root || controller) return;
        [root.view endEditing:YES];
        controller = [[T3PreviewController alloc] initWithPage:[T3PreviewPage make:identifier]];
        controllers()[key] = controller;
        [highest(root) presentViewController:controller animated:YES completion:nil];
    } else if ([type isEqualToString:@"load"]) {
        if (!T3Text(command[@"html"])) {
            if (@available(iOS 17.0, *)) {
            } else {
                T3Tell(identifier, @{@"type": @"unsupported", @"run": command[@"run"] ?: @0});
                return;
            }
        }
        [[T3PreviewPage make:identifier] load:command];
    } else if ([type isEqualToString:@"view"]) {
        [controller show:command];
    } else if ([type isEqualToString:@"float"]) {
        T3DressFloat([T3PreviewPage make:identifier], command);
    } else if ([type isEqualToString:@"script"]) {
        [page run:T3Text(command[@"js"]) ?: @""];
    } else if ([type isEqualToString:@"go"]) {
        [page go:T3Text(command[@"way"])];
    } else if ([type isEqualToString:@"stop"]) {
        [page stop];
    } else if ([type isEqualToString:@"download"]) {
        if (controller) T3SaveDownload(identifier, highest(controller), command);
    } else if ([type isEqualToString:@"chooser"]) {
        if (controller) T3PickFiles(identifier, highest(controller), command);
    } else if ([type isEqualToString:@"close"]) {
        UIView *cover = [controller.view snapshotViewAfterScreenUpdates:NO];
        [page forget];
        if (!controller) return;
        if (cover) [controller.view addSubview:cover];
        [controllers() removeObjectForKey:key];
        [controller.presentingViewController dismissViewControllerAnimated:YES completion:nil];
    }
}
