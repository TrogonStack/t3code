#import "bar.h"

static const CGFloat barHeight = 56, smallHeight = 40;

@interface T3PreviewBar () <UITextFieldDelegate>
@end

// The row that holds the address. It shrinks to a small pill while the page scrolls down.
@implementation T3PreviewBar {
    UIVisualEffectView *_blur;
    UIView *_wash, *_line, *_controls;
    UIVisualEffectView *_close, *_back, *_address, *_pill;
    UITextField *_field;
    UIButton *_reload, *_open;
    NSMutableArray<UIButton *> *_trailing;
    T3Json *_model, *_theme;
    UIColor *_ink;
}

- (instancetype)init {
    if (!(self = [super init])) return nil;
    __weak T3PreviewBar *me = self;
    _blur = [[UIVisualEffectView alloc] initWithEffect:[UIBlurEffect effectWithStyle:UIBlurEffectStyleRegular]];
    _wash = [UIView new];
    _line = [UIView new];
    _controls = [UIView new];
    _trailing = [NSMutableArray array];
    [self addSubview:_blur];
    [self addSubview:_wash];
    [self addSubview:_controls];
    _close = [self round:@"xmark" action:^{ me.pressed(@"close"); }];
    _back = [self round:@"chevron.left" action:^{ me.pressed(@"back"); }];
    _address = T3GlassView(YES);
    [_controls addSubview:_address];
    _field = [UITextField new];
    _field.delegate = self;
    _field.keyboardType = UIKeyboardTypeURL;
    _field.returnKeyType = UIReturnKeyGo;
    _field.autocorrectionType = UITextAutocorrectionTypeNo;
    _field.autocapitalizationType = UITextAutocapitalizationTypeNone;
    _field.spellCheckingType = UITextSpellCheckingTypeNo;
    _field.textAlignment = NSTextAlignmentCenter;
    [_address.contentView addSubview:_field];
    _reload = [UIButton buttonWithType:UIButtonTypeSystem];
    [_reload addAction:[UIAction actionWithHandler:^(UIAction *_) { me.pressed(@"reload"); }]
        forControlEvents:UIControlEventTouchUpInside];
    [_address.contentView addSubview:_reload];
    _pill = T3GlassView(YES);
    _pill.alpha = 0;
    [self addSubview:_pill];
    _open = [UIButton buttonWithType:UIButtonTypeSystem];
    [_open addAction:[UIAction actionWithHandler:^(UIAction *_) { me.expanded(); }]
        forControlEvents:UIControlEventTouchUpInside];
    [_pill.contentView addSubview:_open];
    [self addSubview:_line];
    _line.alpha = 0;
    return self;
}

- (UIVisualEffectView *)round:(NSString *)icon action:(void (^)(void))action {
    UIVisualEffectView *glass = T3GlassView(YES);
    UIButton *button = [UIButton buttonWithType:UIButtonTypeSystem];
    [button setImage:[UIImage systemImageNamed:icon
                             withConfiguration:[UIImageSymbolConfiguration configurationWithPointSize:15]]
            forState:UIControlStateNormal];
    [button addAction:[UIAction actionWithHandler:^(UIAction *_) { action(); }]
        forControlEvents:UIControlEventTouchUpInside];
    button.frame = CGRectMake(0, 0, 35, 35);
    [glass.contentView addSubview:button];
    [_controls addSubview:glass];
    return glass;
}

- (CGFloat)height {
    return self.safeTop + (_small ? smallHeight : barHeight);
}

- (BOOL)editing {
    return _field.editing;
}

- (UIColor *)ink {
    return _ink;
}

- (void)show:(T3Json *)model theme:(T3Json *)theme page:(UIColor *)page {
    UIColor *surface = page ?: T3Color(theme, @"bg");
    CGFloat r = 0, g = 0, b = 0;
    [surface getRed:&r green:&g blue:&b alpha:NULL];
    BOOL dark = 0.299 * r + 0.587 * g + 0.114 * b < 0.5;
    _ink = dark ? UIColor.whiteColor : UIColor.blackColor;
    self.overrideUserInterfaceStyle = dark ? UIUserInterfaceStyleDark : UIUserInterfaceStyleLight;
    _wash.backgroundColor = [surface colorWithAlphaComponent:0.82];
    _line.backgroundColor = [_ink colorWithAlphaComponent:dark ? 0.14 : 0.12];
    self.tintColor = _ink;
    BOOL editable = T3Yes(model[@"editable"]);
    _field.font = T3Font(theme, 15, UIFontWeightRegular);
    _field.textColor = _ink;
    _field.tintColor = T3Color(theme, @"accent");
    _field.enabled = editable;
    _field.accessibilityLabel = T3Text(model[@"address"]);
    _field.attributedPlaceholder = [[NSAttributedString alloc]
        initWithString:T3Text(model[@"hint"]) ?: @""
            attributes:@{NSForegroundColorAttributeName: [_ink colorWithAlphaComponent:0.45]}];
    if (![model[@"tab"] isEqual:_model[@"tab"]] && _field.editing) [_field resignFirstResponder];
    if (!_field.editing) _field.text = T3Text(model[@"host"]);
    [_reload setImage:[UIImage systemImageNamed:@"arrow.clockwise"
                              withConfiguration:[UIImageSymbolConfiguration configurationWithPointSize:14]]
             forState:UIControlStateNormal];
    _reload.enabled = editable;
    _reload.tintColor = [_ink colorWithAlphaComponent:editable ? 0.85 : 0.35];
    _reload.accessibilityLabel = T3Text(model[@"reload"]);
    ((UIView *)_close.contentView.subviews.firstObject).accessibilityLabel = T3Text(model[@"close"]);
    ((UIView *)_back.contentView.subviews.firstObject).accessibilityLabel = T3Text(model[@"backLabel"]);
    _back.hidden = !T3Yes(model[@"back"]);
    [_open setTitle:T3Text(model[@"host"]) forState:UIControlStateNormal];
    _open.titleLabel.font = T3Font(theme, 13, UIFontWeightRegular);
    _open.accessibilityLabel = T3Text(model[@"expand"]);
    if (![model[@"buttons"] isEqual:_model[@"buttons"]] || ![theme isEqual:_theme]) {
        NSArray *buttons = T3List(model[@"buttons"]);
        while (_trailing.count > buttons.count) {
            [_trailing.lastObject removeFromSuperview];
            [_trailing removeLastObject];
        }
        while (_trailing.count < buttons.count) {
            UIButton *button = [UIButton buttonWithType:UIButtonTypeSystem];
            [_controls addSubview:button];
            [_trailing addObject:button];
        }
        [buttons enumerateObjectsUsingBlock:^(T3Json *item, NSUInteger at, BOOL *stop) {
            T3DressControl(self->_trailing[at], item, theme, self.pressed);
        }];
    }
    _model = model;
    _theme = theme;
    [self setNeedsLayout];
}

