// Hearing about changes in folders, for `watch.blood`.
#include <CoreServices/CoreServices.h>
#include <Foundation/Foundation.h>
#include <fcntl.h>
#include <stdint.h>
#include <string.h>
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
    // Under load the system leaves out changes without a word. So after many, anything can have changed: `heard` has the
    // folders of about the last second. The kernel says too when names come and go right in a folder that is watched, and
    // `felt` has those. `turn` is another one for each watch that is opened.
    NSMutableSet<NSString *> *heard, *felt;
    NSMutableArray<dispatch_source_t> *names;
    bool busy, waits;
    uint64_t turn;
}
@end
@implementation MisoFolderWatch
@end

// With more folders than this in a second, some can be missing.
enum { FEW = 8 };

// A second later, with `rest` locked by the caller.
static void doubt(MisoFolderWatch *w) {
    if (w->waits) return;
    w->waits = true;
    uint64_t turn = w->turn;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), w->queue, ^{
        [w->rest lock];
        if (w->turn == turn) {
            // Once more after the last of many, as their end can be missing too.
            bool was = w->busy;
            w->waits = false;
            [w->felt minusSet:w->heard];
            w->busy = w->heard.count > FEW || w->felt.count > 0;
            [w->heard removeAllObjects];
            [w->felt removeAllObjects];
            if (was || w->busy) w->everything = true;
            if (w->busy) doubt(w);
            [w->rest signal];
        }
        [w->rest unlock];
    });
}

static void feel(MisoFolderWatch *w, NSString *root) {
    int folder = open(root.UTF8String, O_EVTONLY | O_CLOEXEC);
    // One that isn't there yet has only the system to tell of it.
    if (folder < 0) return;
    dispatch_source_t source =
        dispatch_source_create(DISPATCH_SOURCE_TYPE_VNODE, (uintptr_t)folder, DISPATCH_VNODE_WRITE, w->queue);
    if (!source) {
        close(folder);
        return;
    }
    // As the system names it.
    NSString *name = [root hasSuffix:@"/"] ? root : [root stringByAppendingString:@"/"];
    __weak MisoFolderWatch *watch = w;
    dispatch_source_set_event_handler(source, ^{
        MisoFolderWatch *one = watch;
        if (!one) return;
        [one->rest lock];
        [one->felt addObject:name];
        doubt(one);
        [one->rest unlock];
    });
    dispatch_source_set_cancel_handler(source, ^{ close(folder); });
    dispatch_resume(source);
    [w->names addObject:source];
}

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
        // Only says that what was before the watch is over.
        if (flags[i] & kFSEventStreamEventFlagHistoryDone) continue;
        if (flags[i] & lost) w->everything = true;
        else [w->moved addObject:all[i]];
        [w->heard addObject:all[i]];
    }
    if (w->heard.count > 0) doubt(w);
    [w->rest signal];
    [w->rest unlock];
}

uint64_t disk_watch_new(void) {
    @autoreleasepool {
        MisoFolderWatch *w = [MisoFolderWatch new];
        w->rest = [NSCondition new];
        w->moved = [NSMutableSet new];
        w->heard = [NSMutableSet new];
        w->felt = [NSMutableSet new];
        w->names = [NSMutableArray new];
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

// For tests: the system says nothing more.
void disk_watch_deafen(uint64_t handle) {
    @autoreleasepool { FSEventStreamStop(watch_of(handle)->stream); }
}

// Ends the watching of a folder, and forgets what nobody took.
void disk_watch_close(uint64_t handle) {
    @autoreleasepool {
        MisoFolderWatch *w = watch_of(handle);
        for (dispatch_source_t source in w->names) dispatch_source_cancel(source);
        [w->names removeAllObjects];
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
        [w->heard removeAllObjects];
        [w->felt removeAllObjects];
        w->everything = w->busy = w->waits = false;
        w->turn++;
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
        // "Since now" would be since a busy system gets to it, and what changes until then would be missed. The first
        // change is told at once: of what waits, a busy system leaves out more.
        w->stream = FSEventStreamCreate(NULL, on_events, &context, (__bridge CFArrayRef)roots,
                                        FSEventsGetCurrentEventId(), seconds,
                                        kFSEventStreamCreateFlagUseCFTypes | kFSEventStreamCreateFlagWatchRoot |
                                            kFSEventStreamCreateFlagNoDefer);
        if (!w->stream) return false;
        FSEventStreamSetDispatchQueue(w->stream, w->queue);
        for (NSString *root in roots) feel(w, root);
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
