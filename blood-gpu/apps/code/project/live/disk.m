// What the Mac knows about a folder and its files, for `disk.blood`.
#include <AppKit/AppKit.h>
#include <Foundation/Foundation.h>
#include <ImageIO/ImageIO.h>
#include <copyfile.h>
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static NSString *text_of(const uint8_t *path, size_t length) {
    return [[NSString alloc] initWithBytes:path length:length encoding:NSUTF8StringEncoding];
}
// Whether this user may write the file: 0, or why not. A rename wouldn't ask.
int32_t project_can_write(const uint8_t *path, size_t length) {
    @autoreleasepool {
        NSString *file = text_of(path, length);
        if (!file) return EINVAL;
        return access(file.UTF8String, W_OK) == 0 ? 0 : errno;
    }
}
// Gives `to` the permissions and the extended attributes of `from`. 0, or what went wrong. The date of the last change
// comes along with the permissions, so it is set to now again: `make` and others go by it.
int32_t project_copy_facts(const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length) {
    @autoreleasepool {
        NSString *old = text_of(from, from_length);
        NSString *new = text_of(to, to_length);
        if (!old || !new) return EINVAL;
        int done = copyfile(old.UTF8String, new.UTF8String, NULL,
                        COPYFILE_SECURITY | COPYFILE_XATTR);
        if (done != 0) return errno;
        struct timespec times[2] = {{.tv_nsec = UTIME_OMIT}, {.tv_nsec = UTIME_NOW}};
        return utimensat(AT_FDCWD, new.UTF8String, times, 0) == 0 ? 0 : errno;
    }
}

void project_reveal(const uint8_t *path, size_t length) {
    @autoreleasepool {
        NSString *file = text_of(path, length);
        if (!file) return;
        dispatch_async(dispatch_get_main_queue(), ^{
            [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[ [NSURL fileURLWithPath:file] ]];
        });
    }
}

// The size of an image in pixels, as it is shown: an image can say that it has to be turned. Doesn't decode it.
bool project_picture_size(const uint8_t *bytes, size_t length, uint32_t *size, size_t count) {
    @autoreleasepool {
        if (count != 2) return false;
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
        CGImageSourceRef source = CGImageSourceCreateWithData((__bridge CFDataRef)data, NULL);
        if (!source) return false;
        NSDictionary *facts = CFBridgingRelease(
            CGImageSourceCopyPropertiesAtIndex(source, CGImageSourceGetPrimaryImageIndex(source), NULL));
        CFRelease(source);
        uint32_t width = [facts[(__bridge NSString *)kCGImagePropertyPixelWidth] unsignedIntValue];
        uint32_t height = [facts[(__bridge NSString *)kCGImagePropertyPixelHeight] unsignedIntValue];
        if (width == 0 || height == 0) return false;
        // From 5 on, the sides change places.
        bool turned = [facts[(__bridge NSString *)kCGImagePropertyOrientation] unsignedIntValue] >= 5;
        size[0] = turned ? height : width;
        size[1] = turned ? width : height;
        return true;
    }
}
