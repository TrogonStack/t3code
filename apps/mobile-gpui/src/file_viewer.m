#import <UIKit/UIKit.h>
#import <objc/runtime.h>

// UIKit views that GPUI places in its page. One that a frame does not paint is taken away.
@interface T3FileClip : UIView
@property(nonatomic, strong) UIView *content;
@property(nonatomic) BOOL painted;
@end
@implementation T3FileClip
@end

static char fileClipsKey;

void t3_file_place(UIView *host, uint64_t identifier, const float *r, UIView *(^make)(void)) {
    NSMutableDictionary<NSNumber *, T3FileClip *> *clips = objc_getAssociatedObject(host, &fileClipsKey);
    if (!clips) {
        clips = [NSMutableDictionary dictionary];
        objc_setAssociatedObject(host, &fileClipsKey, clips, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    T3FileClip *clip = clips[@(identifier)];
    if (!clip) {
        UIView *content = make();
        if (!content) return;
        clip = [T3FileClip new];
        clip.clipsToBounds = YES;
        clip.content = content;
        [clip addSubview:content];
        [host insertSubview:clip atIndex:0];
        clips[@(identifier)] = clip;
    }
    clip.painted = YES;
    [UIView performWithoutAnimation:^{
        clip.frame = CGRectMake(r[4], r[5], r[6], r[7]);
        clip.content.frame = CGRectMake(r[0] - r[4], r[1] - r[5], r[2], r[3]);
    }];
}

void t3_file_views_end(UIView *host) {
    NSMutableDictionary<NSNumber *, T3FileClip *> *clips = objc_getAssociatedObject(host, &fileClipsKey);
    for (NSNumber *key in clips.allKeys) {
        T3FileClip *clip = clips[key];
        if (!clip.painted) {
            [clip removeFromSuperview];
            [clips removeObjectForKey:key];
        }
        clip.painted = NO;
    }
}

static UIColor *fileColor(uint32_t rgb) {
    return [UIColor colorWithRed:((rgb >> 16) & 255) / 255.0
                           green:((rgb >> 8) & 255) / 255.0
                            blue:(rgb & 255) / 255.0
                           alpha:1];
}

// Scrolls sideways when lines do not wrap. The text view inside scrolls up and down.
@interface T3FileText : UIScrollView
@property(nonatomic, strong) UITextView *text;
@property(nonatomic) CGFloat widest;
@end
@implementation T3FileText
- (void)layoutSubviews {
    [super layoutSubviews];
    CGFloat width = MAX(self.widest, self.bounds.size.width);
    CGRect frame = CGRectMake(0, 0, width, self.bounds.size.height);
    if (!CGRectEqualToRect(self.text.frame, frame)) {
        self.text.frame = frame;
        self.contentSize = frame.size;
    }
}
@end

typedef struct {
    float size;
    float row;
    float columns;
    float bottom;
    uint32_t color;
    bool wrap;
} T3FileTextStyle;

void t3_file_text(UIView *host, uint64_t identifier, const float *rects, const char *family,
                  const T3FileTextStyle *style, const uint8_t *bytes, size_t length,
                  const uint32_t *marks, size_t count) {
    t3_file_place(host, identifier, rects, ^UIView * {
        NSString *source = [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding];
        if (!source) return nil;
        UIFont *font = [UIFont fontWithName:@(family) size:style->size]
            ?: [UIFont monospacedSystemFontOfSize:style->size weight:UIFontWeightRegular];
        CGFloat advance = [@"0" sizeWithAttributes:@{NSFontAttributeName : font}].width;
        NSMutableParagraphStyle *lines = [NSMutableParagraphStyle new];
        lines.minimumLineHeight = style->row;
        lines.maximumLineHeight = style->row;
        lines.tabStops = @[];
        lines.defaultTabInterval = advance * 4;
        NSMutableAttributedString *shown = [[NSMutableAttributedString alloc]
            initWithString:source
                attributes:@{
                    NSFontAttributeName : font,
                    NSForegroundColorAttributeName : fileColor(style->color),
                    NSParagraphStyleAttributeName : lines,
                    NSBaselineOffsetAttributeName : @(MAX(0, (style->row - font.lineHeight) / 2)),
                }];
        for (size_t i = 0; i < count; i++) {
            const uint32_t *mark = marks + i * 4;
            NSRange range = NSMakeRange(mark[0], mark[1]);
            if (NSMaxRange(range) > source.length) break;
            [shown addAttribute:NSForegroundColorAttributeName value:fileColor(mark[2]) range:range];
            UIFontDescriptorSymbolicTraits traits = (mark[3] & 1 ? UIFontDescriptorTraitItalic : 0)
                | (mark[3] & 2 ? UIFontDescriptorTraitBold : 0);
            UIFontDescriptor *look = traits ? [font.fontDescriptor fontDescriptorWithSymbolicTraits:traits] : nil;
            if (look) [shown addAttribute:NSFontAttributeName value:[UIFont fontWithDescriptor:look size:0] range:range];
        }
        T3FileText *view = [T3FileText new];
        view.widest = style->wrap ? 0 : MIN(32000, ceil(style->columns * advance) + 32);
        view.bounces = NO;
        view.directionalLockEnabled = YES;
        view.contentInsetAdjustmentBehavior = UIScrollViewContentInsetAdjustmentNever;
        UITextView *text = [UITextView new];
        text.editable = NO;
        text.selectable = YES;
        text.backgroundColor = UIColor.clearColor;
        text.contentInsetAdjustmentBehavior = UIScrollViewContentInsetAdjustmentNever;
        text.textContainer.lineFragmentPadding = 0;
        text.textContainerInset = UIEdgeInsetsMake(8, 12, style->bottom, 12);
        text.attributedText = shown;
        view.text = text;
        [view addSubview:text];
        return view;
    });
}
