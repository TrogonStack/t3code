#import <UIKit/UIKit.h>
#import <objc/runtime.h>

typedef void (*T3TerminalEvent)(void *, int, const char *, size_t);
typedef void (*T3TerminalRelease)(void *);
enum { T3TerminalTyped, T3TerminalPasted, T3TerminalFocused, T3TerminalBlurred };

static char inputKey;
static NSString *const sentinel = @"​";

static NSString *T3ControlSequence(NSString *input, UIKeyModifierFlags modifiers) {
    if ([input isEqualToString:UIKeyInputEscape]) return @"\x1b";
    if ([input isEqualToString:UIKeyInputUpArrow]) return @"\x1b[A";
    if ([input isEqualToString:UIKeyInputDownArrow]) return @"\x1b[B";
    if ([input isEqualToString:UIKeyInputRightArrow]) return @"\x1b[C";
    if ([input isEqualToString:UIKeyInputLeftArrow]) return @"\x1b[D";
    if ([input isEqualToString:@"\t"]) return modifiers & UIKeyModifierShift ? @"\x1b[Z" : @"\t";
    if (!(modifiers & UIKeyModifierControl) || !input.length) return nil;
    unichar key = [input.lowercaseString characterAtIndex:0], code;
    if (key >= 'a' && key <= 'z') code = key - 96;
    else switch (key) {
        case ' ': case '@': case '2': code = 0; break;
        case '[': case '3': code = 0x1b; break;
        case '\\': case '4': code = 0x1c; break;
        case ']': case '5': code = 0x1d; break;
        case '^': case '6': code = 0x1e; break;
        case '_': case '-': case '/': case '7': code = 0x1f; break;
        case '?': case '8': code = 0x7f; break;
        default: return nil;
    }
    return [NSString stringWithCharacters:&code length:1];
}

@class T3TerminalInput;

@interface T3TerminalField : UITextField
@property(nonatomic, weak) T3TerminalInput *input;
@end

/// Never takes a touch: GPUI owns the gestures. It holds the field, and answers the edit menu.
@interface T3TerminalInput : UIView <UITextFieldDelegate, UIEditMenuInteractionDelegate>
@property(nonatomic, strong) T3TerminalField *field;
@property(nonatomic, copy) NSString *sent;
@property(nonatomic) T3TerminalEvent event;
@property(nonatomic) T3TerminalRelease release_;
@property(nonatomic) void *context;
@property(nonatomic) BOOL writable;
@property(nonatomic, copy) NSString *text;
@property(nonatomic, copy) NSArray<NSString *> *labels;
@property(nonatomic, strong) UIFont *font;
- (void)emit:(NSString *)text kind:(int)kind;
- (void)pasteClipboard;
@end

@implementation T3TerminalField
- (NSArray<UIKeyCommand *> *)keyCommands {
    // While an IME composes, arrows, Tab and Escape pick or cancel candidates instead.
    if (self.markedTextRange) return nil;
    static NSArray<UIKeyCommand *> *commands;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        NSMutableArray *all = NSMutableArray.new;
        void (^add)(NSString *, UIKeyModifierFlags) = ^(NSString *input, UIKeyModifierFlags flags) {
            UIKeyCommand *command = [UIKeyCommand keyCommandWithInput:input modifierFlags:flags
                                                               action:@selector(hardwareKey:)];
            if (@available(iOS 15.0, *)) command.wantsPriorityOverSystemBehavior = YES;
            [all addObject:command];
        };
        for (NSString *input in @[UIKeyInputEscape, UIKeyInputUpArrow, UIKeyInputDownArrow,
                                  UIKeyInputLeftArrow, UIKeyInputRightArrow, @"\t"]) add(input, 0);
        add(@"\t", UIKeyModifierShift);
        NSString *control = @"abcdefghijklmnopqrstuvwxyz@[\\]^_-? ";
        for (NSUInteger i = 0; i < control.length; i++) {
            NSString *input = [control substringWithRange:NSMakeRange(i, 1)];
            add(input, UIKeyModifierControl);
            add(input, UIKeyModifierControl | UIKeyModifierShift);
        }
        // Without Shift only: Ctrl+Shift+/ is Ctrl+?, which sends a different control.
        NSString *plain = @"/2345678";
        for (NSUInteger i = 0; i < plain.length; i++)
            add([plain substringWithRange:NSMakeRange(i, 1)], UIKeyModifierControl);
        commands = all;
    });
    return commands;
}
- (void)hardwareKey:(UIKeyCommand *)command {
    NSString *sequence = command.input ? T3ControlSequence(command.input, command.modifierFlags) : nil;
    if (sequence) [self.input emit:sequence kind:T3TerminalTyped];
}
- (void)deleteBackward {
    UITextRange *selection = self.selectedTextRange;
    // Deleting the sentinel under a moved caret would erase the character before the kept text.
    if (!self.markedTextRange && selection.empty && [self.text hasPrefix:sentinel]
        && [self offsetFromPosition:self.beginningOfDocument toPosition:selection.start] == 1
        && [self offsetFromPosition:selection.start toPosition:self.endOfDocument] > 0) return;
    if (!self.markedTextRange && !self.hasText) [self.input emit:@"\x7f" kind:T3TerminalTyped];
    [super deleteBackward];
}
- (void)paste:(id)sender {
    if (self.markedTextRange) {
        [self unmarkText];
        [self sendActionsForControlEvents:UIControlEventEditingChanged];
    }
    [self.input pasteClipboard];
}
@end

