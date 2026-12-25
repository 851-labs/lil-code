// What the benchmarks need from macOS: their worker process, its memory, its place on the screen, and
// facts about this Mac. Everything but the memory sampler runs on the main thread.
#import <AppKit/AppKit.h>
#import <CommonCrypto/CommonDigest.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#import <IOKit/ps/IOPowerSources.h>
#import <libproc.h>
#include <mach-o/dyld.h>
#include <os/lock.h>
#include <signal.h>
#include <spawn.h>
#include <sys/sysctl.h>
#include <sys/wait.h>
#include "../../../pkg/ui/mac/ui_abi.h"

extern char **environ;

static uint64_t copy_out(NSString *text, uint8_t *out, uint64_t cap) {
    NSData *data = [text dataUsingEncoding:NSUTF8StringEncoding];
    if (!data || data.length > cap) return 0;
    memcpy(out, data.bytes, data.length);
    return data.length;
}
static NSString *text_of(const uint8_t *bytes, uint64_t len) { return [[NSString alloc] initWithBytes:bytes length:len encoding:NSUTF8StringEncoding]; }

// Starts a program without a shell. `words` are the program and its arguments, one per line. The child never
// takes the keyboard. Unless this process stays in the background itself, its window comes to the front.
int64_t pixelbook_bench_spawn(const uint8_t *words, uint64_t len) {
    @autoreleasepool {
        NSArray<NSString *> *parts = [text_of(words, len) componentsSeparatedByString:@"\n"];
        if (parts.count == 0) return -1;
        char **argv = calloc(parts.count + 1, sizeof(char *));
        for (NSUInteger i = 0; i < parts.count; i++) argv[i] = strdup(parts[i].UTF8String);
        NSMutableDictionary<NSString *, NSString *> *env = [NSProcessInfo.processInfo.environment mutableCopy];
        env[@"PIXELBOOK_BENCH_FRONT"] = getenv("MISO_BACKGROUND") ? nil : @"1";
        env[@"MISO_BACKGROUND"] = @"1";
        char **envp = calloc(env.count + 1, sizeof(char *));
        NSUInteger n = 0;
        for (NSString *key in env) envp[n++] = strdup([NSString stringWithFormat:@"%@=%@", key, env[key]].UTF8String);
        pid_t pid = -1;
        int failed = posix_spawn(&pid, argv[0], NULL, NULL, argv, envp);
        for (NSUInteger i = 0; i < parts.count; i++) free(argv[i]);
        for (NSUInteger i = 0; i < n; i++) free(envp[i]);
        free(argv);
        free(envp);
        return failed ? -1 : pid;
    }
}
// -1 while it runs, and then how it ended. A process that is no child of ours counts as over.
int64_t pixelbook_bench_status(int64_t pid) {
    int status = 0;
    pid_t got = waitpid((pid_t)pid, &status, WNOHANG);
    if (got == 0) return -1;
    if (got < 0) return 127;
    return WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
}
// Only ever called with a child that `status` has not reported as over, so the number can't be another's.
void pixelbook_bench_end(int64_t pid, bool hard) { if (pid > 1) kill((pid_t)pid, hard ? SIGKILL : SIGTERM); }
bool pixelbook_bench_orphan(void) { return getppid() == 1; }

uint64_t pixelbook_bench_footprint(void) {
    struct rusage_info_v4 info;
    return proc_pid_rusage(getpid(), RUSAGE_INFO_V4, (rusage_info_t *)&info) == 0 ? info.ri_phys_footprint : 0;
}
// Samples on a thread of its own also see a spike during a long stall.
static os_unfair_lock g_lock = OS_UNFAIR_LOCK_INIT;
static uint64_t g_samples[2 * 16384];
static uint64_t g_count;
static dispatch_source_t g_timer;
void pixelbook_bench_sample(void) {
    g_timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_global_queue(QOS_CLASS_UTILITY, 0));
    dispatch_source_set_timer(g_timer, DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC, 0);
    dispatch_source_set_event_handler(g_timer, ^{
        uint64_t at = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), bytes = pixelbook_bench_footprint();
        os_unfair_lock_lock(&g_lock);
        if (g_count < 16384) { g_samples[2 * g_count] = at; g_samples[2 * g_count + 1] = bytes; g_count++; }
        os_unfair_lock_unlock(&g_lock);
    });
    dispatch_resume(g_timer);
}
// Pairs of a time and a size, from sample `from` on. Answers how many samples it gave.
uint64_t pixelbook_bench_samples(uint64_t from, uint64_t *out, uint64_t cap) {
    os_unfair_lock_lock(&g_lock);
    uint64_t n = from < g_count ? MIN(g_count - from, cap / 2) : 0;
    memcpy(out, g_samples + 2 * from, n * 2 * sizeof(uint64_t));
    os_unfair_lock_unlock(&g_lock);
    return n;
}

