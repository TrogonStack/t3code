#import "bar.h"
#import <CoreMotion/CoreMotion.h>
#import <objc/runtime.h>

static UIButton *pill(T3Json *theme, NSString *label, NSString *tone, BOOL off, void (^action)(void)) {
    BOOL primary = [tone isEqualToString:@"primary"], bare = [tone isEqualToString:@"text"];
    UIButtonConfiguration *look = [UIButtonConfiguration plainButtonConfiguration];
    look.contentInsets = NSDirectionalEdgeInsetsMake(0, 21, 0, 21);
    look.background.backgroundColor = off ? T3Color(theme, @"subtleStrong")
        : primary ? T3Color(theme, @"accent") : bare ? UIColor.clearColor : T3Color(theme, @"subtle");
    look.background.cornerRadius = 22;
    look.titleLineBreakMode = NSLineBreakByTruncatingTail;
    look.attributedTitle = [[NSAttributedString alloc] initWithString:label ?: @"" attributes:@{
        NSFontAttributeName: T3Font(theme, 16, UIFontWeightMedium),
        NSForegroundColorAttributeName: T3Color(theme, off ? @"muted" : primary ? @"onPrimary" : bare ? @"link" : @"text"),
    }];
    UIButton *button = [UIButton buttonWithConfiguration:look primaryAction:
        [UIAction actionWithHandler:^(UIAction *_) { action(); }]];
    button.enabled = !off;
    button.alpha = off ? 0.5 : 1;
    [button.heightAnchor constraintGreaterThanOrEqualToConstant:44].active = YES;
    return button;
}

static UIStackView *column(CGFloat gap, UIStackViewAlignment alignment) {
    UIStackView *rows = [UIStackView new];
    rows.axis = UILayoutConstraintAxisVertical;
    rows.alignment = alignment;
    rows.spacing = gap;
    rows.translatesAutoresizingMaskIntoConstraints = NO;
    return rows;
}

static void pin(UIView *child, UIView *parent, CGFloat x, CGFloat y) {
    child.translatesAutoresizingMaskIntoConstraints = NO;
    [parent addSubview:child];
    [NSLayoutConstraint activateConstraints:@[
        [child.topAnchor constraintEqualToAnchor:parent.topAnchor constant:y],
        [child.bottomAnchor constraintEqualToAnchor:parent.bottomAnchor constant:-y],
        [child.leadingAnchor constraintEqualToAnchor:parent.leadingAnchor constant:x],
        [child.trailingAnchor constraintEqualToAnchor:parent.trailingAnchor constant:-x],
    ]];
}

static UITextField *input(T3Json *theme, T3Json *field) {
    UITextField *input = [UITextField new];
    input.font = T3Font(theme, 14, UIFontWeightRegular);
    input.textColor = T3Color(theme, @"text");
    input.backgroundColor = T3Color(theme, @"input");
    input.layer.borderColor = T3Color(theme, @"inputLine").CGColor;
    input.layer.borderWidth = 1;
    input.layer.cornerRadius = 7;
    input.leftView = [[UIView alloc] initWithFrame:CGRectMake(0, 0, 10.5, 1)];
    input.leftViewMode = UITextFieldViewModeAlways;
    input.autocorrectionType = UITextAutocorrectionTypeNo;
    input.autocapitalizationType = UITextAutocapitalizationTypeNone;
    input.text = T3Text(field[@"value"]);
    input.secureTextEntry = T3Yes(field[@"secure"]);
    input.accessibilityLabel = T3Text(field[@"label"]);
    if (T3Yes(field[@"hint"])) {
        input.attributedPlaceholder = [[NSAttributedString alloc]
            initWithString:T3Text(field[@"label"]) ?: @""
                attributes:@{NSForegroundColorAttributeName: T3Color(theme, @"placeholder")}];
    }
    [input.heightAnchor constraintGreaterThanOrEqualToConstant:T3Yes(field[@"hint"]) ? 48 : 36].active = YES;
    return input;
}

@interface T3Choices : UITableViewController <UIAdaptivePresentationControllerDelegate>
@property(nonatomic) T3Json *menu;
@property(nonatomic) T3Json *theme;
@property(nonatomic, copy) void (^chosen)(NSInteger);
@end

