#import "native.h"
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <objc/runtime.h>

static void answer(uint64_t identifier, T3Json *command, NSString *type, NSString *error) {
    T3Tell(identifier, @{@"type": type, @"run": command[@"run"] ?: @0, @"error": error ?: NSNull.null});
}

static NSString *refusal(NSURLResponse *response, NSData *data, NSError *error) {
    if (error) return error.localizedDescription ?: @"";
    NSInteger status = [response isKindOfClass:NSHTTPURLResponse.class]
        ? ((NSHTTPURLResponse *)response).statusCode : 200;
    if (status >= 200 && status < 300) return nil;
    return (data ? [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] : nil) ?: @"";
}

static NSURLSession *session(void) {
    static NSURLSession *session;
    if (!session) {
        NSURLSessionConfiguration *configuration = NSURLSessionConfiguration.ephemeralSessionConfiguration;
        configuration.timeoutIntervalForRequest = 120;
        session = [NSURLSession sessionWithConfiguration:configuration];
    }
    return session;
}

static NSURL *freshFolder(void) {
    NSURL *folder = [[NSURL fileURLWithPath:NSTemporaryDirectory()] URLByAppendingPathComponent:NSUUID.UUID.UUIDString];
    [NSFileManager.defaultManager createDirectoryAtURL:folder withIntermediateDirectories:YES attributes:nil error:nil];
    return folder;
}

static void save(uint64_t identifier, UIViewController *top, T3Json *command) {
    NSURL *url = [NSURL URLWithString:T3Text(command[@"url"]) ?: @""];
    if (!url) return answer(identifier, command, @"saved", @"");
    [[session() downloadTaskWithURL:url completionHandler:^(NSURL *file, NSURLResponse *response, NSError *error) {
        NSString *refused = refusal(response, nil, error);
        NSURL *folder = freshFolder();
        NSString *name = (T3Text(command[@"name"]) ?: @"").lastPathComponent;
        NSURL *place = [folder URLByAppendingPathComponent:name.length ? name : @"download"];
        NSError *failed = nil;
        if (!refused && ![NSFileManager.defaultManager moveItemAtURL:file toURL:place error:&failed]) {
            refused = failed.localizedDescription ?: @"";
        }
        dispatch_async(dispatch_get_main_queue(), ^{
            UIViewController *over = top;
            while (over.presentedViewController && !over.presentedViewController.beingDismissed) {
                over = over.presentedViewController;
            }
            if (refused || !over.view.window) {
                [NSFileManager.defaultManager removeItemAtURL:folder error:nil];
                if (refused) answer(identifier, command, @"saved", refused);
                return;
            }
            UIActivityViewController *sheet =
                [[UIActivityViewController alloc] initWithActivityItems:@[ place ] applicationActivities:nil];
            sheet.completionWithItemsHandler = ^(UIActivityType type, BOOL done, NSArray *items, NSError *error) {
                [NSFileManager.defaultManager removeItemAtURL:folder error:nil];
            };
            sheet.popoverPresentationController.sourceView = over.view;
            sheet.popoverPresentationController.sourceRect =
                CGRectMake(CGRectGetMidX(over.view.bounds), CGRectGetMidY(over.view.bounds), 1, 1);
            [over presentViewController:sheet animated:YES completion:nil];
        });
    }] resume];
}

void T3SaveDownload(uint64_t identifier, UIViewController *top, T3Json *command) {
    UIAlertController *alert = [UIAlertController alertControllerWithTitle:T3Text(command[@"title"])
                                                                   message:nil
                                                            preferredStyle:UIAlertControllerStyleAlert];
    [alert addAction:[UIAlertAction actionWithTitle:T3Text(command[@"later"])
                                              style:UIAlertActionStyleCancel handler:nil]];
    [alert addAction:[UIAlertAction actionWithTitle:T3Text(command[@"save"]) style:UIAlertActionStyleDefault
                                            handler:^(UIAlertAction *_) { save(identifier, top, command); }]];
    [top presentViewController:alert animated:YES completion:nil];
}

