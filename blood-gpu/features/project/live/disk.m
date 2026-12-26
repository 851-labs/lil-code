// What the Mac knows about a folder and its files, for `disk.blood`.
#include <AppKit/AppKit.h>
#include <CoreServices/CoreServices.h>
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

// The folders with changes that nobody took yet. `rest` guards the other fields and is signalled when there is
// something to take.
@interface MisoFolderWatch : NSObject {
@public
    NSCondition *rest;
    NSMutableSet<NSString *> *moved;
    bool everything;
    bool stopped;
    dispatch_queue_t queue;
    FSEventStreamRef stream;
}
@end
@implementation MisoFolderWatch
@end

static void on_events(ConstFSEventStreamRef stream, void *info, size_t count, void *paths,
                      const FSEventStreamEventFlags flags[], const FSEventStreamEventId ids[]) {
    (void)stream;
    (void)ids;
    MisoFolderWatch *w = (__bridge MisoFolderWatch *)info;
    NSArray<NSString *> *all = (__bridge NSArray *)paths;
    // The system lost some, or the folder itself was moved.
    FSEventStreamEventFlags lost = kFSEventStreamEventFlagMustScanSubDirs | kFSEventStreamEventFlagUserDropped |
                                   kFSEventStreamEventFlagKernelDropped | kFSEventStreamEventFlagRootChanged;
    [w->rest lock];
    for (size_t i = 0; i < count; i++) {
        if (flags[i] & lost) w->everything = true;
        else [w->moved addObject:all[i]];
    }
    [w->rest signal];
    [w->rest unlock];
}

uint64_t project_watch_new(void) {
    MisoFolderWatch *w = [MisoFolderWatch new];
    w->rest = [NSCondition new];
    w->moved = [NSMutableSet new];
    w->queue = dispatch_queue_create("miso.project.watch", DISPATCH_QUEUE_SERIAL);
    return (uint64_t)(uintptr_t)CFBridgingRetain(w);
}
static MisoFolderWatch *watch_of(uint64_t handle) { return (__bridge MisoFolderWatch *)(void *)(uintptr_t)handle; }

// Ends the watching of a folder, and forgets what nobody took.
void project_watch_close(uint64_t handle) {
    MisoFolderWatch *w = watch_of(handle);
    if (w->stream) {
        FSEventStreamStop(w->stream);
        FSEventStreamInvalidate(w->stream);
        FSEventStreamRelease(w->stream);
        w->stream = NULL;
        // A call that has begun is over after this.
        dispatch_sync(w->queue, ^{});
    }
    [w->rest lock];
    [w->moved removeAllObjects];
    w->everything = false;
    [w->rest unlock];
}

// Watches a folder in place of the one before. Changes are gathered for `seconds`.
bool project_watch_open(uint64_t handle, const uint8_t *path, size_t length, double seconds) {
    MisoFolderWatch *w = watch_of(handle);
    project_watch_close(handle);
    NSString *root = [[NSString alloc] initWithBytes:path length:length encoding:NSUTF8StringEncoding];
    if (!root) return false;
    FSEventStreamContext context = {.info = (__bridge void *)w};
    w->stream = FSEventStreamCreate(NULL, on_events, &context, (__bridge CFArrayRef) @[ root ],
                                    kFSEventStreamEventIdSinceNow, seconds,
                                    kFSEventStreamCreateFlagUseCFTypes | kFSEventStreamCreateFlagWatchRoot);
    if (!w->stream) return false;
    FSEventStreamSetDispatchQueue(w->stream, w->queue);
    return FSEventStreamStart(w->stream);
}

// Waits for changes. Fills `out` with the folders, each with a 0 after it, or with a single `*` when any folder can
// have changed. 0 means that the watch was stopped.
uint64_t project_watch_wait(uint64_t handle, uint8_t *out, size_t room) {
    MisoFolderWatch *w = watch_of(handle);
    [w->rest lock];
    while (!w->stopped && !w->everything && w->moved.count == 0) [w->rest wait];
    size_t used = 0;
    if (!w->stopped) {
        bool all = w->everything;
        for (NSString *path in w->moved) {
            if (all) break;
            const char *text = path.UTF8String;
            size_t length = strlen(text) + 1;
            if (used + length > room) {
                all = true;
                break;
            }
            memcpy(out + used, text, length);
            used += length;
        }
        if (all) {
            out[0] = '*';
            used = 1;
        }
        [w->moved removeAllObjects];
        w->everything = false;
    }
    [w->rest unlock];
    return used;
}

// Ends `project_watch_wait`, now and from now on.
void project_watch_stop(uint64_t handle) {
    MisoFolderWatch *w = watch_of(handle);
    [w->rest lock];
    w->stopped = true;
    [w->rest broadcast];
    [w->rest unlock];
}
void project_watch_free(uint64_t handle) {
    project_watch_close(handle);
    CFBridgingRelease((void *)(uintptr_t)handle);
}