@implementation T3Choices
- (void)viewDidLoad {
    [super viewDidLoad];
    self.title = T3Text(self.menu[@"title"]);
    self.tableView.backgroundColor = T3Color(self.theme, @"bg");
    self.tableView.separatorColor = T3Color(self.theme, @"line");
    __weak T3Choices *me = self;
    self.navigationItem.rightBarButtonItem = [[UIBarButtonItem alloc]
        initWithBarButtonSystemItem:UIBarButtonSystemItemClose
                      primaryAction:[UIAction actionWithHandler:^(UIAction *_) { me.chosen(-1); }]];
}
- (NSInteger)tableView:(UITableView *)table numberOfRowsInSection:(NSInteger)section {
    return (NSInteger)T3List(self.menu[@"options"]).count;
}
- (UITableViewCell *)tableView:(UITableView *)table cellForRowAtIndexPath:(NSIndexPath *)path {
    UITableViewCell *cell = [table dequeueReusableCellWithIdentifier:@"option"]
        ?: [[UITableViewCell alloc] initWithStyle:UITableViewCellStyleDefault reuseIdentifier:@"option"];
    T3Json *option = T3List(self.menu[@"options"])[(NSUInteger)path.row];
    BOOL off = T3Yes(option[@"disabled"]);
    cell.backgroundColor = UIColor.clearColor;
    cell.tintColor = T3Color(self.theme, @"text");
    cell.textLabel.text = T3Text(option[@"label"]);
    cell.textLabel.numberOfLines = 0;
    cell.textLabel.font = T3Font(self.theme, 16, UIFontWeightRegular);
    cell.textLabel.textColor = T3Color(self.theme, off ? @"muted" : @"text");
    cell.selectionStyle = off ? UITableViewCellSelectionStyleNone : UITableViewCellSelectionStyleDefault;
    cell.accessibilityTraits = off ? UIAccessibilityTraitNotEnabled : UIAccessibilityTraitButton;
    cell.accessoryType = [self.menu[@"selected"] isEqual:@(path.row)]
        ? UITableViewCellAccessoryCheckmark : UITableViewCellAccessoryNone;
    return cell;
}
- (void)tableView:(UITableView *)table didSelectRowAtIndexPath:(NSIndexPath *)path {
    if (!T3Yes(T3List(self.menu[@"options"])[(NSUInteger)path.row][@"disabled"])) self.chosen(path.row);
}
- (void)presentationControllerDidDismiss:(UIPresentationController *)controller {
    self.chosen(-1);
}
@end

@implementation T3PreviewController {
    T3PreviewPage *_page;
    T3Json *_model;
    T3PreviewBar *_bar;
    UIView *_control, *_notice, *_card, *_veil;
    UIView *_open, *_shut;
    NSArray<UITextField *> *_fields;
    T3Choices *_choices;
    UIColor *_pageColor;
    BOOL _scrolled, _hidden, _device;
    CMMotionManager *_motion;
    NSTimeInterval _jolt, _shaken;
}

- (instancetype)initWithPage:(T3PreviewPage *)page {
    if (!(self = [super init])) return nil;
    _page = page;
    page.controller = self;
    self.modalPresentationStyle = UIModalPresentationOverFullScreen;
    self.modalPresentationCapturesStatusBarAppearance = YES;
    return self;
}

- (void)tell:(NSString *)type with:(NSDictionary *)more {
    NSMutableDictionary *event = [@{@"type": type} mutableCopy];
    [event addEntriesFromDictionary:more ?: @{}];
    T3Tell(_page.identifier, event);
}

- (void)pressed:(NSString *)identifier {
    [self tell:@"tap" with:@{@"id": identifier ?: @""}];
}

- (void (^)(NSString *))press {
    __weak T3PreviewController *me = self;
    return ^(NSString *identifier) { [me pressed:identifier]; };
}

