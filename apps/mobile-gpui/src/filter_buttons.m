#import <UIKit/UIKit.h>
#import <objc/runtime.h>

extern void t3_request_options(void *host, int slot, void * CF_CONSUMED completion);
extern void t3_choose_option(void *host, int slot, const char *key);

typedef void (^T3Options)(NSArray<NSDictionary *> *rows);

void t3_complete_options(void *completion, const char *json) {
    T3Options finish = (__bridge_transfer T3Options)completion;
    NSData *data = json ? [NSData dataWithBytes:json length:strlen(json)] : nil;
    id rows = data ? [NSJSONSerialization JSONObjectWithData:data options:0 error:nil] : nil;
    finish([rows isKindOfClass:NSArray.class] ? rows : @[]);
}

@interface T3MenuButton : UIButton {
    BOOL _didChoose;
}
@property(nonatomic) NSUInteger presentation;
@property(nonatomic) BOOL filtered;
- (void)configureMenu:(NSString *)heading slot:(int)slot;
@end

@implementation T3MenuButton
- (void)configureMenu:(NSString *)heading slot:(int)slot {
    if ([self.menu.title isEqualToString:heading]) return;
    self.accessibilityLabel = heading;
    __weak T3MenuButton *weakButton = self;
    __weak UIView *weakHost = self.superview;
    UIDeferredMenuElement *options = [UIDeferredMenuElement elementWithUncachedProvider:
        ^(void (^complete)(NSArray<UIMenuElement *> *)) {
            UIView *host = weakHost;
            if (!host || weakButton.superview != host || weakButton.hidden) {
                complete(@[]);
                return;
            }
            // The same button can be back on screen before a deferred menu finishes.
            NSUInteger presentation = weakButton.presentation;
            T3Options finish = ^(NSArray<NSDictionary *> *rows) {
                if (!weakHost || weakButton.superview != weakHost || weakButton.presentation != presentation) {
                    complete(@[]);
                    return;
                }
                NSMutableArray *actions = [NSMutableArray arrayWithCapacity:rows.count];
                for (NSDictionary *row in rows) {
                    NSString *key = row[@"id"];
                    UIAction *action = [UIAction actionWithTitle:row[@"label"] image:nil identifier:nil
                        handler:^(__unused UIAction *action) {
                            T3MenuButton *button = weakButton;
                            UIView *view = weakHost;
                            if (!view || button.superview != view || button.presentation != presentation) return;
                            button->_didChoose = YES;
                            t3_choose_option((__bridge void *)view, slot, key.UTF8String);
                        }];
                    if ([row[@"subtitle"] isKindOfClass:NSString.class]) action.subtitle = row[@"subtitle"];
                    action.state = [row[@"selected"] boolValue] ? UIMenuElementStateOn : UIMenuElementStateOff;
                    [actions addObject:action];
                }
                complete(actions);
            };
            // Rust returns this retained block once, even if the screen closes before delivery.
            t3_request_options((__bridge void *)host, slot, (__bridge_retained void *)[finish copy]);
        }];
    self.menu = [UIMenu menuWithTitle:heading children:@[options]];
    self.showsMenuAsPrimaryAction = YES;
}
@end

@interface T3FilterButton : T3MenuButton {
    UIVisualEffectView *_pill;
    UILabel *_label;
    UIImageView *_chevron;
    uint32_t _accent;
}
@end

@implementation T3FilterButton
- (instancetype)initWithFrame:(CGRect)frame {
    if (!(self = [super initWithFrame:frame])) return nil;
    _accent = UINT32_MAX;
    _pill = [[UIVisualEffectView alloc] initWithEffect:nil];
    _pill.userInteractionEnabled = NO;
    _pill.accessibilityElementsHidden = YES;
    [self addSubview:_pill];
    _label = [UILabel new];
    _label.font = [UIFont systemFontOfSize:14 weight:UIFontWeightMedium];
    // GPUI measures the pill before UIKit shapes the label. Allow for small width differences.
    _label.adjustsFontSizeToFitWidth = YES;
    _label.minimumScaleFactor = 0.94;
    _label.lineBreakMode = NSLineBreakByTruncatingTail;
    _label.textAlignment = NSTextAlignmentCenter;
    [_pill.contentView addSubview:_label];
    UIImageSymbolConfiguration *config = [UIImageSymbolConfiguration configurationWithPointSize:11];
    _chevron = [[UIImageView alloc] initWithImage:[UIImage systemImageNamed:@"chevron.down"
                                                        withConfiguration:config]];
    _chevron.contentMode = UIViewContentModeScaleAspectFit;
    [_pill.contentView addSubview:_chevron];
    return self;
}

