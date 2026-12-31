#import "native.h"

UIMenu *T3Menu(NSArray<T3Json *> *items, void (^pressed)(NSString *));
void T3DressControl(UIButton *button, T3Json *item, T3Json *theme, void (^pressed)(NSString *));

@interface T3PreviewBar : UIView
@property(nonatomic, copy) void (^pressed)(NSString *);
@property(nonatomic, copy) void (^typed)(NSString *);
@property(nonatomic, copy) void (^expanded)(void);
@property(nonatomic) CGFloat safeTop;
@property(nonatomic) BOOL small;
@property(nonatomic, readonly) CGFloat height;
@property(nonatomic, readonly) BOOL editing;
@property(nonatomic, readonly) UIColor *ink;
- (void)show:(T3Json *)model theme:(T3Json *)theme page:(UIColor *)page;
@end