- (void)show:(T3Json *)model {
    [self loadViewIfNeeded];
    T3Json *old = _model, *theme = T3Object(model[@"theme"]);
    BOOL dressed = ![theme isEqual:old[@"theme"]];
    BOOL (^changed)(NSString *) = ^BOOL(NSString *part) {
        id before = old[part], now = model[part];
        return dressed || !(before == now || [before isEqual:now]);
    };
    _model = model;
    self.overrideUserInterfaceStyle = T3Yes(theme[@"light"]) ? UIUserInterfaceStyleLight : UIUserInterfaceStyleDark;
    self.view.backgroundColor = T3Color(theme, @"bg");
    if (_page.view.superview != self.view) [self.view insertSubview:_page.view atIndex:0];
    if (T3Object(model[@"bar"])) {
        [self showBar];
    } else {
        [_bar removeFromSuperview];
        _bar = nil;
    }
    if (changed(@"control")) [self showControl:T3Object(model[@"control"]) theme:theme];
    if (changed(@"notice")) [self showNotice:T3Object(model[@"notice"]) theme:theme];
    if (changed(@"card")) [self showCard:T3Object(model[@"card"]) old:T3Object(old[@"card"]) theme:theme];
    if (changed(@"select")) [self showSelect:T3Object(model[@"select"]) theme:theme];
    [_page showPdf:T3Text(model[@"pdf"]) words:T3Object(model[@"pdfWords"]) theme:theme];
    _device = T3Object(model[@"device"]) != nil;
    if (changed(@"device")) [self showDevice:T3Object(model[@"device"]) theme:theme];
    [self follow];
    [self setNeedsStatusBarAppearanceUpdate];
    [self.view setNeedsLayout];
}

- (void)showBar {
    if (!_bar) {
        __weak T3PreviewController *me = self;
        _bar = [T3PreviewBar new];
        _bar.pressed = [self press];
        _bar.typed = ^(NSString *text) { [me tell:@"address" with:@{@"text": text ?: @""}]; };
        _bar.expanded = ^{ [me scrolled:NO]; };
        [self.view addSubview:_bar];
    }
    T3Json *bar = _model[@"bar"];
    [_bar show:bar theme:_model[@"theme"] page:T3Yes(bar[@"tinted"]) ? _pageColor : nil];
    if (T3Yes(bar[@"tinted"]) && _pageColor) self.view.backgroundColor = _pageColor;
}

- (void)scrolled:(BOOL)down {
    _scrolled = down;
    [self shrink];
}

- (void)shrink {
    if (!_bar) return;
    BOOL small = _scrolled && !T3Yes(_model[@"bar"][@"hold"]) && !_bar.editing;
    if (_bar.small == small) return;
    [self.view setNeedsLayout];
    _bar.small = small;
}

- (void)tinted:(UIColor *)color {
    if (color == _pageColor || [color isEqual:_pageColor]) return;
    _pageColor = color;
    if (!_bar) return;
    self.view.backgroundColor = T3Color(_model[@"theme"], @"bg");
    [self showBar];
    [self setNeedsStatusBarAppearanceUpdate];
}

- (void)showControl:(T3Json *)control theme:(T3Json *)theme {
    [_control removeFromSuperview];
    _control = nil;
    if (!control) return;
    _control = [UIView new];
    UILabel *label = T3Label(theme, T3Text(control[@"text"]), 13, UIFontWeightRegular, @"muted");
    label.textAlignment = NSTextAlignmentNatural;
    UIStackView *row = [[UIStackView alloc] initWithArrangedSubviews:@[ label ]];
    row.alignment = UIStackViewAlignmentCenter;
    row.spacing = 7;
    T3Json *button = T3Object(control[@"button"]);
    if (button) [row addArrangedSubview:[self button:button theme:theme]];
    pin(row, _control, 10.5, 7);
    UIView *line = [UIView new];
    line.backgroundColor = T3Color(theme, @"line");
    line.translatesAutoresizingMaskIntoConstraints = NO;
    [_control addSubview:line];
    [NSLayoutConstraint activateConstraints:@[
        [line.leadingAnchor constraintEqualToAnchor:_control.leadingAnchor],
        [line.trailingAnchor constraintEqualToAnchor:_control.trailingAnchor],
        [line.bottomAnchor constraintEqualToAnchor:_control.bottomAnchor],
        [line.heightAnchor constraintEqualToConstant:1],
    ]];
    [self.view addSubview:_control];
}