- (void)layoutSubviews {
    [super layoutSubviews];
    CGFloat w = self.bounds.size.width;
    _pill.frame = CGRectMake(0, CGRectGetMidY(self.bounds) - 16, w, 32);
    BOOL rtl = self.effectiveUserInterfaceLayoutDirection == UIUserInterfaceLayoutDirectionRightToLeft;
    _label.frame = CGRectMake(rtl ? 29 : 12, 0, MAX(0, w - 41), 32);
    _chevron.frame = CGRectMake(rtl ? 12 : w - 23, 0, 11, 32);
}

- (void)updateLabel:(NSString *)text selected:(BOOL)selected accent:(uint32_t)accent {
    if (![_label.text isEqualToString:text]) {
        _label.text = text;
        self.accessibilityValue = text;
    }
    if (_accent == accent && self.selected == selected) return;
    _accent = accent;
    self.selected = selected;
    _chevron.tintColor = _label.textColor = selected ? UIColor.whiteColor : UIColor.secondaryLabelColor;
    UIColor *tint = selected ? [UIColor colorWithRed:((accent >> 16) & 255) / 255.0
                                             green:((accent >> 8) & 255) / 255.0
                                              blue:(accent & 255) / 255.0 alpha:1] : nil;
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 260000
    if (@available(iOS 26.0, *)) {
        UIGlassEffect *effect = [UIGlassEffect effectWithStyle:UIGlassEffectStyleRegular];
        effect.interactive = YES;
        effect.tintColor = tint;
        _pill.effect = effect;
        _pill.cornerConfiguration = [UICornerConfiguration configurationWithRadius:
            [UICornerRadius fixedRadius:16]];
        return;
    }
#endif
    _pill.backgroundColor = tint ?: UIColor.tertiarySystemFillColor;
    _pill.layer.cornerRadius = 16;
    _pill.clipsToBounds = YES;
}

// Target the material itself so UIKit preserves the glass during the transition.
- (UITargetedPreview *)pillPreview {
    UIPreviewParameters *parameters = [UIPreviewParameters new];
    parameters.backgroundColor = UIColor.clearColor;
    parameters.visiblePath = [UIBezierPath bezierPathWithRoundedRect:_pill.bounds cornerRadius:16];
    return [[UITargetedPreview alloc] initWithView:_pill parameters:parameters];
}

- (UITargetedPreview *)contextMenuInteraction:(UIContextMenuInteraction *)interaction
    previewForHighlightingMenuWithConfiguration:(UIContextMenuConfiguration *)configuration {
    _didChoose = NO;
    if (@available(iOS 26.0, *)) {
        if (_pill.window) return [self pillPreview];
    }
    return [super contextMenuInteraction:interaction previewForHighlightingMenuWithConfiguration:configuration];
}

- (UITargetedPreview *)contextMenuInteraction:(UIContextMenuInteraction *)interaction
    previewForDismissingMenuWithConfiguration:(UIContextMenuConfiguration *)configuration {
    if (@available(iOS 26.0, *)) {
        // A selection changes the label. Fade instead of landing on the previous value.
        if (_pill.window) return _didChoose ? nil : [self pillPreview];
    }
    return [super contextMenuInteraction:interaction previewForDismissingMenuWithConfiguration:configuration];
}
@end

enum { T3UsageSlot = 2, T3MenuSlotCount };
static char filterKeys[T3MenuSlotCount];

