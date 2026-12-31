#import "bar.h"
#import <CoreText/CoreText.h>

extern void t3_preview_event(uint64_t identifier, const char *event);

NSString *T3Text(id value) {
    return [value isKindOfClass:NSString.class] ? value : nil;
}

BOOL T3Yes(id value) {
    return [value isKindOfClass:NSNumber.class] && [value boolValue];
}

T3Json *T3Object(id value) {
    return [value isKindOfClass:NSDictionary.class] ? value : nil;
}

NSArray<T3Json *> *T3List(id value) {
    if (![value isKindOfClass:NSArray.class]) return @[];
    return [value filteredArrayUsingPredicate:[NSPredicate predicateWithBlock:^BOOL(id item, id _) {
        return T3Object(item) != nil;
    }]];
}

UIColor *T3Color(T3Json *theme, NSString *name) {
    id value = theme[name];
    unsigned rgb = [value isKindOfClass:NSNumber.class] ? [value unsignedIntValue] : 0;
    return [UIColor colorWithRed:((rgb >> 16) & 255) / 255.0
                           green:((rgb >> 8) & 255) / 255.0
                            blue:(rgb & 255) / 255.0
                           alpha:1];
}

static CTFontDescriptorRef faces[3];

// GPUI keeps the app's own typeface to itself, so UIKit cannot find it by name.
void t3_preview_font(int at, const uint8_t *bytes, size_t length) {
    if (at < 0 || at > 2 || faces[at]) return;
    NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
    faces[at] = CTFontManagerCreateFontDescriptorFromData((__bridge CFDataRef)data);
}

UIFont *T3Font(T3Json *theme, CGFloat size, UIFontWeight weight) {
    int at = weight >= UIFontWeightBold ? 2 : weight >= UIFontWeightMedium ? 1 : 0;
    if (T3Yes(theme[@"ownFont"]) && faces[at]) {
        return CFBridgingRelease(CTFontCreateWithFontDescriptor(faces[at], size, NULL));
    }
    return [UIFont systemFontOfSize:size weight:weight];
}

UILabel *T3Label(T3Json *theme, NSString *text, CGFloat size, UIFontWeight weight, NSString *color) {
    UILabel *label = [UILabel new];
    label.text = text;
    label.numberOfLines = 0;
    label.textAlignment = NSTextAlignmentCenter;
    label.font = T3Font(theme, size, weight);
    label.textColor = T3Color(theme, color);
    return label;
}

void T3Tell(uint64_t identifier, NSDictionary *event) {
    NSData *data = [NSJSONSerialization dataWithJSONObject:event options:0 error:nil];
    if (!data) return;
    NSString *text = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    if (text) t3_preview_event(identifier, text.UTF8String);
}

UIVisualEffectView *T3GlassView(BOOL interactive) {
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 260000
    if (@available(iOS 26.0, *)) {
        UIGlassEffect *glass = [UIGlassEffect effectWithStyle:UIGlassEffectStyleRegular];
        glass.interactive = interactive;
        UIVisualEffectView *view = [[UIVisualEffectView alloc] initWithEffect:glass];
        view.cornerConfiguration = [UICornerConfiguration capsuleConfiguration];
        return view;
    }
#endif
    UIBlurEffect *blur = [UIBlurEffect effectWithStyle:UIBlurEffectStyleSystemThinMaterial];
    UIVisualEffectView *view = [[UIVisualEffectView alloc] initWithEffect:blur];
    view.layer.cornerRadius = 17.5;
    view.clipsToBounds = YES;
    return view;
}

UIMenu *T3Menu(NSArray<T3Json *> *items, void (^pressed)(NSString *)) {
    NSMutableArray<UIMenuElement *> *children = [NSMutableArray array];
    for (T3Json *item in items) {
        NSString *title = T3Text(item[@"label"]) ?: @"";
        NSString *icon = T3Text(item[@"icon"]);
        UIImage *image = icon ? [UIImage systemImageNamed:icon] : nil;
        if (item[@"menu"]) {
            UIMenuOptions options = T3Yes(item[@"inline"]) ? UIMenuOptionsDisplayInline : 0;
            [children addObject:[UIMenu menuWithTitle:title
                                                image:image
                                           identifier:nil
                                              options:options
                                             children:T3Menu(T3List(item[@"menu"]), pressed).children]];
            continue;
        }
        NSString *identifier = T3Text(item[@"id"]) ?: @"";
        UIAction *action = [UIAction actionWithTitle:title image:image identifier:nil
                                             handler:^(UIAction *_) { pressed(identifier); }];
        action.subtitle = T3Text(item[@"note"]);
        action.state = T3Yes(item[@"on"]) ? UIMenuElementStateOn : UIMenuElementStateOff;
        if (T3Yes(item[@"danger"])) action.attributes |= UIMenuElementAttributesDestructive;
        if (T3Yes(item[@"off"])) action.attributes |= UIMenuElementAttributesDisabled;
        [children addObject:action];
    }
    return [UIMenu menuWithTitle:@"" children:children];
}

void T3DressControl(UIButton *button, T3Json *item, T3Json *theme, void (^pressed)(NSString *)) {
    button.backgroundColor = T3Color(theme, @"subtle");
    button.layer.cornerRadius = 22;
    button.tintColor = T3Color(theme, @"text");
    button.enabled = !T3Yes(item[@"off"]);
    button.alpha = button.enabled ? 1 : 0.45;
    button.accessibilityLabel = T3Text(item[@"label"]);
    UIImage *image = [UIImage systemImageNamed:T3Text(item[@"icon"]) ?: @""
                             withConfiguration:[UIImageSymbolConfiguration configurationWithPointSize:16]];
    [button setImage:image forState:UIControlStateNormal];
    BOOL menu = item[@"menu"] != nil;
    button.menu = menu ? T3Menu(T3List(item[@"menu"]), pressed) : nil;
    button.showsMenuAsPrimaryAction = menu;
    [button removeActionForIdentifier:@"t3" forControlEvents:UIControlEventTouchUpInside];
    if (menu) return;
    NSString *identifier = T3Text(item[@"id"]) ?: @"";
    [button addAction:[UIAction actionWithTitle:@"" image:nil identifier:@"t3"
                                        handler:^(UIAction *_) { pressed(identifier); }]
        forControlEvents:UIControlEventTouchUpInside];
}