- (UIButton *)button:(T3Json *)button theme:(T3Json *)theme {
    __weak T3PreviewController *me = self;
    NSString *identifier = T3Text(button[@"id"]);
    UIButton *made = pill(theme, T3Text(button[@"label"]), T3Text(button[@"tone"]), T3Yes(button[@"off"]),
                          ^{ [me pressed:identifier]; });
    [made setContentCompressionResistancePriority:UILayoutPriorityRequired forAxis:UILayoutConstraintAxisHorizontal];
    [made setContentHuggingPriority:UILayoutPriorityRequired forAxis:UILayoutConstraintAxisHorizontal];
    return made;
}

- (void)showNotice:(T3Json *)notice theme:(T3Json *)theme {
    [_notice removeFromSuperview];
    _notice = nil;
    if (!notice) return;
    _notice = [UIView new];
    _notice.backgroundColor = T3Color(theme, @"bg");
    NSString *title = T3Text(notice[@"title"]), *text = T3Text(notice[@"text"]);
    UIStackView *rows = column(title ? 7 : 14, UIStackViewAlignmentCenter);
    if (T3Yes(notice[@"spin"])) {
        UIActivityIndicatorView *spinner = [UIActivityIndicatorView new];
        spinner.color = T3Color(theme, @"text");
        [spinner startAnimating];
        [rows addArrangedSubview:spinner];
    }
    if (title) {
        UILabel *label = T3Label(theme, title, 18, UIFontWeightBold, @"text");
        label.accessibilityTraits = UIAccessibilityTraitHeader;
        [rows addArrangedSubview:label];
    }
    if (text) [rows addArrangedSubview:[self words:text size:title ? 16 : 14 code:NO theme:theme]];
    NSString *code = T3Text(notice[@"code"]);
    if (code) {
        __weak T3PreviewController *me = self;
        UIView *box = [UIView new];
        box.backgroundColor = T3Color(theme, @"subtle");
        box.layer.cornerRadius = 10.5;
        box.layer.borderWidth = 1;
        box.layer.borderColor = T3Color(theme, @"line").CGColor;
        UIStackView *inside = column(7, UIStackViewAlignmentCenter);
        inside.axis = UILayoutConstraintAxisHorizontal;
        UITextView *command = [self words:code size:14 code:YES theme:theme];
        command.textAlignment = NSTextAlignmentNatural;
        UILabel *copy = T3Label(theme, T3Text(notice[@"copy"]), 13, UIFontWeightRegular, @"muted");
        [copy setContentHuggingPriority:UILayoutPriorityRequired forAxis:UILayoutConstraintAxisHorizontal];
        [copy setContentCompressionResistancePriority:UILayoutPriorityRequired
                                              forAxis:UILayoutConstraintAxisHorizontal];
        [inside addArrangedSubview:command];
        [inside addArrangedSubview:copy];
        pin(inside, box, 14, 10.5);
        box.isAccessibilityElement = YES;
        box.accessibilityTraits = UIAccessibilityTraitButton;
        box.accessibilityLabel = T3Text(notice[@"copyLabel"]);
        UIButton *over = [UIButton buttonWithType:UIButtonTypeSystem];
        [over addAction:[UIAction actionWithHandler:^(UIAction *_) { [me pressed:@"copy"]; }]
            forControlEvents:UIControlEventTouchUpInside];
        pin(over, box, 0, 0);
        [rows addArrangedSubview:box];
        [box.widthAnchor constraintEqualToAnchor:rows.widthAnchor].active = YES;
    }
    T3Json *button = T3Object(notice[@"button"]);
    if (button) {
        [rows addArrangedSubview:[self button:button theme:theme]];
        if (title && rows.arrangedSubviews.count > 1) {
            [rows setCustomSpacing:17.5 afterView:rows.arrangedSubviews[rows.arrangedSubviews.count - 2]];
        }
    }
    NSString *debug = T3Text(notice[@"debug"]);
    if (debug) [rows addArrangedSubview:[self words:debug size:11 code:YES theme:theme]];
    [_notice addSubview:rows];
    NSLayoutConstraint *wide = [rows.widthAnchor constraintEqualToAnchor:_notice.widthAnchor
                                                                constant:title ? -56 : -42];
    wide.priority = UILayoutPriorityDefaultHigh;
    [NSLayoutConstraint activateConstraints:@[
        [rows.centerXAnchor constraintEqualToAnchor:_notice.centerXAnchor],
        [rows.centerYAnchor constraintEqualToAnchor:_notice.centerYAnchor],
        [rows.widthAnchor constraintLessThanOrEqualToConstant:392],
        wide,
    ]];
    [self.view addSubview:_notice];
}