void t3_filter_button(void *host, int slot, float x, float y, float w, float h,
                      bool light, uint32_t accent, bool selected, const char *label, const char *heading) {
    if (slot < 0 || slot >= T3UsageSlot) return;
    UIView *view = (__bridge UIView *)host;
    T3FilterButton *button = objc_getAssociatedObject(view, &filterKeys[slot]);
    CGRect frame = CGRectMake(x, y, w, h);
    if (!button) {
        button = [[T3FilterButton alloc] initWithFrame:frame];
        button.hidden = YES;
        objc_setAssociatedObject(view, &filterKeys[slot], button, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        [view addSubview:button];
    }
    if (!CGRectEqualToRect(button.frame, frame)) {
        [UIView performWithoutAnimation:^{ button.frame = frame; }];
    }
    UIUserInterfaceStyle style = light ? UIUserInterfaceStyleLight : UIUserInterfaceStyleDark;
    if (button.overrideUserInterfaceStyle != style) button.overrideUserInterfaceStyle = style;
    [button updateLabel:[NSString stringWithUTF8String:label] selected:selected accent:accent];
    [button configureMenu:[NSString stringWithUTF8String:heading] slot:slot];
    if (button.hidden) {
        [UIView performWithoutAnimation:^{
            button.hidden = NO;
            [button layoutIfNeeded];
        }];
    }
}

void t3_usage_filter_button(void *host, float x, float y, float w, float h,
                            bool filtered, bool light, const char *heading) {
    UIView *view = (__bridge UIView *)host;
    T3MenuButton *button = objc_getAssociatedObject(view, &filterKeys[T3UsageSlot]);
    CGRect frame = CGRectMake(x, y, w, h);
    if (!button) {
        button = [[T3MenuButton alloc] initWithFrame:frame];
        button.accessibilityIdentifier = @"usage-server";
        objc_setAssociatedObject(view, &filterKeys[T3UsageSlot], button, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        [view addSubview:button];
    }
    if (!CGRectEqualToRect(button.frame, frame)) button.frame = frame;
    UIUserInterfaceStyle style = light ? UIUserInterfaceStyleLight : UIUserInterfaceStyleDark;
    if (button.overrideUserInterfaceStyle != style) button.overrideUserInterfaceStyle = style;
    if (!button.configuration || button.filtered != filtered) {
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
        config.contentInsets = NSDirectionalEdgeInsetsZero;
        config.baseForegroundColor = UIColor.labelColor;
        NSString *symbol = filtered ? @"line.3.horizontal.decrease.circle.fill" : @"line.3.horizontal.decrease";
        config.image = [UIImage systemImageNamed:symbol withConfiguration:
            [UIImageSymbolConfiguration configurationWithPointSize:17 weight:UIImageSymbolWeightMedium]];
        // Selecting a glass button also fills it with the accent color.
        button.filtered = filtered;
        button.configuration = config;
        button.accessibilityTraits = UIAccessibilityTraitButton | (filtered ? UIAccessibilityTraitSelected : 0);
    }
    [button configureMenu:[NSString stringWithUTF8String:heading] slot:T3UsageSlot];
}

void t3_filter_hide(void *host, int slot, bool preserve) {
    if (slot < 0 || slot >= T3MenuSlotCount) return;
    UIView *view = (__bridge UIView *)host;
    T3MenuButton *button = objc_getAssociatedObject(view, &filterKeys[slot]);
    if (!button) return;
    if (preserve && slot != T3UsageSlot) {
        if (button.hidden) return;
        if (!button.held && !button.tracking) {
            button.presentation++;
            button.hidden = YES;
            return;
        }
    }
    [button.contextMenuInteraction dismissMenu];
    [button removeFromSuperview];
    objc_setAssociatedObject(view, &filterKeys[slot], nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

@interface T3UsageHeader : UIView
@property(nonatomic) UIView *cover;
@property(nonatomic) UIVisualEffectView *blur;
@property(nonatomic) UIView *line;
@property(nonatomic) UILabel *title;
@property(nonatomic) UIViewPropertyAnimator *strength;
@property(nonatomic) BOOL covered;
@end

// Stand in for UIKit's scroll edge effect, which only a UIScrollView can have: a blur of a
// few points under a mostly opaque tint. Holding an animation part way is how a system blur
// gets a smaller radius.
@implementation T3UsageHeader
- (void)weaken {
    [_strength stopAnimation:YES];
    _strength = nil;
    _blur.effect = nil;
    if (!self.window) return;
    BOOL light = self.overrideUserInterfaceStyle == UIUserInterfaceStyleLight;
    _blur.contentView.backgroundColor = light ? [UIColor colorWithWhite:1 alpha:0.65]
                                              : [UIColor colorWithWhite:0.11 alpha:0.64];
    UIVisualEffectView *blur = _blur;
    _strength = [[UIViewPropertyAnimator alloc] initWithDuration:1 curve:UIViewAnimationCurveLinear animations:^{
        blur.effect = [UIBlurEffect effectWithStyle:light ? UIBlurEffectStyleLight : UIBlurEffectStyleDark];
    }];
    _strength.pausesOnCompletion = YES;
    _strength.fractionComplete = 0.2;
}

- (void)didMoveToWindow {
    [super didMoveToWindow];
    [NSNotificationCenter.defaultCenter removeObserver:self];
    if (self.window) {
        [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(weaken)
            name:UIApplicationDidBecomeActiveNotification object:nil];
    }
    [self weaken];
}

- (void)dealloc {
    [_strength stopAnimation:YES];
}
@end

static char usageHeaderKey;

void t3_usage_header(void *host, float w, float h, float top, bool light, bool covered,
                     const char *title) {
    UIView *view = (__bridge UIView *)host;
    T3UsageHeader *header = objc_getAssociatedObject(view, &usageHeaderKey);
    BOOL created = !header;
    if (created) {
        header = [T3UsageHeader new];
        header.userInteractionEnabled = NO;
        header.cover = [UIView new];
        header.blur = [[UIVisualEffectView alloc] initWithEffect:nil];
        header.line = [UIView new];
        header.line.backgroundColor = UIColor.separatorColor;
        header.title = [UILabel new];
        header.title.font = [UIFont systemFontOfSize:17 weight:UIFontWeightSemibold];
        header.title.accessibilityTraits = UIAccessibilityTraitHeader;
        header.cover.alpha = 0;
        [header.cover addSubview:header.blur];
        [header.cover addSubview:header.line];
        [header addSubview:header.cover];
        [header addSubview:header.title];
        objc_setAssociatedObject(view, &usageHeaderKey, header, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        UIView *button = objc_getAssociatedObject(view, &filterKeys[T3UsageSlot]);
        if (button) [view insertSubview:header belowSubview:button];
        else [view addSubview:header];
    }
    CGRect frame = CGRectMake(0, 0, w, h);
    if (!CGRectEqualToRect(header.frame, frame) || header.title.frame.origin.y != top) {
        CGFloat hairline = 1 / MAX(view.traitCollection.displayScale, 1);
        header.frame = frame;
        header.cover.frame = header.blur.frame = frame;
        header.line.frame = CGRectMake(0, h - hairline, w, hairline);
        header.title.frame = CGRectMake(20, top, MAX(w - 104, 0), 44);
    }
    UIUserInterfaceStyle style = light ? UIUserInterfaceStyleLight : UIUserInterfaceStyleDark;
    if (header.overrideUserInterfaceStyle != style) {
        header.overrideUserInterfaceStyle = style;
        [header weaken];
    }
    NSString *text = [NSString stringWithUTF8String:title];
    if (![header.title.text isEqualToString:text]) header.title.text = text;
    if (header.covered != covered) {
        header.covered = covered;
        [UIView animateWithDuration:created ? 0 : 0.15 delay:0
            options:UIViewAnimationOptionBeginFromCurrentState animations:^{
                header.cover.alpha = covered ? 1 : 0;
            } completion:nil];
    }
}

void t3_usage_header_hide(void *host) {
    UIView *view = (__bridge UIView *)host;
    [(UIView *)objc_getAssociatedObject(view, &usageHeaderKey) removeFromSuperview];
    objc_setAssociatedObject(view, &usageHeaderKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}
