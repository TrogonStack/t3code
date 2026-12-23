#import <UIKit/UIKit.h>
#import <WebKit/WebKit.h>

typedef NSDictionary<NSString *, id> T3Json;

NSString *T3Text(id value);
BOOL T3Yes(id value);
NSArray<T3Json *> *T3List(id value);
T3Json *T3Object(id value);
UIColor *T3Color(T3Json *theme, NSString *name);
UIFont *T3Font(T3Json *theme, CGFloat size, UIFontWeight weight);
UILabel *T3Label(T3Json *theme, NSString *text, CGFloat size, UIFontWeight weight, NSString *color);
void T3Tell(uint64_t identifier, NSDictionary *event);
UIVisualEffectView *T3GlassView(BOOL interactive);

// Lets its only child fill it.
@interface T3Fill : UIView
@end

@class T3PreviewController;

@interface T3PreviewPage : NSObject
@property(nonatomic, readonly) uint64_t identifier;
@property(nonatomic, readonly) T3Fill *view;
@property(nonatomic, readonly) BOOL local;
@property(nonatomic, weak) T3PreviewController *controller;
// What the small page over a thread shows, kept for when it is placed again.
@property(nonatomic) T3Json *small;
@property(nonatomic) CGFloat top;
@property(nonatomic) CGFloat bottom;
+ (instancetype)find:(uint64_t)identifier;
+ (instancetype)make:(uint64_t)identifier;
- (void)load:(T3Json *)command;
- (void)run:(NSString *)script;
- (void)go:(NSString *)way;
- (void)showPdf:(NSString *)address words:(T3Json *)words theme:(T3Json *)theme;
- (void)stop;
- (void)forget;
@end

@interface T3PreviewController : UIViewController
- (instancetype)initWithPage:(T3PreviewPage *)page;
- (void)show:(T3Json *)model;
- (void)scrolled:(BOOL)down;
- (void)tinted:(UIColor *)color;
@end

void T3DressFloat(T3PreviewPage *page, T3Json *model);
void T3SaveDownload(uint64_t identifier, UIViewController *top, T3Json *command);
void T3PickFiles(uint64_t identifier, UIViewController *top, T3Json *command);