- (UITextView *)words:(NSString *)text size:(CGFloat)size code:(BOOL)code theme:(T3Json *)theme {
    UITextView *view = [UITextView new];
    view.editable = view.scrollEnabled = NO;
    view.backgroundColor = UIColor.clearColor;
    view.textContainerInset = UIEdgeInsetsZero;
    view.textContainer.lineFragmentPadding = 0;
    view.textAlignment = NSTextAlignmentCenter;
    view.font = code ? [UIFont monospacedSystemFontOfSize:size weight:UIFontWeightRegular]
                     : T3Font(theme, size, UIFontWeightRegular);
    view.textColor = T3Color(theme, code && size > 11 ? @"text" : @"muted");
    view.text = text;
    return view;
}

- (void)showCard:(T3Json *)card old:(T3Json *)old theme:(T3Json *)theme {
    NSArray<NSString *> *typed = [card[@"key"] isEqual:old[@"key"]] ? [_fields valueForKey:@"text"] : nil;
    [_card removeFromSuperview];
    _card = nil;
    _fields = nil;
    if (!card) return;
    _card = [UIView new];
    _card.backgroundColor = T3Color(theme, @"subtle");
    _card.layer.cornerRadius = 10.5;
    _card.layer.borderWidth = 1;
    _card.layer.borderColor = T3Color(theme, @"line").CGColor;
    UIStackView *rows = column(10.5, UIStackViewAlignmentFill);
    UILabel *text = T3Label(theme, T3Text(card[@"text"]), 14, UIFontWeightRegular, @"text");
    text.textAlignment = NSTextAlignmentNatural;
    [rows addArrangedSubview:text];
    NSMutableArray *fields = [NSMutableArray array];
    [T3List(card[@"fields"]) enumerateObjectsUsingBlock:^(T3Json *field, NSUInteger at, BOOL *stop) {
        UITextField *made = input(theme, field);
        if (at < typed.count) made.text = typed[at];
        [fields addObject:made];
        [rows addArrangedSubview:made];
    }];
    _fields = fields;
    NSString *note = T3Text(card[@"note"]);
    if (note) {
        UILabel *label = T3Label(theme, note, 13, UIFontWeightRegular, @"muted");
        label.textAlignment = NSTextAlignmentNatural;
        [rows addArrangedSubview:label];
    }
    NSArray *buttons = T3List(card[@"buttons"]);
    if (buttons.count) {
        UIStackView *row = [[UIStackView alloc] initWithArrangedSubviews:@[ [UIView new] ]];
        row.spacing = 10.5;
        __weak T3PreviewController *me = self;
        for (T3Json *button in buttons) {
            NSString *identifier = T3Text(button[@"id"]) ?: @"";
            [row addArrangedSubview:pill(theme, T3Text(button[@"label"]), T3Text(button[@"tone"]),
                                         T3Yes(button[@"off"]), ^{ [me answer:identifier]; })];
        }
        [rows addArrangedSubview:row];
    }
    pin(rows, _card, 14, 14);
    [self.view addSubview:_card];
}

- (void)answer:(NSString *)identifier {
    NSMutableArray *fields = [NSMutableArray array];
    for (UITextField *field in _fields) [fields addObject:field.text ?: @""];
    [self.view endEditing:YES];
    [self tell:@"answer" with:@{@"id": identifier, @"fields": fields}];
}