@interface T3TerminalText : UIViewController
@property(nonatomic, copy) NSString *text;
@property(nonatomic, copy) NSString *buttonLabel;
@property(nonatomic, copy) NSString *label;
@property(nonatomic, strong) UIFont *font;
@end
@implementation T3TerminalText
- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.systemBackgroundColor;
    self.navigationItem.leftBarButtonItem =
        [[UIBarButtonItem alloc] initWithTitle:self.buttonLabel style:UIBarButtonItemStylePlain
                                        target:self action:@selector(copyAll)];
    self.navigationItem.rightBarButtonItem =
        [[UIBarButtonItem alloc] initWithBarButtonSystemItem:UIBarButtonSystemItemDone
                                                      target:self action:@selector(close)];
    UITextView *view = UITextView.new;
    view.text = self.text;
    view.font = self.font;
    view.textColor = UIColor.labelColor;
    view.backgroundColor = UIColor.systemBackgroundColor;
    view.editable = NO;
    view.selectable = YES;
    view.dataDetectorTypes = UIDataDetectorTypeLink;
    view.accessibilityLabel = self.label;
    view.textContainerInset = UIEdgeInsetsMake(16, 12, 16, 12);
    view.translatesAutoresizingMaskIntoConstraints = NO;
    [self.view addSubview:view];
    UILayoutGuide *safe = self.view.safeAreaLayoutGuide;
    [NSLayoutConstraint activateConstraints:@[
        [view.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor],
        [view.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor],
        [view.topAnchor constraintEqualToAnchor:safe.topAnchor],
        [view.bottomAnchor constraintEqualToAnchor:safe.bottomAnchor],
    ]];
}
- (void)copyAll {
    UIPasteboard.generalPasteboard.string = self.text;
    [self close];
}
- (void)close {
    [self dismissViewControllerAnimated:!UIAccessibilityIsReduceMotionEnabled() completion:nil];
}
@end

