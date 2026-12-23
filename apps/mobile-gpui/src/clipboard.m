#import <UIKit/UIKit.h>

bool t3_write_context(const uint8_t *textBytes, size_t textSize,
                      const uint8_t *fragmentBytes, size_t fragmentSize,
                      uint64_t generation, void (*expire)(uint64_t)) {
    if (!NSThread.isMainThread || !textSize) return false;
    @autoreleasepool {
        NSString *text = [[NSString alloc] initWithBytes:textBytes length:textSize encoding:NSUTF8StringEncoding];
        if (!text) return false;
        NSMutableDictionary *item = [@{@"public.utf8-plain-text": text} mutableCopy];
        if (fragmentSize) {
            NSData *data = [NSData dataWithBytes:fragmentBytes length:fragmentSize];
            NSString *fragment = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
            NSString *attribute = [fragment stringByAddingPercentEncodingWithAllowedCharacters:NSCharacterSet.alphanumericCharacterSet];
            if (!attribute) return false;
            NSString *escaped = [text stringByReplacingOccurrencesOfString:@"&" withString:@"&amp;"];
            escaped = [escaped stringByReplacingOccurrencesOfString:@"<" withString:@"&lt;"];
            escaped = [escaped stringByReplacingOccurrencesOfString:@">" withString:@"&gt;"];
            NSString *html = [NSString stringWithFormat:@"<pre data-t3-context-fragment=\"%@\">%@</pre>", attribute, escaped];
            item[@"app.t3.context-fragment"] = data;
            item[@"public.html"] = [html dataUsingEncoding:NSUTF8StringEncoding];
        }
        UIPasteboard *board = UIPasteboard.generalPasteboard;
        NSInteger before = board.changeCount;
        board.items = @[item];
        if (board.changeCount == before) return false;
        if (generation) {
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 3600LL * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
                expire(generation);
            });
        }
        return true;
    }
}
