#import <UIKit/UIKit.h>
#import <AVFoundation/AVFoundation.h>
#import <PhotosUI/PhotosUI.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <ImageIO/ImageIO.h>
#import <objc/runtime.h>

// File events transfer ownership of each staged file. Exactly one final event releases the Rust sender.
typedef NS_ENUM(uint8_t, T3Result) {
    T3Finished, T3File, T3PastedFile, T3Inline, T3Failed, T3TooLarge,
    T3TooMany, T3NoCamera, T3CameraDenied, T3EmptyClipboard, T3Fragment
};
typedef NS_ENUM(uint8_t, T3Source) { T3Camera, T3Library, T3Documents, T3Paste, T3PlainText };
typedef void (*T3AttachmentResult)(void *, T3Result, const char *, const char *, const char *, uint64_t);
static const uint64_t imageLimit = 10 * 1024 * 1024;

@interface T3AttachmentPicker : NSObject <UIDocumentPickerDelegate, PHPickerViewControllerDelegate, UIImagePickerControllerDelegate, UINavigationControllerDelegate>
@property(nonatomic) void *context;
@property(nonatomic) T3AttachmentResult emit;
@property(nonatomic) NSUInteger remaining;
@property(nonatomic) uint64_t fileLimit;
@property(nonatomic) T3Result failure;
@end

