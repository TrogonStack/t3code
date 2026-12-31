#import <Foundation/Foundation.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

char *t3_share_group(void) {
    @autoreleasepool {
        NSString *group = [NSBundle.mainBundle objectForInfoDictionaryKey:@"T3ShareGroup"];
        if (!group.length) return NULL;
        NSURL *root = [NSFileManager.defaultManager containerURLForSecurityApplicationGroupIdentifier:group];
        return root ? strdup(root.fileSystemRepresentation) : NULL;
    }
}

char *t3_share_type(const char *ext) {
    @autoreleasepool {
        UTType *type = [UTType typeWithFilenameExtension:[NSString stringWithUTF8String:ext]];
        return type.preferredMIMEType ? strdup(type.preferredMIMEType.UTF8String) : NULL;
    }
}

bool t3_outbox_write(const char *path, const unsigned char *bytes, size_t count) {
    @autoreleasepool {
        NSURL *file = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
        NSURL *dir = file.URLByDeletingLastPathComponent;
        if (![dir setResourceValue:@YES forKey:NSURLIsExcludedFromBackupKey error:nil]) return false;
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:count freeWhenDone:NO];
        return [data writeToURL:file options:NSDataWritingAtomic | NSDataWritingFileProtectionComplete error:nil];
    }
}