@implementation T3TerminalInput
- (BOOL)pointInside:(CGPoint)point withEvent:(UIEvent *)event { return NO; }
- (void)dealloc {
    if (_release_) _release_(_context);
}
- (void)emit:(NSString *)text kind:(int)kind {
    NSData *data = [text dataUsingEncoding:NSUTF8StringEncoding];
    if (self.event) self.event(self.context, kind, data.bytes, data.length);
}
- (void)reset {
    self.field.text = sentinel;
    self.sent = sentinel;
}
// Korean keyboards build a syllable by replacing the committed character before the cursor, so
// the field keeps what was sent. It compares code points: a Thai or Indic mark joins the
// previous grapheme, and line editors erase one code point for each DEL.
- (void)changed {
    if (self.field.markedTextRange) return;
    NSString *text = self.field.text ?: @"";
    NSData *now = [text dataUsingEncoding:NSUTF32LittleEndianStringEncoding];
    NSData *before = [self.sent dataUsingEncoding:NSUTF32LittleEndianStringEncoding];
    const uint32_t *a = now.bytes, *b = before.bytes;
    NSUInteger count = now.length / 4, old = before.length / 4, common = 0;
    while (common < count && common < old && a[common] == b[common]) common++;
    NSString *added = [[NSString alloc] initWithData:[now subdataWithRange:NSMakeRange(common * 4, (count - common) * 4)]
                                            encoding:NSUTF32LittleEndianStringEncoding] ?: @"";
    if ([added isEqualToString:@"\n"] || [added isEqualToString:@"\r\n"]) added = @"\r";
    NSString *erase = [@"" stringByPaddingToLength:old - common withString:@"\x7f" startingAtIndex:0];
    NSString *typed = [erase stringByAppendingString:added];
    if (typed.length) [self emit:typed kind:T3TerminalTyped];
    self.sent = text;
    // A Hangul syllable never spans whitespace; past the cap, keep the last character to compose onto.
    if (!text.length || [NSCharacterSet.whitespaceAndNewlineCharacterSet
                            characterIsMember:[text characterAtIndex:text.length - 1]]) {
        [self reset];
    } else if (text.length > 64) {
        NSRange last = [text rangeOfComposedCharacterSequenceAtIndex:text.length - 1];
        self.field.text = [sentinel stringByAppendingString:[text substringWithRange:last]];
        self.sent = self.field.text;
    }
}
- (void)began {
    [self reset];
    [self emit:@"" kind:T3TerminalFocused];
}
- (void)ended { [self emit:@"" kind:T3TerminalBlurred]; }
- (BOOL)textFieldShouldReturn:(UITextField *)field {
    if (field.markedTextRange) return NO;
    [self emit:@"\r" kind:T3TerminalTyped];
    [self reset];
    return NO;
}
// The space-bar trackpad can move the caret; typing before the sentinel would send it to the PTY.
- (void)textFieldDidChangeSelection:(UITextField *)field {
    UITextRange *selection = field.selectedTextRange;
    if (field.markedTextRange || !selection || ![field.text hasPrefix:sentinel]) return;
    UITextPosition *after = [field positionFromPosition:field.beginningOfDocument offset:1];
    if (!after || [field comparePosition:selection.start toPosition:after] != NSOrderedAscending) return;
    UITextPosition *end = [field comparePosition:selection.end toPosition:after] == NSOrderedAscending
        ? after : selection.end;
    field.selectedTextRange = [field textRangeFromPosition:after toPosition:end];
}
- (BOOL)canPaste { return self.writable && UIPasteboard.generalPasteboard.hasStrings; }
- (BOOL)canPerformAction:(SEL)action withSender:(id)sender {
    if (action == @selector(paste:)) return self.canPaste;
    return [super canPerformAction:action withSender:sender];
}
- (void)paste:(id)sender { [self pasteClipboard]; }
- (void)pasteClipboard {
    NSString *text = self.writable ? UIPasteboard.generalPasteboard.string : nil;
    if (text.length) [self emit:text kind:T3TerminalPasted];
}
static UIMenuElement *T3PasteCommand(NSArray<UIMenuElement *> *elements) {
    for (UIMenuElement *element in elements) {
        if ([element isKindOfClass:UICommand.class] && ((UICommand *)element).action == @selector(paste:))
            return element;
        if ([element isKindOfClass:UIMenu.class]) {
            UIMenuElement *found = T3PasteCommand(((UIMenu *)element).children);
            if (found) return found;
        }
    }
    return nil;
}
- (UIMenu *)editMenuInteraction:(UIEditMenuInteraction *)interaction
          menuForConfiguration:(UIEditMenuConfiguration *)configuration
              suggestedActions:(NSArray<UIMenuElement *> *)suggested API_AVAILABLE(ios(16.0)) {
    // The system Paste command reads the clipboard without a prompt; a custom action would not.
    NSMutableArray *items = NSMutableArray.new;
    UIMenuElement *paste = T3PasteCommand(suggested);
    if (paste) [items addObject:paste];
    if (self.text.length) {
        __weak T3TerminalInput *weak = self;
        [items addObject:[UIAction actionWithTitle:self.labels[0] image:[UIImage systemImageNamed:@"text.cursor"]
                                        identifier:nil handler:^(UIAction *action) { [weak selectText]; }]];
    }
    return items.count ? [UIMenu menuWithChildren:items] : nil;
}
- (void)selectText {
    UIViewController *top = self.window.rootViewController;
    if (!top || !self.text || top.presentedViewController) return;
    [self.field resignFirstResponder];
    T3TerminalText *page = T3TerminalText.new;
    page.text = self.text;
    page.font = self.font;
    page.title = self.labels[1];
    page.buttonLabel = self.labels[2];
    page.label = self.labels[3];
    UINavigationController *navigation = [[UINavigationController alloc] initWithRootViewController:page];
    navigation.modalPresentationStyle = UIModalPresentationPageSheet;
    navigation.overrideUserInterfaceStyle = self.overrideUserInterfaceStyle;
    [top presentViewController:navigation animated:!UIAccessibilityIsReduceMotionEnabled() completion:nil];
}
@end