- (void)setSmall:(BOOL)small {
    if (_small == small) return;
    _small = small;
    if (UIAccessibilityIsReduceMotionEnabled()) return [self settle];
    [UIView animateWithDuration:0.28 animations:^{ [self.superview layoutIfNeeded]; }];
    [UIView animateWithDuration:0.14 delay:small ? 0 : 0.14 options:0 animations:^{
        self->_controls.alpha = small ? 0 : 1;
    } completion:nil];
    [UIView animateWithDuration:0.168 delay:small ? 0.112 : 0 options:0 animations:^{
        self->_pill.alpha = small ? 1 : 0;
    } completion:nil];
    [UIView animateWithDuration:0.28 animations:^{
        self->_controls.transform = small ? CGAffineTransformMakeScale(0.92, 0.92) : CGAffineTransformIdentity;
        self->_line.alpha = small ? 1 : 0;
    }];
}

- (void)settle {
    _controls.alpha = _small ? 0 : 1;
    _pill.alpha = _line.alpha = _small ? 1 : 0;
}

- (void)layoutSubviews {
    [super layoutSubviews];
    CGFloat width = self.bounds.size.width, height = self.bounds.size.height, top = self.safeTop;
    _blur.frame = _wash.frame = self.bounds;
    _controls.bounds = CGRectMake(0, 0, width, barHeight);
    _controls.center = CGPointMake(width / 2, top + (height - top) / 2);
    UIEdgeInsets safe = self.safeAreaInsets;
    CGFloat x = 10.5 + safe.left, right = width - 10.5 - safe.right;
    _close.frame = CGRectMake(x, (barHeight - 35) / 2, 35, 35);
    x += 42;
    if (!_back.hidden) {
        _back.frame = CGRectMake(x, (barHeight - 35) / 2, 35, 35);
        x += 42;
    }
    for (UIButton *button in _trailing.reverseObjectEnumerator) {
        button.frame = CGRectMake(right - 44, (barHeight - 44) / 2, 44, 44);
        right -= 51;
    }
    CGFloat space = MAX(0, right - x), wide = MIN(space, 588);
    _address.frame = CGRectMake(x + (space - wide) / 2, (barHeight - 38.5) / 2, wide, 38.5);
    _field.frame = CGRectMake(10.5, 0, MAX(0, wide - 42), 38.5);
    _reload.frame = CGRectMake(MAX(0, wide - 31.5), 0, 31.5, 38.5);
    CGFloat pill = MIN([_open.titleLabel sizeThatFits:CGSizeMake(1000, 24.5)].width + 24.5, width - 84);
    _pill.frame = CGRectMake((width - pill) / 2, top + (smallHeight - 24.5) / 2, pill, 24.5);
    _open.frame = _pill.contentView.bounds;
    CGFloat hair = 1 / MAX(1, self.traitCollection.displayScale);
    _line.frame = CGRectMake(0, height - hair, width, hair);
}

- (UIView *)hitTest:(CGPoint)point withEvent:(UIEvent *)event {
    if (_small) {
        CGPoint inside = [self convertPoint:point toView:_pill];
        return CGRectContainsPoint(CGRectInset(_pill.bounds, -12, -12), inside) ? _open : self;
    }
    return [super hitTest:point withEvent:event];
}

- (void)textFieldDidBeginEditing:(UITextField *)field {
    field.text = T3Text(_model[@"url"]);
    field.textAlignment = NSTextAlignmentLeft;
    dispatch_async(dispatch_get_main_queue(), ^{ [field selectAll:nil]; });
}

- (void)textFieldDidEndEditing:(UITextField *)field {
    field.textAlignment = NSTextAlignmentCenter;
    field.text = T3Text(_model[@"host"]);
}

- (BOOL)textFieldShouldReturn:(UITextField *)field {
    NSString *typed = field.text;
    [field resignFirstResponder];
    self.typed(typed);
    return YES;
}

@end