@implementation T3AttachmentPicker
- (void)finish {
    if (!_emit) return;
    T3AttachmentResult emit = _emit;
    _emit = NULL;
    emit(_context, _failure, NULL, NULL, NULL, 0);
}
- (void)dealloc {
    if (_emit) _emit(_context, T3Finished, NULL, NULL, NULL, 0);
}
- (void)fail:(T3Result)reason {
    _failure = reason;
    [self finish];
}
- (BOOL)canAdd {
    if (_remaining) return YES;
    _failure = T3TooMany;
    return NO;
}
- (NSURL *)destination {
    return [[NSURL fileURLWithPath:NSTemporaryDirectory() isDirectory:YES] URLByAppendingPathComponent:NSUUID.UUID.UUIDString];
}
- (void)stage:(NSURL *)url name:(NSString *)name mime:(NSString *)mime size:(uint64_t)size kind:(T3Result)kind {
    _remaining--;
    _emit(_context, kind, url.fileSystemRepresentation, name.UTF8String, mime.UTF8String, size);
}
- (void)save:(NSData *)data name:(NSString *)name mime:(NSString *)mime kind:(T3Result)kind {
    NSURL *url = [self destination];
    if (!data.length || ![data writeToURL:url options:NSDataWritingAtomic | NSDataWritingFileProtectionComplete error:nil]) {
        _failure = T3Failed;
        return;
    }
    [self stage:url name:name mime:mime size:data.length kind:kind];
}
- (void)saveImage:(UIImage *)image name:(NSString *)name {
    if (!image) { _failure = T3Failed; return; }
    CGFloat side = MAX(image.size.width, image.size.height) * image.scale;
    if (side > 3072) {
        CGSize size = CGSizeMake(3072 * image.size.width * image.scale / side, 3072 * image.size.height * image.scale / side);
        UIGraphicsImageRendererFormat *format = [UIGraphicsImageRendererFormat preferredFormat];
        format.scale = 1;
        UIGraphicsImageRenderer *renderer = [[UIGraphicsImageRenderer alloc] initWithSize:size format:format];
        image = [renderer imageWithActions:^(__unused UIGraphicsImageRendererContext *context) {
            [image drawInRect:(CGRect){CGPointZero, size}];
        }];
    }
    NSData *data = UIImageJPEGRepresentation(image, 0.88);
    if (data.length > imageLimit) data = UIImageJPEGRepresentation(image, 0.68);
    if (data.length > imageLimit) { _failure = T3TooLarge; return; }
    [self save:data name:[name.stringByDeletingPathExtension stringByAppendingPathExtension:@"jpg"] mime:@"image/jpeg" kind:T3File];
}
- (void)copyFile:(NSURL *)src photo:(BOOL)photo {
    NSNumber *size = nil;
    NSNumber *regular = nil;
    if (![src getResourceValue:&regular forKey:NSURLIsRegularFileKey error:nil] || !regular.boolValue ||
        ![src getResourceValue:&size forKey:NSURLFileSizeKey error:nil] || !size.unsignedLongLongValue) {
        _failure = T3Failed;
        return;
    }
    NSString *name = src.lastPathComponent;
    NSString *mime = [UTType typeWithFilenameExtension:src.pathExtension].preferredMIMEType ?: @"application/octet-stream";
    BOOL supported = [@[@"image/jpeg", @"image/png", @"image/webp", @"image/gif"] containsObject:mime];
    if (photo && (!supported || size.unsignedLongLongValue > imageLimit)) {
        CGImageSourceRef source = CGImageSourceCreateWithURL((__bridge CFURLRef)src, NULL);
        if (!source) { _failure = T3Failed; return; }
        NSDictionary *options = @{(__bridge NSString *)kCGImageSourceCreateThumbnailFromImageAlways:@YES,
                                  (__bridge NSString *)kCGImageSourceCreateThumbnailWithTransform:@YES,
                                  (__bridge NSString *)kCGImageSourceThumbnailMaxPixelSize:@3072};
        CGImageRef image = CGImageSourceCreateThumbnailAtIndex(source, 0, (__bridge CFDictionaryRef)options);
        CFRelease(source);
        if (!image) { _failure = T3Failed; return; }
        [self saveImage:[UIImage imageWithCGImage:image] name:name];
        CGImageRelease(image);
        return;
    }
    if (size.unsignedLongLongValue > (supported ? MAX(imageLimit, _fileLimit) : _fileLimit)) {
        _failure = T3TooLarge;
        return;
    }
    NSURL *dest = [self destination];
    NSFileManager *files = NSFileManager.defaultManager;
    if ([files copyItemAtURL:src toURL:dest error:nil] &&
        [files setAttributes:@{NSFileProtectionKey:NSFileProtectionComplete} ofItemAtPath:dest.path error:nil]) {
        [self stage:dest name:name mime:mime size:size.unsignedLongLongValue kind:T3File];
    } else {
        [files removeItemAtURL:dest error:nil];
        _failure = T3Failed;
    }
}
- (void)documentPickerWasCancelled:(UIDocumentPickerViewController *)controller {
    [self finish];
}
- (void)documentPicker:(UIDocumentPickerViewController *)controller didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        for (NSURL *src in urls) {
            if (![self canAdd]) break;
            @autoreleasepool {
                BOOL scoped = [src startAccessingSecurityScopedResource];
                NSFileCoordinator *coordinator = [[NSFileCoordinator alloc] initWithFilePresenter:nil];
                NSError *error = nil;
                [coordinator coordinateReadingItemAtURL:src options:0 error:&error byAccessor:^(NSURL *url) {
                    [self copyFile:url photo:NO];
                }];
                if (scoped) [src stopAccessingSecurityScopedResource];
                if (error) self.failure = T3Failed;
            }
        }
        [self finish];
    });
}
// NSItemProvider revokes its temporary file when the handler returns. Stage in picker order
// and load one item at a time to bound memory when iCloud returns several large assets.
- (void)load:(NSArray<NSItemProvider *> *)items index:(NSUInteger)i {
    if (i == items.count || ![self canAdd]) { [self finish]; return; }
    NSItemProvider *item = items[i];
    BOOL movie = [item hasItemConformingToTypeIdentifier:UTTypeMovie.identifier];
    NSString *type = movie ? UTTypeMovie.identifier : UTTypeImage.identifier;
    [item loadFileRepresentationForTypeIdentifier:type completionHandler:^(NSURL *url, __unused NSError *error) {
        @autoreleasepool {
            if (url) [self copyFile:url photo:!movie];
            else self.failure = T3Failed;
        }
        [self load:items index:i + 1];
    }];
}
- (void)picker:(PHPickerViewController *)picker didFinishPicking:(NSArray<PHPickerResult *> *)results {
    [picker dismissViewControllerAnimated:YES completion:nil];
    NSMutableArray *items = [NSMutableArray arrayWithCapacity:results.count];
    for (PHPickerResult *result in results) [items addObject:result.itemProvider];
    [self load:items index:0];
}
- (void)imagePickerControllerDidCancel:(UIImagePickerController *)picker {
    [picker dismissViewControllerAnimated:YES completion:nil];
    [self finish];
}
- (void)imagePickerController:(UIImagePickerController *)picker didFinishPickingMediaWithInfo:(NSDictionary<UIImagePickerControllerInfoKey,id> *)info {
    UIImage *image = info[UIImagePickerControllerOriginalImage];
    [picker dismissViewControllerAnimated:YES completion:nil];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        [self saveImage:image name:@"photo.jpg"];
        [self finish];
    });
}
- (void)paste:(BOOL)plain availableChars:(NSUInteger)available {
    UIPasteboard *board = UIPasteboard.generalPasteboard;
    if (!plain && board.string.length && board.string.length <= available) {
        NSData *fragment=[board dataForPasteboardType:@"app.t3.context-fragment"];
        if (!fragment.length) {
            NSData *html=[board dataForPasteboardType:@"public.html"];
            if (html.length && html.length <= 48004096) {
                NSString *source=[[NSString alloc] initWithData:html encoding:NSUTF8StringEncoding];
                NSRegularExpression *attribute=[NSRegularExpression regularExpressionWithPattern:@"^(?:\\s*<!DOCTYPE[^>]*>)?\\s*<(?:html|div|pre)\\b[^>]*\\bdata-t3-context-fragment=[\"']([^\"']+)[\"']" options:NSRegularExpressionCaseInsensitive error:nil];
                NSTextCheckingResult *match=source?[attribute firstMatchInString:source options:0 range:NSMakeRange(0,source.length)]:nil;
                if (match) fragment=[[[source substringWithRange:[match rangeAtIndex:1]] stringByRemovingPercentEncoding] dataUsingEncoding:NSUTF8StringEncoding];
            }
        }
        if (fragment.length && fragment.length<=64000000) {
            NSString *text=board.string;
            _emit(_context,T3Fragment,fragment.bytes,NULL,NULL,fragment.length);
            _emit(_context,T3Inline,text.UTF8String,NULL,NULL,[text lengthOfBytesUsingEncoding:NSUTF8StringEncoding]);
            [self finish];
            return;
        }
    }
    if (!plain && board.hasImages) {
        NSMutableArray *providers = [NSMutableArray new];
        for (NSItemProvider *item in board.itemProviders) {
            if ([item hasItemConformingToTypeIdentifier:UTTypeImage.identifier]) [providers addObject:item];
        }
        if (providers.count) { [self load:providers index:0]; return; }
        NSArray<UIImage *> *images = board.images;
        if (images.count) {
            dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
                for (UIImage *image in images) {
                    if (![self canAdd]) break;
                    @autoreleasepool { [self saveImage:image name:@"pasted-image.jpg"]; }
                }
                [self finish];
            });
            return;
        }
    }
    NSString *text = [board.strings componentsJoinedByString:@""];
    if (!text.length) { [self fail:T3EmptyClipboard]; return; }
    uint64_t count = [text lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    if (!plain && _remaining && count <= _fileLimit && (count >= 32 * 1024 || text.length > available)) {
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            [self save:[text dataUsingEncoding:NSUTF8StringEncoding] name:@"pasted-text.txt" mime:@"text/plain;charset=utf-8" kind:T3PastedFile];
            [self finish];
        });
    } else {
        if (text.length > available) { [self fail:T3TooLarge]; return; }
        _emit(_context, T3Inline, text.UTF8String, NULL, NULL, count);
        [self finish];
    }
}
- (void)present:(UIViewController *)picker on:(UIViewController *)parent {
    if (!parent.view.window || parent.presentedViewController) {
        [self fail:T3Failed];
        return;
    }
    static char pickerKey;
    objc_setAssociatedObject(picker, &pickerKey, self, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    [parent presentViewController:picker animated:YES completion:nil];
}
- (void)camera:(UIViewController *)parent {
    if (![UIImagePickerController isSourceTypeAvailable:UIImagePickerControllerSourceTypeCamera]) {
        [self fail:T3NoCamera];
        return;
    }
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL granted) {
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!granted) { [self fail:T3CameraDenied]; return; }
            UIImagePickerController *camera = [UIImagePickerController new];
            camera.sourceType = UIImagePickerControllerSourceTypeCamera;
            camera.mediaTypes = @[UTTypeImage.identifier];
            camera.delegate = self;
            camera.modalPresentationStyle = UIModalPresentationFullScreen;
            [self present:camera on:parent];
        });
    }];
}
@end

