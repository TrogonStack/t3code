#import <UIKit/UIKit.h>
#import <objc/runtime.h>

extern void t3_tab_pressed(void *host, int tag);

bool t3_tab_bar_supported(void) {
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 260000
    if (@available(iOS 26.0, *)) {
        return UIDevice.currentDevice.userInterfaceIdiom == UIUserInterfaceIdiomPhone;
    }
#endif
    return false;
}

static char dockKey;
enum { T3Chats, T3Projects, T3Usage, T3Settings, T3Compose };

extern UIImage *T3DockIcon(NSString *name, NSString *fallback, CGFloat box);

@interface T3WorkspaceBar : UITabBar
@property(nonatomic, weak) UIButton *compose;
@end

@implementation T3WorkspaceBar
- (void)safeAreaInsetsDidChange {
    [super safeAreaInsetsDidChange];
    [self invalidateIntrinsicContentSize];
}

- (CGRect)buttonRowIn:(UIView *)view identifiedOnly:(BOOL)identifiedOnly {
    CGRect row = CGRectNull;
    for (UIView *child in view.subviews) {
        if (child.hidden) continue;
        if ([child isKindOfClass:UIControl.class]) {
            if (identifiedOnly && ![child.accessibilityIdentifier hasPrefix:@"workspace-tab-"]) continue;
            // The glass lens adds magnified copies during a press. Only the real row sizes compose.
            CGRect frame = [self convertRect:child.bounds fromView:child];
            if (fabs(frame.size.width - child.bounds.size.width) < 1 &&
                fabs(frame.size.height - child.bounds.size.height) < 1) {
                row = CGRectUnion(row, frame);
            }
        } else {
            row = CGRectUnion(row, [self buttonRowIn:child identifiedOnly:identifiedOnly]);
        }
    }
    return row;
}

- (void)layoutSubviews {
    [super layoutSubviews];
    UIButton *compose = self.compose;
    if (!compose || compose.hidden) return;
    CGRect row = [self buttonRowIn:self identifiedOnly:YES];
    if (CGRectIsNull(row)) row = [self buttonRowIn:self identifiedOnly:NO];
    if (CGRectIsEmpty(row)) return;
    row = [self convertRect:row toView:compose.superview];
    CGFloat size = row.size.height + 8;
    CGRect frame = CGRectMake(CGRectGetMaxX(row) + 16, CGRectGetMidY(row) - size / 2, size, size);
    if (!CGRectEqualToRect(compose.frame, frame)) compose.frame = frame;
}
@end

@interface T3TabDock : UIView <UITabBarDelegate>
@property(nonatomic, strong) T3WorkspaceBar *bar;
@property(nonatomic, strong) UIButton *compose;
@property(nonatomic) uint32_t visible;
@property(nonatomic) uint32_t accent;
@end

@implementation T3TabDock
- (instancetype)initWithFrame:(CGRect)frame {
    if (!(self = [super initWithFrame:frame])) return nil;
    _compose = [UIButton buttonWithType:UIButtonTypeSystem];
    _compose.accessibilityIdentifier = @"new-thread";
    [_compose addTarget:self action:@selector(startThread) forControlEvents:UIControlEventTouchUpInside];
    UIButtonConfiguration *config;
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 260000
    if (@available(iOS 26.0, *)) {
        config = [UIButtonConfiguration glassButtonConfiguration];
    } else
#endif
    {
        config = [UIButtonConfiguration grayButtonConfiguration];
    }
    config.cornerStyle = UIButtonConfigurationCornerStyleCapsule;
    config.baseForegroundColor = UIColor.labelColor;
    config.image = T3DockIcon(@"square.and.pencil", @"pencil", 28);
    _compose.configuration = config;
    [self addSubview:_compose];
    return self;
}

