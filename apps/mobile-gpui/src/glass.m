#import <UIKit/UIKit.h>
#import <objc/runtime.h>

enum { T3Dock, T3Compose, T3Menu, T3Back, T3Scroll, T3Actions, T3Keyboard, T3SurfaceCount };
enum { T3ComposeIcon = 4, T3BackIcon, T3ScrollIcon, T3ActionIcon, T3KeyboardIcon = T3ActionIcon + 7, T3IconCount };
enum { T3Viewport = -3, T3Indicator, T3Heading };

@interface T3Glass : NSObject {
@public
    UIVisualEffectView *surfaces[T3SurfaceCount];
    UIImageView *icons[T3IconCount];
    UIView *viewport, *indicator;
    UILabel *heading;
    UIImageView *check;
    NSMutableArray<UILabel *> *rows;
    NSUInteger rowCount;
    float weights[T3IconCount];
    uint32_t tints[T3IconCount];
    unsigned visibleSurfaces, visibleIcons;
    BOOL hasCheck, hasIndicator;
}
@end
@implementation T3Glass
@end

static char glassKey;
static T3Glass *glass(void *host) {
    return objc_getAssociatedObject((__bridge UIView *)host, &glassKey);
}

static UIVisualEffect *material(void) {
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 260000
    if (@available(iOS 26.0, *)) {
        return [UIGlassEffect effectWithStyle:UIGlassEffectStyleRegular];
    }
#endif
    return [UIBlurEffect effectWithStyle:UIBlurEffectStyleSystemMaterial];
}

static UIImage *symbol(NSString *name, CGFloat size) {
    return [UIImage systemImageNamed:name
                   withConfiguration:[UIImageSymbolConfiguration configurationWithPointSize:size]];
}

void t3_glass_begin(void *host) {
    T3Glass *g = glass(host);
    if (!g) return;
    g->visibleSurfaces = g->visibleIcons = 0;
    g->rowCount = 0;
    g->hasCheck = g->hasIndicator = NO;
}