NSUInteger t3_pasted_images(void) {
    UIPasteboard *board = UIPasteboard.generalPasteboard;
    if (!board.hasImages || [board containsPasteboardTypes:@[@"app.t3.context-fragment"]]) return 0;
    return [board itemSetWithPasteboardTypes:@[UTTypeImage.identifier]].count ?: board.numberOfItems;
}

void t3_pick_attachment(UIView *host, T3Source source, NSUInteger remaining, uint64_t fileLimit,
                        NSUInteger availableChars, void *context, T3AttachmentResult emit) {
    T3AttachmentPicker *reply = [T3AttachmentPicker new];
    reply.context = context;
    reply.emit = emit;
    reply.remaining = remaining;
    reply.fileLimit = MIN(fileLimit, 50 * 1024 * 1024);
    UIViewController *parent = host.window.rootViewController;
    if (source == T3Paste || source == T3PlainText) {
        [reply paste:source == T3PlainText availableChars:availableChars];
    } else if (!remaining) {
        [reply fail:T3TooMany];
    } else if (source == T3Camera) {
        [reply camera:parent];
    } else if (source == T3Library) {
        PHPickerConfiguration *config = [PHPickerConfiguration new];
        config.filter = fileLimit ? [PHPickerFilter anyFilterMatchingSubfilters:@[PHPickerFilter.imagesFilter, PHPickerFilter.videosFilter]] : PHPickerFilter.imagesFilter;
        config.selectionLimit = remaining;
        config.selection = PHPickerConfigurationSelectionOrdered;
        PHPickerViewController *photos = [[PHPickerViewController alloc] initWithConfiguration:config];
        photos.delegate = reply;
        [reply present:photos on:parent];
    } else {
        UIDocumentPickerViewController *files = [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:@[UTTypeData] asCopy:NO];
        files.allowsMultipleSelection = YES;
        files.delegate = reply;
        [reply present:files on:parent];
    }
}