static NSString *text_of(const uint8_t *path, size_t length) {
    return [[NSString alloc] initWithBytes:path length:length encoding:NSUTF8StringEncoding];
}
// Whether this user may write the file: 0, or why not. A rename wouldn't ask.
int32_t project_can_write(const uint8_t *path, size_t length) {
    NSString *file = text_of(path, length);
    if (!file) return EINVAL;
    return access(file.UTF8String, W_OK) == 0 ? 0 : errno;
}
// Gives `to` the permissions and the extended attributes of `from`. 0, or what went wrong. The date of the last change
// comes along with the permissions, so it is set to now again: `make` and others go by it.
int32_t project_copy_facts(const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length) {
    NSString *old = text_of(from, from_length);
    NSString *new = text_of(to, to_length);
    if (!old || !new) return EINVAL;
    int done = copyfile(old.UTF8String, new.UTF8String, NULL,
                    COPYFILE_SECURITY | COPYFILE_XATTR);
    if (done != 0) return errno;
    struct timespec times[2] = {{.tv_nsec = UTIME_OMIT}, {.tv_nsec = UTIME_NOW}};
    return utimensat(AT_FDCWD, new.UTF8String, times, 0) == 0 ? 0 : errno;
}

// Gives something another path, both without links in them. 0, or why not: EEXIST if there is something already, also
// when another program made it a moment ago. The same name in other capitals is not something else.
int32_t project_rename(const uint8_t *from, size_t from_length, const uint8_t *to, size_t to_length) {
    NSString *old = text_of(from, from_length);
    NSString *new = text_of(to, to_length);
    if (!old || !new) return EINVAL;
    const char *a = old.UTF8String, *b = new.UTF8String;
    if (renamex_np(a, b, RENAME_EXCL | RENAME_NOFOLLOW_ANY) == 0) return 0;
    if (errno != ENOTSUP && errno != EINVAL) return errno;
    // A volume that can't promise that. Something empty of ours holds the place, and a rename goes over it. One with
    // anything in it would refuse.
    struct stat it;
    if (lstat(a, &it) != 0) return errno;
    if ([new hasPrefix:[old stringByAppendingString:@"/"]]) return EINVAL;
    bool same = [old compare:new options:NSCaseInsensitiveSearch] == NSOrderedSame && pathconf(a, _PC_CASE_SENSITIVE) == 0;
    if (!same) {
        if (S_ISDIR(it.st_mode)) {
            if (mkdir(b, 0700) != 0) return errno;
        } else {
            int held = open(b, O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW, 0600);
            if (held < 0) return errno;
            close(held);
        }
    }
    if (rename(a, b) == 0) return 0;
    int why = errno;
    if (!same) S_ISDIR(it.st_mode) ? rmdir(b) : unlink(b);
    return why;
}

// Moves something to the Trash and writes where it is now. 0, -1 when the volume has none, or what went wrong.
int32_t project_trash(const uint8_t *path, size_t length, uint8_t *place, size_t room, uint64_t *used, size_t count) {
    @autoreleasepool {
        NSString *file = text_of(path, length);
        if (!file || count != 1) return EINVAL;
        NSURL *now = nil;
        NSError *error = nil;
        // Not a folder: a link to one goes by itself then.
        NSURL *url = [NSURL fileURLWithPath:file isDirectory:NO];
        if (![NSFileManager.defaultManager trashItemAtURL:url resultingItemURL:&now error:&error]) {
            if ([error.domain isEqualToString:NSCocoaErrorDomain]) {
                if (error.code == NSFeatureUnsupportedError) return -1;
                if (error.code == NSFileNoSuchFileError || error.code == NSFileReadNoSuchFileError) return ENOENT;
                if (error.code == NSFileWriteNoPermissionError) return EACCES;
                if (error.code == NSFileWriteVolumeReadOnlyError) return EROFS;
                if (error.code == NSFileWriteOutOfSpaceError) return ENOSPC;
            }
            NSError *below = error.userInfo[NSUnderlyingErrorKey];
            return [below.domain isEqualToString:NSPOSIXErrorDomain] && below.code > 0 ? (int32_t)below.code : EIO;
        }
        const char *text = now.fileSystemRepresentation;
        size_t size = text ? strlen(text) : 0;
        // Without its place it can't be taken back, but it is in the Trash.
        used[0] = size <= room ? size : 0;
        memcpy(place, text, used[0]);
        return 0;
    }
}
void project_reveal(const uint8_t *path, size_t length) {
    NSString *file = text_of(path, length);
    if (!file) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[ [NSURL fileURLWithPath:file] ]];
    });
}

// The size of an image in pixels, as it is shown: an image can say that it has to be turned. Doesn't decode it.
bool project_picture_size(const uint8_t *bytes, size_t length, uint32_t *size, size_t count) {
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