void t3_glass_surface(void *host, int slot, float x, float y, float w, float h, bool light) {
    if (slot < 0 || slot >= T3SurfaceCount) return;
    UIView *view = (__bridge UIView *)host;
    T3Glass *g = glass(host);
    if (!g) {
        g = [T3Glass new];
        objc_setAssociatedObject(view, &glassKey, g, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    UIVisualEffectView *surface = g->surfaces[slot];
    if (!surface) {
        surface = [[UIVisualEffectView alloc] initWithEffect:material()];
        surface.userInteractionEnabled = NO;
        surface.accessibilityElementsHidden = YES;
        CGFloat radius = slot == T3Menu ? 30 : h / 2;
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 260000
        if (@available(iOS 26.0, *)) {
            surface.cornerConfiguration = [UICornerConfiguration configurationWithRadius:
                [UICornerRadius fixedRadius:radius]];
        } else
#endif
        {
            surface.layer.cornerRadius = radius;
            surface.clipsToBounds = YES;
            surface.layer.borderWidth = 0.5;
            surface.layer.borderColor = [UIColor colorWithWhite:1 alpha:0.18].CGColor;
        }
        g->surfaces[slot] = surface;
    }
    g->visibleSurfaces |= 1u << slot;
    UIUserInterfaceStyle style = light ? UIUserInterfaceStyleLight : UIUserInterfaceStyleDark;
    if (surface.overrideUserInterfaceStyle != style) surface.overrideUserInterfaceStyle = style;
    CGRect frame = CGRectMake(x, y, w, h);
    if (!CGRectEqualToRect(surface.frame, frame)) surface.frame = frame;
    if (!surface.superview) {
        if (slot != T3Menu && g->surfaces[T3Menu].superview == view) {
            [view insertSubview:surface belowSubview:g->surfaces[T3Menu]];
        } else {
            [view addSubview:surface];
        }
    }
}

// Match the compact tab bar's 24-in-28 template, including the inset around the glyph.
UIImage *T3DockIcon(NSString *name, NSString *fallback, CGFloat box) {
    UIImage *source = [UIImage systemImageNamed:name] ?: [UIImage systemImageNamed:fallback];
    if (!source) return nil;
    CGFloat scale = box * (24.0 / 28.0) / MAX(source.size.width, source.size.height);
    CGFloat w = source.size.width * scale, h = source.size.height * scale;
    UIGraphicsImageRenderer *renderer = [[UIGraphicsImageRenderer alloc] initWithSize:CGSizeMake(box, box)];
    UIImage *image = [renderer imageWithActions:^(UIGraphicsImageRendererContext * __unused context) {
        [source drawInRect:CGRectMake((box - w) / 2, (box - h) / 2, w, h)];
    }];
    return [image imageWithRenderingMode:UIImageRenderingModeAlwaysTemplate];
}

void t3_glass_icon(void *host, int icon, uint32_t tint, float x, float y, float w, float h,
                   float weight, bool selected) {
    static NSString *const names[] = {
        @"text.bubble", @"arrow.triangle.branch", @"chart.bar.xaxis", @"gearshape", @"square.and.pencil",
        @"chevron.left", @"chevron.down",
        @"point.topleft.down.curvedto.point.bottomright.up", @"desktopcomputer", @"folder", @"person.2",
        @"ellipsis", @"terminal", @"square.and.arrow.up", @"keyboard"
    };
    static NSString *const fallback[] = {
        @"message", @"folder", @"chart.bar", @"gear", @"pencil", @"chevron.backward", @"chevron.down",
        @"arrow.triangle.branch", @"display", @"folder", @"person", @"ellipsis", @"chevron.right",
        @"square.and.arrow.up", @"keyboard"
    };
    T3Glass *g = glass(host);
    if (!g || icon < 0 || icon >= T3IconCount) return;
    UIVisualEffectView *surface = g->surfaces[icon == T3KeyboardIcon ? T3Keyboard
                                              : icon >= T3ActionIcon ? T3Actions
                                              : icon == T3ComposeIcon ? T3Compose
                                              : icon == T3BackIcon ? T3Back
                                              : icon == T3ScrollIcon ? T3Scroll : T3Dock];
    if (!surface) return;
    UIImageView *image = g->icons[icon];
    if (!image) {
        CGFloat box = icon == T3ComposeIcon ? 28 : 24;
        UIImage *drawn = icon == T3ScrollIcon
            ? [UIImage systemImageNamed:names[icon] withConfiguration:
                  [UIImageSymbolConfiguration configurationWithPointSize:15 weight:UIImageSymbolWeightMedium]]
            : icon >= T3ActionIcon
            ? [[UIImage systemImageNamed:names[icon]] ?: [UIImage systemImageNamed:fallback[icon]]
                  imageWithConfiguration:
                  [UIImageSymbolConfiguration configurationWithPointSize:17 weight:UIImageSymbolWeightMedium
                                                                    scale:UIImageSymbolScaleLarge]]
            : icon == T3BackIcon
            ? [UIImage systemImageNamed:names[icon] withConfiguration:
                  [UIImageSymbolConfiguration configurationWithPointSize:17 weight:UIImageSymbolWeightSemibold
                                                                    scale:UIImageSymbolScaleLarge]]
            : T3DockIcon(names[icon], fallback[icon], box);
        image = [[UIImageView alloc] initWithImage:drawn];
        if (icon == 0) image.highlightedImage = T3DockIcon(@"text.bubble.fill", @"message.fill", box);
        image.contentMode = UIViewContentModeCenter;
        g->tints[icon] = UINT32_MAX;
        [surface.contentView addSubview:image];
        g->icons[icon] = image;
    }
    g->visibleIcons |= 1u << icon;
    CGRect frame = CGRectMake(x - surface.frame.origin.x, y - surface.frame.origin.y, w, h);
    if (!CGRectEqualToRect(image.frame, frame)) {
        image.frame = frame;
        image.layer.cornerRadius = h / 2;
    }
    BOOL light = surface.overrideUserInterfaceStyle == UIUserInterfaceStyleLight;
    float shade = light ? weight : -weight;
    if (g->weights[icon] != shade) {
        g->weights[icon] = shade;
        image.backgroundColor = weight > 0 ? [UIColor colorWithWhite:light ? 1 : 0 alpha:0.52 * weight] : nil;
    }
    if (image.highlighted != selected) image.highlighted = selected;
    if (g->tints[icon] != tint) {
        g->tints[icon] = tint;
        image.tintColor = [UIColor colorWithRed:((tint >> 16) & 255) / 255.0
                                         green:((tint >> 8) & 255) / 255.0
                                          blue:(tint & 255) / 255.0 alpha:1];
    }
}

void t3_glass_label(void *host, int index, float x, float y, float w, float h,
                    const char *utf8, bool selected) {
    T3Glass *g = glass(host);
    if (!g || !g->surfaces[T3Menu]) return;
    UIVisualEffectView *menu = g->surfaces[T3Menu];
    CGRect frame = CGRectMake(x - menu.frame.origin.x, y - menu.frame.origin.y, w, h);
    if (index == T3Viewport) {
        if (!g->viewport) {
            g->viewport = [UIView new];
            g->viewport.clipsToBounds = YES;
            g->rows = [NSMutableArray new];
            g->check = [[UIImageView alloc] initWithImage:symbol(@"checkmark", 14)];
            g->check.tintColor = UIColor.labelColor;
            g->check.contentMode = UIViewContentModeCenter;
            [g->viewport addSubview:g->check];
            [menu.contentView addSubview:g->viewport];
        }
        g->viewport.frame = frame;
        return;
    }
    if (index == T3Indicator) {
        if (!g->indicator) {
            g->indicator = [UIView new];
            g->indicator.backgroundColor = UIColor.secondaryLabelColor;
            g->indicator.layer.cornerRadius = w / 2;
            [menu.contentView addSubview:g->indicator];
        }
        g->indicator.frame = frame;
        g->hasIndicator = YES;
        return;
    }
    if (!utf8) return;
    UILabel *label;
    if (index == T3Heading) {
        if (!g->heading) {
            g->heading = [UILabel new];
            g->heading.numberOfLines = 0;
            g->heading.font = [UIFont systemFontOfSize:13];
            g->heading.textColor = UIColor.secondaryLabelColor;
            [menu.contentView addSubview:g->heading];
        }
        label = g->heading;
        label.frame = frame;
    } else {
        if (!g->viewport) return;
        // The pool tracks the largest viewport, not the number of projects.
        if (g->rowCount == g->rows.count) {
            label = [UILabel new];
            label.font = [UIFont systemFontOfSize:17];
            label.lineBreakMode = NSLineBreakByTruncatingTail;
            [g->viewport addSubview:label];
            [g->rows addObject:label];
        }
        label = g->rows[g->rowCount++];
        frame = CGRectOffset(frame, -g->viewport.frame.origin.x, -g->viewport.frame.origin.y);
        label.frame = UIEdgeInsetsInsetRect(frame, UIEdgeInsetsMake(0, 41, 0, 17));
        if (selected) {
            g->check.frame = CGRectMake(frame.origin.x + 17, frame.origin.y, 17, h);
            g->hasCheck = YES;
        }
    }
    NSString *text = [NSString stringWithUTF8String:utf8];
    if (![label.text isEqualToString:text]) label.text = text;
}

void t3_glass_end(void *host) {
    T3Glass *g = glass(host);
    if (!g) return;
    for (int i = 0; i < T3SurfaceCount; i++) {
        if (!(g->visibleSurfaces & (1u << i))) [g->surfaces[i] removeFromSuperview];
    }
    for (int i = 0; i < T3IconCount; i++) {
        BOOL hidden = !(g->visibleIcons & (1u << i));
        if (g->icons[i].hidden != hidden) g->icons[i].hidden = hidden;
    }
    if (!(g->visibleSurfaces & (1u << T3Menu))) return;
    g->indicator.hidden = !g->hasIndicator;
    g->check.hidden = !g->hasCheck;
    for (NSUInteger i = 0; i < g->rows.count; i++) g->rows[i].hidden = i >= g->rowCount;
}
