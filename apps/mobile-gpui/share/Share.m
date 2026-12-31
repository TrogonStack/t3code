#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

@interface T3ShareController : UIViewController
@property(nonatomic) NSURL *staging;
@property(nonatomic) NSMutableArray<NSDictionary *> *files;
@property(nonatomic) NSMutableArray<NSString *> *text;
@property(nonatomic) NSMutableArray<NSItemProvider *> *providers;
@end

@implementation T3ShareController
- (void)fail {
    if (self.staging) [NSFileManager.defaultManager removeItemAtURL:self.staging error:nil];
    [self.extensionContext cancelRequestWithError:[NSError errorWithDomain:NSCocoaErrorDomain
        code:NSFileReadUnknownError userInfo:nil]];
}

- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.systemBackgroundColor;
    UIActivityIndicatorView *spinner = [[UIActivityIndicatorView alloc] initWithActivityIndicatorStyle:UIActivityIndicatorViewStyleMedium];
    spinner.center = CGPointMake(CGRectGetMidX(self.view.bounds), CGRectGetMidY(self.view.bounds));
    spinner.autoresizingMask = UIViewAutoresizingFlexibleTopMargin | UIViewAutoresizingFlexibleBottomMargin |
        UIViewAutoresizingFlexibleLeftMargin | UIViewAutoresizingFlexibleRightMargin;
    [self.view addSubview:spinner];
    [spinner startAnimating];

    NSFileManager *manager = NSFileManager.defaultManager;
    NSString *group = [NSBundle.mainBundle objectForInfoDictionaryKey:@"T3ShareGroup"];
    NSURL *base = [manager containerURLForSecurityApplicationGroupIdentifier:group];
    if (!base) { [self fail]; return; }
    NSURL *inbox = [base URLByAppendingPathComponent:@"Shares" isDirectory:YES];
    self.staging = [inbox URLByAppendingPathComponent:NSUUID.UUID.UUIDString isDirectory:YES];
    if (![manager createDirectoryAtURL:self.staging withIntermediateDirectories:YES
            attributes:@{NSFileProtectionKey:NSFileProtectionComplete} error:nil] ||
        ![inbox setResourceValue:@YES forKey:NSURLIsExcludedFromBackupKey error:nil]) {
        [self fail]; return;
    }
    self.files = NSMutableArray.new;
    self.text = NSMutableArray.new;
    self.providers = NSMutableArray.new;
    for (NSExtensionItem *item in self.extensionContext.inputItems) {
        if (item.attachments.count) [self.providers addObjectsFromArray:item.attachments];
        else if (item.attributedContentText.length) [self.text addObject:item.attributedContentText.string];
    }
    [self next];
}

- (void)finish {
    NSString *text = [self.text componentsJoinedByString:@"\n"];
    if (text.length > 120000 || (!text.length && !self.files.count)) { [self fail]; return; }
    NSData *manifest = [NSJSONSerialization dataWithJSONObject:@{@"text":text,@"files":self.files} options:0 error:nil];
    NSURL *target = [self.staging.URLByDeletingLastPathComponent URLByAppendingPathComponent:
        [@"ready-" stringByAppendingString:self.staging.lastPathComponent] isDirectory:YES];
    if (![manifest writeToURL:[self.staging URLByAppendingPathComponent:@"share.json"]
            options:NSDataWritingAtomic | NSDataWritingFileProtectionComplete error:nil] ||
        ![NSFileManager.defaultManager moveItemAtURL:self.staging toURL:target error:nil]) {
        [self fail]; return;
    }
    [self.extensionContext completeRequestReturningItems:@[] completionHandler:nil];
}

- (void)next {
    NSItemProvider *provider = self.providers.firstObject;
    if (!provider) { [self finish]; return; }
    [self.providers removeObjectAtIndex:0];
    BOOL plain = [provider hasItemConformingToTypeIdentifier:UTTypePlainText.identifier];
    BOOL url = [provider hasItemConformingToTypeIdentifier:UTTypeURL.identifier];
    if ((plain || url) && ![provider hasItemConformingToTypeIdentifier:UTTypeFileURL.identifier] &&
        ![provider hasItemConformingToTypeIdentifier:UTTypeImage.identifier] &&
        (!provider.suggestedName.pathExtension.length || url)) {
        [provider loadItemForTypeIdentifier:url ? UTTypeURL.identifier : UTTypePlainText.identifier
            options:nil completionHandler:^(id value, NSError *error) {
                NSString *text = nil;
                if ([value isKindOfClass:NSString.class]) text = value;
                if ([value isKindOfClass:NSURL.class] && [@[@"http",@"https"] containsObject:[value scheme]])
                    text = [value absoluteString];
                dispatch_async(dispatch_get_main_queue(), ^{
                    if (error || !text.length) { [self fail]; return; }
                    [self.text addObject:text];
                    [self next];
                });
            }];
        return;
    }
    NSString *identifier = nil;
    for (NSString *candidate in provider.registeredTypeIdentifiers) {
        UTType *type = [UTType typeWithIdentifier:candidate];
        if ([type conformsToType:UTTypeData] && ![type conformsToType:UTTypeURL]) {
            identifier = candidate; break;
        }
    }
    if (!identifier || self.files.count >= 8) { [self fail]; return; }
    NSURL *dest = [self.staging URLByAppendingPathComponent:@(self.files.count).stringValue];
    [provider loadFileRepresentationForTypeIdentifier:identifier completionHandler:^(NSURL *src, NSError *error) {
        NSNumber *size = nil;
        NSNumber *regular = nil;
        NSFileManager *fm = NSFileManager.defaultManager;
        BOOL ok = !error && [src getResourceValue:&regular forKey:NSURLIsRegularFileKey error:nil] && regular.boolValue &&
            [src getResourceValue:&size forKey:NSURLFileSizeKey error:nil] &&
            size.unsignedLongLongValue > 0 && size.unsignedLongLongValue <= 50 * 1024 * 1024 &&
            [fm copyItemAtURL:src toURL:dest error:nil] &&
            [fm setAttributes:@{NSFileProtectionKey:NSFileProtectionComplete} ofItemAtPath:dest.path error:nil];
        UTType *type = [UTType typeWithIdentifier:identifier];
        NSString *name = provider.suggestedName.lastPathComponent ?: src.lastPathComponent;
        if (!name.pathExtension.length && type.preferredFilenameExtension)
            name = [name stringByAppendingPathExtension:type.preferredFilenameExtension];
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!ok || !name.length) { [self fail]; return; }
            [self.files addObject:@{@"name":name, @"mime":type.preferredMIMEType ?: @"application/octet-stream"}];
            [self next];
        });
    }];
}
@end