static T3TerminalInput *T3Input(UIView *host) { return objc_getAssociatedObject(host, &inputKey); }

void t3_terminal_input_close(UIView *host) {
    T3TerminalInput *input = T3Input(host);
    if (!input) return;
    [input.field resignFirstResponder];
    input.event = NULL;
    [input removeFromSuperview];
    objc_setAssociatedObject(host, &inputKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

void t3_terminal_input_open(UIView *host, void *context, T3TerminalEvent event, T3TerminalRelease release) {
    t3_terminal_input_close(host);
    T3TerminalInput *input = [[T3TerminalInput alloc] initWithFrame:host.bounds];
    input.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    input.context = context;
    input.event = event;
    input.release_ = release;
    T3TerminalField *field = [[T3TerminalField alloc]
        initWithFrame:CGRectMake(host.bounds.size.width - 1, host.bounds.size.height + 8, 1, 1)];
    field.autoresizingMask = UIViewAutoresizingFlexibleLeftMargin | UIViewAutoresizingFlexibleTopMargin;
    field.alpha = 0.02;
    field.autocorrectionType = UITextAutocorrectionTypeNo;
    field.autocapitalizationType = UITextAutocapitalizationTypeNone;
    field.spellCheckingType = UITextSpellCheckingTypeNo;
    field.smartQuotesType = UITextSmartQuotesTypeNo;
    field.smartDashesType = UITextSmartDashesTypeNo;
    field.smartInsertDeleteType = UITextSmartInsertDeleteTypeNo;
    field.returnKeyType = UIReturnKeySend;
    field.input = input;
    field.delegate = input;
    input.field = field;
    [field addTarget:input action:@selector(changed) forControlEvents:UIControlEventEditingChanged];
    [field addTarget:input action:@selector(began) forControlEvents:UIControlEventEditingDidBegin];
    [field addTarget:input action:@selector(ended) forControlEvents:UIControlEventEditingDidEnd];
    [input reset];
    [input addSubview:field];
    [host addSubview:input];
    objc_setAssociatedObject(host, &inputKey, input, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
}

void t3_terminal_input_writable(UIView *host, bool writable) { T3Input(host).writable = writable; }

/// Text sent past the field leaves nothing to compose onto.
void t3_terminal_input_reset(UIView *host) { [T3Input(host) reset]; }

void t3_terminal_input_focus(UIView *host, bool focused) {
    T3TerminalField *field = T3Input(host).field;
    if (focused) [field becomeFirstResponder];
    else [field resignFirstResponder];
}

/// `labels`: the menu action, then the title, copy button and accessible name of the text page.
void t3_terminal_input_menu(UIView *host, float x, float y, const char *text, const char *family,
                            float size, bool light, const char **labels) {
    T3TerminalInput *input = T3Input(host);
    if (!input) return;
    input.text = text ? [NSString stringWithUTF8String:text] : nil;
    if (!input.text.length && !input.canPaste) return;
    NSMutableArray *names = NSMutableArray.new;
    for (int i = 0; i < 4; i++) [names addObject:[NSString stringWithUTF8String:labels[i]] ?: @""];
    input.labels = names;
    input.font = [UIFont fontWithName:[NSString stringWithUTF8String:family] ?: @"" size:size]
        ?: [UIFont monospacedSystemFontOfSize:size weight:UIFontWeightRegular];
    input.overrideUserInterfaceStyle = light ? UIUserInterfaceStyleLight : UIUserInterfaceStyleDark;
    if (@available(iOS 16.0, *)) {
        for (id<UIInteraction> old in [input.interactions copy])
            if ([old isKindOfClass:UIEditMenuInteraction.class]) [input removeInteraction:old];
        UIEditMenuInteraction *interaction = [[UIEditMenuInteraction alloc] initWithDelegate:input];
        [input addInteraction:interaction];
        [interaction presentEditMenuWithConfiguration:
            [UIEditMenuConfiguration configurationWithIdentifier:nil sourcePoint:CGPointMake(x, y)]];
    }
}