- (void)showSelect:(T3Json *)select theme:(T3Json *)theme {
    if (_choices) {
        [_choices.navigationController.presentingViewController dismissViewControllerAnimated:YES completion:nil];
        _choices = nil;
    }
    if (!select) return;
    __weak T3PreviewController *me = self;
    _choices = [[T3Choices alloc] initWithStyle:UITableViewStylePlain];
    _choices.menu = select;
    _choices.theme = theme;
    _choices.chosen = ^(NSInteger index) { [me tell:@"select" with:@{@"index": @(index)}]; };
    UINavigationController *sheet = [[UINavigationController alloc] initWithRootViewController:_choices];
    sheet.overrideUserInterfaceStyle = self.overrideUserInterfaceStyle;
    sheet.presentationController.delegate = _choices;
    sheet.sheetPresentationController.detents = @[
        UISheetPresentationControllerDetent.mediumDetent, UISheetPresentationControllerDetent.largeDetent,
    ];
    UIViewController *top = self;
    while (top.presentedViewController && !top.presentedViewController.beingDismissed) top = top.presentedViewController;
    [top presentViewController:sheet animated:YES completion:nil];
}

- (void)showDevice:(T3Json *)device theme:(T3Json *)theme {
    for (UIView *view in @[ _veil ?: UIView.new, _open ?: UIView.new, _shut ?: UIView.new ]) {
        [view removeFromSuperview];
    }
    _veil = _open = _shut = nil;
    if (!device) return;
    if (!T3Yes(device[@"input"])) _hidden = NO;
    __weak T3PreviewController *me = self;
    UIButton *veil = [UIButton buttonWithType:UIButtonTypeCustom];
    veil.backgroundColor = [UIColor colorWithWhite:0 alpha:0.3];
    veil.accessibilityLabel = T3Text(device[@"hide"]);
    [veil addAction:[UIAction actionWithHandler:^(UIAction *_) { [me hide:YES]; }]
        forControlEvents:UIControlEventTouchUpInside];
    _veil = veil;
    NSArray *(^controls)(NSArray<T3Json *> *) = ^NSArray *(NSArray<T3Json *> *items) {
        NSMutableArray *made = [NSMutableArray array];
        for (T3Json *item in items) {
            UIButton *button = [UIButton buttonWithType:UIButtonTypeSystem];
            T3DressControl(button, item, theme, ^(NSString *identifier) {
                if ([identifier isEqualToString:@"show-controls"]) [me hide:NO];
                else [me pressed:identifier];
            });
            [button.widthAnchor constraintEqualToConstant:44].active = YES;
            [button.heightAnchor constraintEqualToConstant:44].active = YES;
            [made addObject:button];
        }
        return made;
    };
    UIView *(^surface)(NSArray *) = ^UIView *(NSArray *views) {
        UIVisualEffectView *glass = T3GlassView(YES);
        UIStackView *row = [[UIStackView alloc] initWithArrangedSubviews:views];
        row.spacing = 3.5;
        row.alignment = UIStackViewAlignmentCenter;
        pin(row, glass.contentView, 3.5, 3.5);
        [self.view addSubview:glass];
        return glass;
    };
    [self.view addSubview:_veil];
    UILabel *name = T3Label(theme, T3Text(device[@"name"]), 16, UIFontWeightMedium, @"text");
    name.numberOfLines = 1;
    [name setContentHuggingPriority:1 forAxis:UILayoutConstraintAxisHorizontal];
    [name setContentCompressionResistancePriority:1 forAxis:UILayoutConstraintAxisHorizontal];
    NSArray *close = controls(T3List(device[@"left"]));
    _open = surface([[close arrayByAddingObject:name] arrayByAddingObjectsFromArray:controls(T3List(device[@"right"]))]);
    _shut = surface(controls(T3List(device[@"small"])));
    [self settle];
}

- (void)hide:(BOOL)hidden {
    if (_hidden == hidden || !_open) return;
    _hidden = hidden;
    [UIView animateWithDuration:hidden ? 0.12 : 0.16 animations:^{ [self settle]; }];
}

- (void)settle {
    BOOL input = T3Yes(_model[@"device"][@"input"]);
    _veil.alpha = input && !_hidden ? 1 : 0;
    _open.alpha = _hidden ? 0 : 1;
    _shut.alpha = _hidden ? 1 : 0;
    _open.accessibilityElementsHidden = _hidden;
    _shut.accessibilityElementsHidden = !_hidden;
}