@interface T3DroppedImage : T3AttachmentPicker
@property(nonatomic, copy) void (^deliver)(T3AttachmentPicker *);
@end

@implementation T3DroppedImage
- (void)stage:(NSURL *)url name:(NSString *)name mime:(NSString *)mime size:(uint64_t)size kind:(T3Result)kind {
    self.deliver = ^(T3AttachmentPicker *batch) {
        [batch stage:url name:name mime:mime size:size kind:kind];
    };
}
- (void)request:(NSItemProvider *)item index:(NSUInteger)i group:(dispatch_group_t)group {
    NSString *name = item.suggestedName.lastPathComponent;
    if (!name.length) name = [NSString stringWithFormat:@"image-%lu", (unsigned long)i+1];
    dispatch_group_enter(group);
    for (NSString *identifier in item.registeredTypeIdentifiers) {
        UTType *type = [UTType typeWithIdentifier:identifier];
        if (![@[UTTypeJPEG, UTTypePNG, UTTypeGIF, UTTypeWebP] containsObject:type]) continue;
        [item loadFileRepresentationForTypeIdentifier:identifier completionHandler:^(NSURL *url, NSError *error) {
            if (url) [self copyFile:url photo:YES];
            else self.failure = T3Failed;
            dispatch_group_leave(group);
        }];
        return;
    }
    [item loadObjectOfClass:UIImage.class completionHandler:^(id<NSItemProviderReading> value, NSError *error) {
        @autoreleasepool {
            UIImage *image = (UIImage *)value;
            NSData *png = image ? UIImagePNGRepresentation(image) : nil;
            if (png.length && png.length <= imageLimit) {
                [self save:png name:[name.stringByDeletingPathExtension stringByAppendingPathExtension:@"png"]
                      mime:@"image/png" kind:T3File];
            } else {
                [self saveImage:image name:name];
            }
        }
        dispatch_group_leave(group);
    }];
}
@end