static NSScreen *fastest(void) {
    NSScreen *best = nil;
    for (NSScreen *s in NSScreen.screens) if (!best || s.maximumFramesPerSecond > best.maximumFramesPerSecond) best = s;
    return best;
}
// Puts the window in the middle of the fastest display, deaf to the mouse. It never gets the keyboard. For a
// run in the background all but its last two points are off the screen: it covers nothing, and macOS still
// shows its frames, which it doesn't for a window that others cover.
void pixelbook_bench_stage(uint64_t host) {
    NSWindow *window = (__bridge NSWindow *)blood_mac_nswindow(host);
    NSRect room = fastest().visibleFrame;
    window.ignoresMouseEvents = YES;
    window.excludedFromWindowsMenu = YES;
    window.collectionBehavior = NSWindowCollectionBehaviorTransient | NSWindowCollectionBehaviorIgnoresCycle;
    [window setFrameOrigin:NSMakePoint(round(NSMidX(room) - window.frame.size.width / 2), round(NSMidY(room) - window.frame.size.height / 2))];
    if (!getenv("PIXELBOOK_BENCH_FRONT")) [window setFrameOrigin:NSMakePoint(NSMaxX(fastest().frame) - 2, NSMinY(room))];
    [window orderFrontRegardless];
}
// The client's window has materials and glass, so its pixels are plain layer contents, and macOS says nothing
// about when those are shown. It does for a drawable. So a mark of four points goes along with a frame: it waits
// in the open transaction, which the client commits with its own pixels, and both are shown at once.
static CAMetalLayer *g_mark;
static id<MTLCommandQueue> g_queue;
static uint64_t g_shown[2 * 1024], g_shown_count, g_shown_read;
void pixelbook_bench_mark(uint64_t host, uint64_t seq) {
    @autoreleasepool {
        if (!g_mark) {
            NSView *view = ((__bridge NSWindow *)blood_mac_nswindow(host)).contentView;
            g_mark = [CAMetalLayer layer];
            g_mark.device = MTLCreateSystemDefaultDevice();
            g_mark.presentsWithTransaction = YES;
            g_mark.contentsScale = view.window.backingScaleFactor;
            g_mark.drawableSize = CGSizeMake(8, 8);
            g_mark.frame = CGRectMake(0, 400, 4, 4);
            g_mark.zPosition = 1000;
            g_queue = [g_mark.device newCommandQueue];
            [view.layer addSublayer:g_mark];
        }
        id<CAMetalDrawable> drawable = [g_mark nextDrawable];
        id<MTLCommandBuffer> commands = [g_queue commandBuffer];
        if (!drawable || !commands) return;
        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        pass.colorAttachments[0].texture = drawable.texture;
        pass.colorAttachments[0].loadAction = MTLLoadActionClear;
        pass.colorAttachments[0].storeAction = MTLStoreActionStore;
        double shade = seq % 2 ? 0.94 : 0.92;
        pass.colorAttachments[0].clearColor = MTLClearColorMake(shade, shade, shade, 1);
        [[commands renderCommandEncoderWithDescriptor:pass] endEncoding];
        [drawable addPresentedHandler:^(id<MTLDrawable> d) {
            double at = d.presentedTime;
            os_unfair_lock_lock(&g_lock);
            uint64_t i = g_shown_count++ % 1024;
            g_shown[2 * i] = seq;
            g_shown[2 * i + 1] = at > 0 ? (uint64_t)(at * 1e9) : 0;
            os_unfair_lock_unlock(&g_lock);
        }];
        [commands commit];
        [commands waitUntilScheduled];
        [drawable present];
    }
}
// The frames that macOS has reported since the last call, each with the time it was shown, or 0 if it never was.
uint64_t pixelbook_bench_shown(uint64_t *out, uint64_t cap) {
    uint64_t n = 0;
    os_unfair_lock_lock(&g_lock);
    if (g_shown_count - g_shown_read > 1024) g_shown_read = g_shown_count - 1024;
    for (; n < cap / 2 && g_shown_read < g_shown_count; n++, g_shown_read++) {
        out[2 * n] = g_shown[2 * (g_shown_read % 1024)];
        out[2 * n + 1] = g_shown[2 * (g_shown_read % 1024) + 1];
    }
    os_unfair_lock_unlock(&g_lock);
    return n;
}
bool pixelbook_bench_covered(uint64_t host) {
    NSWindow *window = (__bridge NSWindow *)blood_mac_nswindow(host);
    return !window.visible || !(window.occlusionState & NSWindowOcclusionStateVisible);
}
bool pixelbook_bench_hot(void) { return NSProcessInfo.processInfo.thermalState >= NSProcessInfoThermalStateSerious; }

