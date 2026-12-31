#import "native.h"

extern void t3_file_place(UIView *host, uint64_t identifier, const float *r, UIView *(^make)(void));

// The small live page over a thread. A tap opens it full screen.
@interface T3PreviewFloat : UIView
@end

@implementation T3PreviewFloat {
    T3PreviewPage *_page;
    UIActivityIndicatorView *_spinner;
    UIButton *_open, *_close;
}

- (instancetype)initWithPage:(T3PreviewPage *)page {
    if (!(self = [super init])) return nil;
    _page = page;
    self.layer.cornerRadius = 13;
    self.clipsToBounds = YES;
    page.view.userInteractionEnabled = NO;
    [self addSubview:page.view];
    _spinner = [UIActivityIndicatorView new];
    [self addSubview:_spinner];
    uint64_t identifier = page.identifier;
    _open = [UIButton buttonWithType:UIButtonTypeCustom];
    [_open addAction:[UIAction actionWithHandler:^(UIAction *_) {
        T3Tell(identifier, @{@"type": @"tap", @"id": @"open"});
    }] forControlEvents:UIControlEventTouchUpInside];
    [self addSubview:_open];
    _close = [UIButton buttonWithType:UIButtonTypeCustom];
    [_close addAction:[UIAction actionWithHandler:^(UIAction *_) {
        T3Tell(identifier, @{@"type": @"tap", @"id": @"close"});
    }] forControlEvents:UIControlEventTouchUpInside];
    UIImageSymbolConfiguration *size = [UIImageSymbolConfiguration configurationWithPointSize:9.5
                                                                                       weight:UIImageSymbolWeightSemibold];
    [_close setImage:[UIImage systemImageNamed:@"xmark" withConfiguration:size] forState:UIControlStateNormal];
    _close.tintColor = UIColor.whiteColor;
    _close.backgroundColor = [UIColor colorWithWhite:0 alpha:0.55];
    _close.layer.cornerRadius = 10.5;
    [self addSubview:_close];
    [self dress:page.small];
    if (!UIAccessibilityIsReduceMotionEnabled()) {
        self.alpha = 0;
        [UIView animateWithDuration:0.18 animations:^{ self.alpha = 1; }];
    }
    return self;
}

- (void)dress:(T3Json *)model {
    T3Json *theme = T3Object(model[@"theme"]);
    self.backgroundColor = T3Color(theme, @"bg");
    _spinner.color = T3Color(theme, @"text");
    if (T3Yes(model[@"spin"])) [_spinner startAnimating];
    else [_spinner stopAnimating];
    _page.view.hidden = T3Yes(model[@"cover"]);
    _open.accessibilityLabel = T3Text(model[@"open"]);
    _open.accessibilityHint = T3Text(model[@"hint"]);
    _close.accessibilityLabel = T3Text(model[@"close"]);
    [_page showPdf:T3Text(model[@"pdf"]) words:T3Object(model[@"pdfWords"]) theme:theme];
}

- (void)layoutSubviews {
    [super layoutSubviews];
    _page.view.frame = _open.frame = self.bounds;
    _spinner.center = CGPointMake(CGRectGetMidX(self.bounds), CGRectGetMidY(self.bounds));
    _close.frame = CGRectMake(self.bounds.size.width - 26.25, 5.25, 21, 21);
}

- (UIView *)hitTest:(CGPoint)point withEvent:(UIEvent *)event {
    if (CGRectContainsPoint(CGRectInset(_close.frame, -8, -8), point)) return _close;
    return CGRectContainsPoint(self.bounds, point) ? _open : nil;
}

@end

void T3DressFloat(T3PreviewPage *page, T3Json *model) {
    page.small = model;
    UIView *view = page.view.superview;
    if ([view isKindOfClass:T3PreviewFloat.class]) [(T3PreviewFloat *)view dress:model];
}

void t3_preview_place(void *view, uint64_t identifier, const float *rects) {
    T3PreviewPage *page = [T3PreviewPage find:identifier];
    if (!page) return;
    t3_file_place((__bridge UIView *)view, identifier | 1ull << 63, rects,
                  ^UIView *{ return [[T3PreviewFloat alloc] initWithPage:page]; });
}