// Two jolts close together show or hide the controls, like in the original app.
- (void)follow {
    BOOL wanted = _device && T3Yes(_model[@"device"][@"live"]);
    if (!wanted) {
        [_motion stopAccelerometerUpdates];
        _motion = nil;
        return;
    }
    if (_motion) return;
    _motion = [CMMotionManager new];
    if (!_motion.accelerometerAvailable) return;
    _motion.accelerometerUpdateInterval = 0.05;
    __weak T3PreviewController *me = self;
    [_motion startAccelerometerUpdatesToQueue:NSOperationQueue.mainQueue
                                  withHandler:^(CMAccelerometerData *data, NSError *error) {
        CMAcceleration a = data.acceleration;
        if (data && sqrt(a.x * a.x + a.y * a.y + a.z * a.z) >= 1.8) [me jolted:data.timestamp];
    }];
}

- (void)jolted:(NSTimeInterval)now {
    if (now - _shaken < 1) return;
    if (_jolt == 0 || now - _jolt > 0.6) {
        _jolt = now;
        return;
    }
    _jolt = 0;
    _shaken = now;
    [[UISelectionFeedbackGenerator new] selectionChanged];
    [self hide:!_hidden];
}

- (void)viewSafeAreaInsetsDidChange {
    [super viewSafeAreaInsetsDidChange];
    [self.view setNeedsLayout];
}

- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    CGRect all = self.view.bounds;
    UIEdgeInsets safe = self.view.safeAreaInsets;
    CGFloat width = all.size.width;
    if (_device) {
        _page.view.frame = _notice.frame = _veil.frame = all;
        CGFloat top = MAX(safe.top, 12);
        _open.frame = CGRectMake(10.5 + safe.left, top, width - 21 - safe.left - safe.right, 51);
        CGFloat small = [_shut isKindOfClass:UIVisualEffectView.class]
            ? 3.5 * (T3List(_model[@"device"][@"small"]).count + 1) + 44 * T3List(_model[@"device"][@"small"]).count : 0;
        _shut.frame = CGRectMake((width - small) / 2, top, small, 51);
        [self.view bringSubviewToFront:_veil];
        [self.view bringSubviewToFront:_open];
        [self.view bringSubviewToFront:_shut];
        return;
    }
    _bar.safeTop = safe.top;
    CGFloat y = _bar.height;
    _bar.frame = CGRectMake(0, 0, width, y);
    if (_page.local) {
        _page.view.frame = all;
        _page.top = safe.top + 56;
        _page.bottom = safe.bottom;
    } else {
        if (_control) {
            CGFloat high = [_control systemLayoutSizeFittingSize:CGSizeMake(width, 0)
                                   withHorizontalFittingPriority:UILayoutPriorityRequired
                                         verticalFittingPriority:UILayoutPriorityFittingSizeLevel].height;
            _control.frame = CGRectMake(0, y, width, high);
            y += high;
        }
        _page.view.frame = CGRectMake(safe.left, y, width - safe.left - safe.right, all.size.height - y);
    }
    _notice.frame = CGRectMake(0, y, width, all.size.height - y);
    if (_card) {
        CGFloat wide = width - 21 - safe.left - safe.right;
        CGFloat high = [_card systemLayoutSizeFittingSize:CGSizeMake(wide, 0)
                            withHorizontalFittingPriority:UILayoutPriorityRequired
                                  verticalFittingPriority:UILayoutPriorityFittingSizeLevel].height;
        _card.frame = CGRectMake(10.5 + safe.left, _bar.height + 56, wide, high);
        [self.view bringSubviewToFront:_card];
    }
    [self.view bringSubviewToFront:_bar];
}

- (UIStatusBarStyle)preferredStatusBarStyle {
    if (_bar) return _bar.ink == UIColor.whiteColor ? UIStatusBarStyleLightContent : UIStatusBarStyleDarkContent;
    return T3Yes(_model[@"theme"][@"light"]) ? UIStatusBarStyleDarkContent : UIStatusBarStyleLightContent;
}

- (BOOL)prefersStatusBarHidden {
    return _device;
}

- (BOOL)prefersHomeIndicatorAutoHidden {
    return _device;
}

- (void)viewDidAppear:(BOOL)animated {
    [super viewDidAppear:animated];
    [self setNeedsUpdateOfHomeIndicatorAutoHidden];
}

- (void)dealloc {
    [_motion stopAccelerometerUpdates];
}

@end
