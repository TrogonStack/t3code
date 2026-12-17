#import <UIKit/UIKit.h>
#import <objc/runtime.h>

extern void t3_search_changed(void *host, const char *query);
extern void t3_search_submitted(void *host);

static char headerKey, wordmarkKey;

bool t3_search_supported(void) {
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 260000
    if (@available(iOS 26.0, *)) return true;
#endif
    return false;
}

// Use the same rasterized wordmark as GPUI, including during the search transition.
void t3_search_wordmark(void *host, const uint8_t *pixels, int width, int height) {
    NSData *data = [NSData dataWithBytes:pixels length:width * height * 4];
    CGDataProviderRef provider = CGDataProviderCreateWithCFData((__bridge CFDataRef)data);
    CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
    CGImageRef image = CGImageCreate(width, height, 8, 32, width * 4, space,
        kCGBitmapByteOrder32Little | (CGBitmapInfo)kCGImageAlphaPremultipliedFirst,
        provider, NULL, true, kCGRenderingIntentDefault);
    if (image) {
        UIImage *mark = [[UIImage imageWithCGImage:image] imageWithRenderingMode:UIImageRenderingModeAlwaysTemplate];
        objc_setAssociatedObject((__bridge UIView *)host, &wordmarkKey, mark, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        CGImageRelease(image);
    }
    CGColorSpaceRelease(space);
    CGDataProviderRelease(provider);
}

// UIKit needs an intrinsic title width in the editor bar. A full-width
// title competes with the integrated search item for the trailing space.
@interface T3SearchTitle : UIView
@property(nonatomic) CGSize fittingSize;
@end

@implementation T3SearchTitle
- (CGSize)intrinsicContentSize { return self.fittingSize; }
@end

static UIView *brand(UIView *host) {
    UIImage *mark = objc_getAssociatedObject(host, &wordmarkKey);
    T3SearchTitle *title = [T3SearchTitle new];
    title.isAccessibilityElement = YES;
    title.accessibilityLabel = @"T3 Code";
    title.accessibilityTraits = UIAccessibilityTraitHeader;
    UIImageView *logo = [[UIImageView alloc] initWithImage:mark];
    logo.tintColor = UIColor.labelColor;
    logo.contentMode = UIViewContentModeScaleAspectFit;
    logo.frame = CGRectMake(0, 8.5, 25, 15);
    [title addSubview:logo];

    UILabel *code = [UILabel new];
    code.attributedText = [[NSAttributedString alloc] initWithString:mark ? @"Code" : @"T3 Code"
        attributes:@{NSFontAttributeName: [UIFont systemFontOfSize:21 weight:UIFontWeightMedium],
                     NSForegroundColorAttributeName: UIColor.secondaryLabelColor,
                     NSKernAttributeName: @(-0.5)}];
    [code sizeToFit];
    code.frame = CGRectMake(mark ? 31 : 0, 0, ceil(code.bounds.size.width), 32);
    [title addSubview:code];

    UILabel *badge = [UILabel new];
    badge.attributedText = [[NSAttributedString alloc] initWithString:@"BETA"
        attributes:@{NSFontAttributeName: [UIFont systemFontOfSize:9 weight:UIFontWeightBold],
                     NSForegroundColorAttributeName: UIColor.secondaryLabelColor,
                     NSKernAttributeName: @0.9}];
    [badge sizeToFit];
    badge.frame = CGRectMake(CGRectGetMaxX(code.frame) + 6, 8.5, ceil(badge.bounds.size.width) + 12, 15);
    badge.textAlignment = NSTextAlignmentCenter;
    badge.backgroundColor = UIColor.tertiarySystemFillColor;
    badge.layer.cornerCurve = kCACornerCurveContinuous;
    badge.layer.cornerRadius = 7.5;
    badge.clipsToBounds = YES;
    [title addSubview:badge];
    title.fittingSize = CGSizeMake(CGRectGetMaxX(badge.frame), 32);
    title.frame = (CGRect){CGPointZero, title.fittingSize};

    // Match the native title guide used by the mobile clients for scroll-edge effects.
    UILabel *guide = [[UILabel alloc] initWithFrame:title.bounds];
    guide.isAccessibilityElement = NO;
    guide.userInteractionEnabled = NO;
    guide.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    [title addSubview:guide];
    return title;
}

// The navigation controller needs the whole safe area for presentation, but
// only the header belongs to UIKit. Leave filters, list gestures and tabs alone.
@interface T3SearchOverlay : UIView
@property(nonatomic) CGRect header;
@end

@implementation T3SearchOverlay
- (BOOL)pointInside:(CGPoint)point withEvent:(UIEvent *)event {
    return CGRectContainsPoint(self.header, point);
}
@end

@interface T3SearchHeader : UIViewController <UISearchControllerDelegate, UISearchBarDelegate>
@property(nonatomic, weak) UIView *host;
@property(nonatomic, weak) T3SearchOverlay *overlay;
@property(nonatomic) BOOL acceptingEdits;
@property(nonatomic) BOOL dismissingSearch;
@end

@implementation T3SearchHeader
- (void)willPresentSearchController:(UISearchController *)search {
    if (!_host || _acceptingEdits) return;
    _acceptingEdits = YES;
    t3_search_changed((__bridge void *)_host, (search.searchBar.text ?: @"").UTF8String);
}

- (void)searchBar:(UISearchBar *)bar textDidChange:(NSString *)text {
    if (_host && _acceptingEdits) t3_search_changed((__bridge void *)_host, text.UTF8String);
}

- (void)searchBarSearchButtonClicked:(UISearchBar *)bar {
    if (_host && _acceptingEdits) t3_search_submitted((__bridge void *)_host);
    [bar resignFirstResponder];
}

- (void)willDismissSearchController:(UISearchController *)search {
    _dismissingSearch = YES;
    // Ignore the empty edit UIKit may emit as the bar closes.
    if (!_acceptingEdits) return;
    _acceptingEdits = NO;
    if (_host) t3_search_changed((__bridge void *)_host, NULL);
}

- (void)didDismissSearchController:(UISearchController *)search {
    _dismissingSearch = NO;
    if (!_acceptingEdits) search.searchBar.text = @"";
}
@end

void t3_search_header(void *host, float x, float y, float w, float h, bool light,
                      const char *placeholder, const char *title, const char *initialQuery) {
    UIView *view = (__bridge UIView *)host;
    T3SearchHeader *header = objc_getAssociatedObject(view, &headerKey);
    UIUserInterfaceStyle style = light ? UIUserInterfaceStyleLight : UIUserInterfaceStyleDark;
    CGRect frame = CGRectMake(x, y, w, h);
    if (header) {
        header.overlay.header = frame;
        if (header.navigationController.overrideUserInterfaceStyle != style) {
            header.navigationController.overrideUserInterfaceStyle = style;
        }
        if (header.overlay.hidden) {
            header.host = view;
            [UIView performWithoutAnimation:^{
                UINavigationItem *item = header.navigationItem;
                NSString *name = [NSString stringWithUTF8String:title];
                NSString *hint = [NSString stringWithUTF8String:placeholder];
                if (![item.title isEqualToString:name]) item.title = name;
                UISearchBar *bar = item.searchController.searchBar;
                if (![bar.placeholder isEqualToString:hint]) bar.placeholder = hint;
                header.overlay.hidden = NO;
                [header.overlay layoutIfNeeded];
            }];
        }
        return;
    }
    UIViewController *parent = view.window.rootViewController;
    if (!parent) return;
    header = [T3SearchHeader new];
    header.host = view;
    header.definesPresentationContext = YES;
    header.view.backgroundColor = UIColor.clearColor;

    UISearchController *search = [[UISearchController alloc] initWithSearchResultsController:nil];
    search.delegate = header;
    search.hidesNavigationBarDuringPresentation = NO;
    search.obscuresBackgroundDuringPresentation = NO;
    search.searchBar.delegate = header;
    search.searchBar.autocapitalizationType = UITextAutocapitalizationTypeNone;
    search.searchBar.placeholder = [NSString stringWithUTF8String:placeholder];
    search.searchBar.searchTextField.accessibilityIdentifier = @"thread-search";

    UINavigationItem *item = header.navigationItem;
    // Set the style before installing the title. UIKit caches the title layout
    // when it first attaches, even if the item style changes later.
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 260000
    if (@available(iOS 26.0, *)) {
        item.style = UINavigationItemStyleEditor;
        item.searchBarPlacementAllowsToolbarIntegration = NO;
        item.preferredSearchBarPlacement = UINavigationItemSearchBarPlacementIntegratedButton;
    }
#endif
    item.largeTitleDisplayMode = UINavigationItemLargeTitleDisplayModeNever;
    item.title = [NSString stringWithUTF8String:title];
    item.titleView = brand(view);
    item.hidesSearchBarWhenScrolling = NO;
    item.searchController = search;

    UINavigationController *nav = [[UINavigationController alloc] initWithRootViewController:header];
    nav.overrideUserInterfaceStyle = style;
    UINavigationBarAppearance *appearance = [UINavigationBarAppearance new];
    [appearance configureWithTransparentBackground];
    nav.navigationBar.standardAppearance = appearance;
    nav.navigationBar.scrollEdgeAppearance = appearance;
    nav.navigationBar.tintColor = UIColor.labelColor;
    T3SearchOverlay *overlay = [[T3SearchOverlay alloc] initWithFrame:view.bounds];
    overlay.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    overlay.header = frame;
    header.overlay = overlay;
    [view addSubview:overlay];
    [parent addChildViewController:nav];
    nav.view.backgroundColor = UIColor.clearColor;
    nav.view.frame = overlay.bounds;
    nav.view.autoresizingMask = overlay.autoresizingMask;
    [overlay addSubview:nav.view];
    [nav didMoveToParentViewController:parent];
    objc_setAssociatedObject(view, &headerKey, header, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    [UIView performWithoutAnimation:^{ [nav.view layoutIfNeeded]; }];
    if (initialQuery) {
        // Restore results without sending a fresh search or requesting focus.
        search.searchBar.text = [NSString stringWithUTF8String:initialQuery];
        header.acceptingEdits = YES;
        [UIView performWithoutAnimation:^{ search.active = YES; }];
    }
}

void t3_search_set(void *host, const char *query) {
    T3SearchHeader *header = objc_getAssociatedObject((__bridge UIView *)host, &headerKey);
    UISearchController *search = header.navigationItem.searchController;
    if (query) {
        search.searchBar.text = [NSString stringWithUTF8String:query];
    } else if (header.acceptingEdits) {
        header.acceptingEdits = NO;
        header.dismissingSearch = YES;
        search.active = NO;
    }
}

void t3_search_hide(void *host, bool preserve) {
    UIView *view = (__bridge UIView *)host;
    T3SearchHeader *header = objc_getAssociatedObject(view, &headerKey);
    if (!header || (preserve && header.overlay.hidden)) return;
    header.host = nil;
    UISearchController *search = header.navigationItem.searchController;
    // Reuse only a settled title. UIKit can still be dismissing an inactive search.
    if (preserve && !header.acceptingEdits && !header.dismissingSearch && !search.active
        && !search.searchBar.searchTextField.isFirstResponder) {
        header.overlay.hidden = YES;
        return;
    }
    search.delegate = nil;
    search.searchBar.delegate = nil;
    [search.searchBar resignFirstResponder];
    [UIView performWithoutAnimation:^{ search.active = NO; }];
    UINavigationController *nav = header.navigationController;
    [nav willMoveToParentViewController:nil];
    [nav.view removeFromSuperview];
    [nav removeFromParentViewController];
    [header.overlay removeFromSuperview];
    objc_setAssociatedObject(view, &headerKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}