// The GPUI host fills the window. Only propose a drop over the current editor.
typedef void *(*T3BeginDrop)(void *);
@interface T3ImageDrop : NSObject <UIDropInteractionDelegate>
@property(nonatomic, strong) UIDropInteraction *interaction;
@property(nonatomic) CGRect bounds;
@property(nonatomic) NSUInteger slots;
@property(nonatomic) void *sender;
@property(nonatomic) T3BeginDrop begin;
@property(nonatomic) T3AttachmentResult emit;
@end

@implementation T3ImageDrop
- (BOOL)dropInteraction:(UIDropInteraction *)interaction canHandleSession:(id<UIDropSession>)session {
    if (!_slots || !session.items.count) return NO;
    for (UIDragItem *item in session.items) {
        if (![item.itemProvider canLoadObjectOfClass:UIImage.class]) return NO;
    }
    return YES;
}
- (UIDropProposal *)dropInteraction:(UIDropInteraction *)interaction sessionDidUpdate:(id<UIDropSession>)session {
    BOOL inside = CGRectContainsPoint(_bounds, [session locationInView:interaction.view]);
    return [[UIDropProposal alloc] initWithDropOperation:inside ? UIDropOperationCopy : UIDropOperationCancel];
}
- (void)dropInteraction:(UIDropInteraction *)interaction performDrop:(id<UIDropSession>)session {
    if (!_sender || ![self dropInteraction:interaction canHandleSession:session] ||
        !CGRectContainsPoint(_bounds, [session locationInView:interaction.view])) return;
    void *context = _begin(_sender);
    if (!context) return;
    T3AttachmentPicker *reply = [T3AttachmentPicker new];
    reply.context = context;
    reply.emit = _emit;
    reply.remaining = _slots;
    // UIKit allows requests only during performDrop. Stage independently and
    // publish in drag order after the last provider releases its temporary URL.
    dispatch_group_t group = dispatch_group_create();
    NSMutableArray<T3DroppedImage *> *images = [NSMutableArray array];
    for (UIDragItem *item in session.items) {
        if (images.count >= _slots) { reply.failure = T3TooMany; break; }
        T3DroppedImage *image = [T3DroppedImage new];
        [image request:item.itemProvider index:images.count group:group];
        [images addObject:image];
    }
    dispatch_group_notify(group, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        for (T3DroppedImage *image in images) {
            if (image.deliver) image.deliver(reply);
            else reply.failure = image.failure ?: T3Failed;
        }
        [reply finish];
    });
}
@end

void *t3_image_drop_create(UIView *host, void *sender, T3BeginDrop begin, T3AttachmentResult emit) {
    T3ImageDrop *target = [T3ImageDrop new];
    target.sender = sender;
    target.begin = begin;
    target.emit = emit;
    target.interaction = [[UIDropInteraction alloc] initWithDelegate:target];
    [host addInteraction:target.interaction];
    return (__bridge_retained void *)target;
}
void t3_image_drop_update(void *handle, const float *bounds, NSUInteger slots) {
    T3ImageDrop *target = (__bridge T3ImageDrop *)handle;
    target.bounds = CGRectMake(bounds[0], bounds[1], bounds[2], bounds[3]);
    target.slots = slots;
}
void t3_image_drop_release(void *handle) {
    T3ImageDrop *target = (__bridge_transfer T3ImageDrop *)handle;
    target.sender = NULL;
    [target.interaction.view removeInteraction:target.interaction];
}