- (void)setVisible:(uint32_t)visible {
    if (_bar && _visible == visible) return;
    _visible = visible;
    // Replacing nil-titled items on a live bar loses VoiceOver labels on some iOS releases.
    [_bar removeFromSuperview];
    _bar = [T3WorkspaceBar new];
    _bar.itemPositioning = UITabBarItemPositioningFill;
    if (@available(iOS 17.0, *)) _bar.traitOverrides.horizontalSizeClass = UIUserInterfaceSizeClassCompact;
    _bar.delegate = self;
    _bar.compose = _compose;
    _bar.translatesAutoresizingMaskIntoConstraints = NO;
    [self insertSubview:_bar belowSubview:_compose];
    // Reserve compose space even when the selected page hides it.
    [NSLayoutConstraint activateConstraints:@[
        [_bar.leftAnchor constraintEqualToAnchor:self.leftAnchor],
        [_bar.rightAnchor constraintEqualToAnchor:self.rightAnchor constant:-64],
        [_bar.bottomAnchor constraintEqualToAnchor:self.bottomAnchor],
    ]];
    static NSString *const names[] = {@"text.bubble", @"arrow.triangle.branch", @"chart.bar.xaxis", @"gearshape"};
    static NSString *const fallbacks[] = {@"message", @"folder", @"chart.bar", @"gear"};
    static NSString *const labels[] = {@"Chats", @"Projects", @"Usage", @"Settings"};
    static NSString *const ids[] = {@"threads", @"projects", @"usage", @"settings"};
    NSMutableArray *items = [NSMutableArray array];
    for (int tag = T3Chats; tag < T3Compose; tag++) {
        if (!(visible & (1u << tag))) continue;
        UITabBarItem *item = [[UITabBarItem alloc] initWithTitle:nil image:T3DockIcon(names[tag], fallbacks[tag], 28) tag:tag];
        item.accessibilityLabel = labels[tag];
        item.accessibilityIdentifier = [@"workspace-tab-" stringByAppendingString:ids[tag]];
        if (tag == T3Chats) item.selectedImage = T3DockIcon(@"text.bubble.fill", @"message.fill", 28);
        [items addObject:item];
    }
    _bar.items = items;
    _accent = UINT32_MAX;
}

- (UIView *)hitTest:(CGPoint)point withEvent:(UIEvent *)event {
    UIView *button = [_compose hitTest:[self convertPoint:point toView:_compose] withEvent:event];
    return button ?: [_bar hitTest:[self convertPoint:point toView:_bar] withEvent:event];
}

// UIView forwards unhandled touches up to the Metal view. A touch claimed by
// the dock must never select a second, unrelated row in the GPUI list below it.
- (void)touchesBegan:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {}
- (void)touchesMoved:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {}
- (void)touchesEnded:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {}
- (void)touchesCancelled:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {}

- (void)tabBar:(UITabBar *)bar didSelectItem:(UITabBarItem *)item {
    if (self.window && bar == _bar && [bar.items containsObject:item]) {
        t3_tab_pressed((__bridge void *)self.superview, (int)item.tag);
    }
}

- (void)startThread {
    if (self.window && !_compose.hidden) t3_tab_pressed((__bridge void *)self.superview, T3Compose);
}
@end

void t3_tab_bar(void *host, float bottom, uint32_t visible, int selected, uint32_t accent,
                bool light, bool compose, const char *composeLabel) {
    UIView *view = (__bridge UIView *)host;
    T3TabDock *dock = objc_getAssociatedObject(view, &dockKey);
    if (!dock) {
        dock = [[T3TabDock alloc] initWithFrame:CGRectZero];
        objc_setAssociatedObject(view, &dockKey, dock, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    // UIKit supplies its own bottom safe area. A keyboard moves the entire host above it.
    UIEdgeInsets safe = view.safeAreaInsets;
    CGFloat end = CGRectGetMaxY(view.bounds);
    if (bottom < end - safe.bottom - 0.5) end = bottom;
    CGRect frame = CGRectMake(safe.left + 8, end - 128,
                              MAX(0, view.bounds.size.width - safe.left - safe.right - 20), 128);
    if (!CGRectEqualToRect(dock.frame, frame)) dock.frame = frame;
    UIUserInterfaceStyle style = light ? UIUserInterfaceStyleLight : UIUserInterfaceStyleDark;
    if (dock.overrideUserInterfaceStyle != style) dock.overrideUserInterfaceStyle = style;
    dock.visible = visible;
    if (!dock.superview) [view addSubview:dock];
    if (dock.accent != accent) {
        dock.accent = accent;
        dock.bar.tintColor = [UIColor colorWithRed:((accent >> 16) & 255) / 255.0
                                             green:((accent >> 8) & 255) / 255.0
                                              blue:(accent & 255) / 255.0 alpha:1];
    }
    if (dock.compose.hidden == compose) {
        dock.compose.hidden = !compose;
        [dock.bar setNeedsLayout];
    }
    if (compose) {
        NSString *label = composeLabel ? [NSString stringWithUTF8String:composeLabel] : @"New thread";
        if (![dock.compose.accessibilityLabel isEqualToString:label]) dock.compose.accessibilityLabel = label;
    }
    UITabBarItem *target = nil;
    for (UITabBarItem *item in dock.bar.items) {
        if (item.tag == selected) target = item;
    }
    if (dock.bar.selectedItem != target) dock.bar.selectedItem = target;
}

void t3_tab_bar_hide(void *host) {
    T3TabDock *dock = objc_getAssociatedObject((__bridge UIView *)host, &dockKey);
    if (dock.superview) [dock removeFromSuperview];
}