// Facts about this Mac, one per line, in the order that `Machine.read` takes them.
uint64_t pixelbook_bench_machine(uint8_t *out, uint64_t cap) {
    @autoreleasepool {
        NSProcessInfo *info = NSProcessInfo.processInfo;
        NSScreen *screen = fastest();
        char name[128] = { 0 };
        size_t size = sizeof(name) - 1;
        sysctlbyname("machdep.cpu.brand_string", name, &size, NULL, 0);
        CFTypeRef sources = IOPSCopyPowerSourcesInfo();
        NSString *power = sources ? (__bridge NSString *)IOPSGetProvidingPowerSourceType(sources) : nil;
#ifdef __OPTIMIZE__
        NSString *built = @"0";
#else
        NSString *built = @"1";
#endif
        NSString *all = [@[
            @(name), @(info.physicalMemory >> 30).stringValue, info.operatingSystemVersionString,
            @(screen.maximumFramesPerSecond).stringValue, @(screen.backingScaleFactor).stringValue,
            @(screen.frame.size.width).stringValue, @(screen.frame.size.height).stringValue,
            info.lowPowerModeEnabled ? @"1" : @"0", power ?: @"Unknown",
            NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion ? @"1" : @"0",
            @([NSFont preferredFontForTextStyle:NSFontTextStyleBody options:@{}].pointSize).stringValue, NSLocale.currentLocale.localeIdentifier, built, getenv("MISO_BACKGROUND") ? @"1" : @"0"
        ] componentsJoinedByString:@"\n"];
        if (sources) CFRelease(sources);
        return copy_out(all, out, cap);
    }
}
uint64_t pixelbook_bench_program(uint8_t *out, uint64_t cap) {
    char path[4096];
    uint32_t size = sizeof(path);
    if (_NSGetExecutablePath(path, &size) != 0) return 0;
    return copy_out(@(path).stringByResolvingSymlinksInPath, out, cap);
}
// The SHA-256 of a file, in hex.
uint64_t pixelbook_bench_digest(const uint8_t *path, uint64_t len, uint8_t *out, uint64_t cap) {
    @autoreleasepool {
        NSData *data = [NSData dataWithContentsOfFile:text_of(path, len) options:NSDataReadingMappedIfSafe error:nil];
        if (!data) return 0;
        uint8_t hash[CC_SHA256_DIGEST_LENGTH];
        CC_SHA256(data.bytes, (CC_LONG)data.length, hash);
        NSMutableString *hex = [NSMutableString new];
        for (int i = 0; i < CC_SHA256_DIGEST_LENGTH; i++) [hex appendFormat:@"%02x", hash[i]];
        return copy_out(hex, out, cap);
    }
}
// Seconds since 1970, and eight random hex digits for the name of a run.
double pixelbook_bench_now(void) { return NSDate.date.timeIntervalSince1970; }
uint64_t pixelbook_bench_chance(void) { return arc4random(); }
// A date the way this Mac writes one: "Dec 20, 2026 at 12:16 AM".
uint64_t pixelbook_bench_date(double seconds, uint8_t *out, uint64_t cap) {
    NSDateFormatter *f = [NSDateFormatter new];
    f.dateStyle = NSDateFormatterMediumStyle;
    f.timeStyle = NSDateFormatterShortStyle;
    return copy_out([f stringFromDate:[NSDate dateWithTimeIntervalSince1970:seconds]], out, cap);
}
