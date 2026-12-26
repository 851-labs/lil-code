// Hearing about changes in folders, for `watch.blood`.
#include <CoreServices/CoreServices.h>
#include <Foundation/Foundation.h>
#include <stdint.h>
#include <string.h>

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

uint64_t disk_watch_new(void) {
    @autoreleasepool {
        MisoFolderWatch *w = [MisoFolderWatch new];
        w->rest = [NSCondition new];
        w->moved = [NSMutableSet new];
        w->queue = dispatch_queue_create("miso.disk.watch", DISPATCH_QUEUE_SERIAL);
        return (uint64_t)(uintptr_t)CFBridgingRetain(w);
    }
}
static MisoFolderWatch *watch_of(uint64_t handle) { return (__bridge MisoFolderWatch *)(void *)(uintptr_t)handle; }

// For tests: what the system would say about these paths, each with a 0 after it. It loses changes only under load.
void disk_watch_told(uint64_t handle, const uint8_t *paths, size_t length, uint32_t flags) {
    @autoreleasepool {
        NSString *all = [[NSString alloc] initWithBytes:paths length:length encoding:NSUTF8StringEncoding];
        NSMutableArray<NSString *> *each = [[all componentsSeparatedByString:@"\0"] mutableCopy];
        [each removeObject:@""];
        NSMutableData *same = [NSMutableData new];
        for (NSUInteger i = 0; i < each.count; i++) [same appendBytes:&flags length:sizeof flags];
        on_events(NULL, (__bridge void *)watch_of(handle), each.count, (__bridge void *)each, same.bytes, NULL);
    }
}

// Ends the watching of a folder, and forgets what nobody took.
void disk_watch_close(uint64_t handle) {
    @autoreleasepool {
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
}

// Watches folders in place of those before, each with a 0 after it, also ones that aren't there yet. Changes are gathered
// for `seconds`.
bool disk_watch_open(uint64_t handle, const uint8_t *paths, size_t length, double seconds) {
    @autoreleasepool {
        MisoFolderWatch *w = watch_of(handle);
        disk_watch_close(handle);
        NSString *all = [[NSString alloc] initWithBytes:paths length:length encoding:NSUTF8StringEncoding];
        if (!all) return false;
        NSMutableArray<NSString *> *roots = [[all componentsSeparatedByString:@"\0"] mutableCopy];
        [roots removeObject:@""];
        if (roots.count == 0) return false;
        FSEventStreamContext context = {.info = (__bridge void *)w};
        w->stream = FSEventStreamCreate(NULL, on_events, &context, (__bridge CFArrayRef)roots,
                                        kFSEventStreamEventIdSinceNow, seconds,
                                        kFSEventStreamCreateFlagUseCFTypes | kFSEventStreamCreateFlagWatchRoot);
        if (!w->stream) return false;
        FSEventStreamSetDispatchQueue(w->stream, w->queue);
        return FSEventStreamStart(w->stream);
    }
}

// Waits for changes. Fills `out` with the folders, each with a 0 after it, or with a single `*` when any folder can
// have changed. 0 means that the watch was stopped.
uint64_t disk_watch_wait(uint64_t handle, uint8_t *out, size_t room) {
    @autoreleasepool {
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
}

// Ends `disk_watch_wait`, now and from now on.
void disk_watch_stop(uint64_t handle) {
    @autoreleasepool {
        MisoFolderWatch *w = watch_of(handle);
        [w->rest lock];
        w->stopped = true;
        [w->rest broadcast];
        [w->rest unlock];
    }
}
void disk_watch_free(uint64_t handle) {
    @autoreleasepool {
        disk_watch_close(handle);
        CFBridgingRelease((void *)(uintptr_t)handle);
    }
}
