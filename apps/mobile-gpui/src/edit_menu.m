#import <UIKit/UIKit.h>
#import <objc/runtime.h>

typedef void (*T3EditResult)(void *, size_t);
static char menuKey;

API_AVAILABLE(ios(16.0))
@interface T3EditMenu : NSObject <UIEditMenuInteractionDelegate>
@property(nonatomic, weak) UIView *host;
@property(nonatomic, strong) UIEditMenuInteraction *interaction;
@property(nonatomic, copy) NSArray<NSString *> *labels;
@property(nonatomic) T3EditResult finish;
@property(nonatomic) void *context;
@end

@implementation T3EditMenu
- (void)complete:(NSUInteger)index {
    if (!self.finish) return;
    self.finish(self.context, index);
    self.finish = NULL;
}
- (void)dealloc {
    if (_finish) _finish(_context, NSNotFound);
}
- (UIMenu *)editMenuInteraction:(UIEditMenuInteraction *)interaction
          menuForConfiguration:(UIEditMenuConfiguration *)configuration
              suggestedActions:(NSArray<UIMenuElement *> *)suggestedActions {
    NSMutableArray *items = NSMutableArray.new;
    __weak T3EditMenu *menu = self;
    [self.labels enumerateObjectsUsingBlock:^(NSString *label, NSUInteger index, BOOL *stop) {
        [items addObject:[UIAction actionWithTitle:label image:nil identifier:nil handler:^(UIAction *action) {
            [menu complete:index];
        }]];
    }];
    return [UIMenu menuWithChildren:items];
}
- (void)editMenuInteraction:(UIEditMenuInteraction *)interaction
        willDismissMenuForConfiguration:(UIEditMenuConfiguration *)configuration
        animator:(id<UIEditMenuInteractionAnimating>)animator {
    [animator addCompletion:^{
        [self complete:NSNotFound];
        [self.host removeInteraction:interaction];
        if (objc_getAssociatedObject(self.host, &menuKey) == self)
            objc_setAssociatedObject(self.host, &menuKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }];
}
@end

bool t3_edit_menu(UIView *host, float x, float y, const char **titles, size_t count,
                  void *context, T3EditResult finish) {
    if (@available(iOS 16.0, *)) {
        if (!host.window || !count) return false;
        T3EditMenu *previous = objc_getAssociatedObject(host, &menuKey);
        if (previous) {
            [previous complete:NSNotFound];
            [previous.interaction dismissMenu];
            [host removeInteraction:previous.interaction];
        }
        T3EditMenu *menu = [T3EditMenu new];
        NSMutableArray *labels = NSMutableArray.new;
        for (size_t i=0; i<count; i++) [labels addObject:[NSString stringWithUTF8String:titles[i]]];
        menu.labels = labels;
        menu.host = host;
        menu.context = context;
        menu.finish = finish;
        menu.interaction = [[UIEditMenuInteraction alloc] initWithDelegate:menu];
        objc_setAssociatedObject(host, &menuKey, menu, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        [host addInteraction:menu.interaction];
        UIEditMenuConfiguration *configuration = [UIEditMenuConfiguration configurationWithIdentifier:nil sourcePoint:CGPointMake(x,y)];
        [menu.interaction presentEditMenuWithConfiguration:configuration];
        return true;
    }
    return false;
}