static void post(uint64_t identifier, T3Json *command, NSArray<NSURL *> *files) {
    NSURL *url = [NSURL URLWithString:T3Text(command[@"url"]) ?: @""];
    if (!url) return answer(identifier, command, @"sent", @"");
    NSString *mark = [@"t3-" stringByAppendingString:NSUUID.UUID.UUIDString];
    NSURL *folder = freshFolder();
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        // The form is put together on disk, so a large file never has to fit in memory.
        NSURL *form = [folder URLByAppendingPathComponent:@"form"];
        [NSFileManager.defaultManager createFileAtPath:form.path contents:nil attributes:nil];
        NSFileHandle *out = [NSFileHandle fileHandleForWritingToURL:form error:nil];
        NSError *failed = nil;
        void (^write)(NSString *) = ^(NSString *text) {
            [out writeData:[text dataUsingEncoding:NSUTF8StringEncoding] error:nil];
        };
        for (NSURL *file in files) {
            NSString *name = file.lastPathComponent ?: @"file";
            for (NSArray<NSString *> *swap in @[ @[ @"\"", @"%22" ], @[ @"\r", @"%0D" ], @[ @"\n", @"%0A" ] ]) {
                name = [name stringByReplacingOccurrencesOfString:swap[0] withString:swap[1]];
            }
            NSString *type = [UTType typeWithFilenameExtension:file.pathExtension].preferredMIMEType;
            write([NSString stringWithFormat:
                @"--%@\r\nContent-Disposition: form-data; name=\"file\"; filename=\"%@\"\r\nContent-Type: %@\r\n\r\n",
                mark, name, type ?: @"application/octet-stream"]);
            NSFileHandle *in = [NSFileHandle fileHandleForReadingFromURL:file error:&failed];
            while (!failed) {
                @autoreleasepool {
                    NSData *piece = [in readDataUpToLength:1 << 20 error:&failed];
                    if (!piece.length) break;
                    [out writeData:piece error:&failed];
                }
            }
            [in closeAndReturnError:nil];
            if (failed) break;
            write(@"\r\n");
        }
        write([NSString stringWithFormat:@"--%@--\r\n", mark]);
        [out closeAndReturnError:nil];
        for (NSURL *file in files) [NSFileManager.defaultManager removeItemAtURL:file error:nil];
        void (^finish)(NSString *) = ^(NSString *refused) {
            [NSFileManager.defaultManager removeItemAtURL:folder error:nil];
            dispatch_async(dispatch_get_main_queue(), ^{ answer(identifier, command, @"sent", refused); });
        };
        if (failed) return finish(failed.localizedDescription ?: @"");
        NSMutableURLRequest *request = [NSMutableURLRequest requestWithURL:url];
        request.HTTPMethod = @"POST";
        [request setValue:[@"multipart/form-data; boundary=" stringByAppendingString:mark]
            forHTTPHeaderField:@"Content-Type"];
        [[session() uploadTaskWithRequest:request fromFile:form
                        completionHandler:^(NSData *data, NSURLResponse *response, NSError *error) {
            finish(refusal(response, data, error));
        }] resume];
    });
}

@interface T3FilePicker : NSObject <UIDocumentPickerDelegate>
@property(nonatomic, copy) void (^done)(NSArray<NSURL *> *);
@end
@implementation T3FilePicker
- (void)documentPicker:(UIDocumentPickerViewController *)picker didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    self.done(urls);
}
- (void)documentPickerWasCancelled:(UIDocumentPickerViewController *)picker {
    self.done(@[]);
}
@end

void T3PickFiles(uint64_t identifier, UIViewController *top, T3Json *command) {
    if (!T3Yes(command[@"pick"])) return post(identifier, command, @[]);
    static char kept;
    T3FilePicker *picked = [T3FilePicker new];
    picked.done = ^(NSArray<NSURL *> *files) { post(identifier, command, files); };
    UIDocumentPickerViewController *picker =
        [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:@[ UTTypeItem ] asCopy:YES];
    picker.allowsMultipleSelection = T3Yes(command[@"multiple"]);
    picker.delegate = picked;
    objc_setAssociatedObject(picker, &kept, picked, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    [top presentViewController:picker animated:YES completion:nil];
}
