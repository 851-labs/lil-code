// Quitting when another program asks: the Dock, a script, or macOS before it logs out or restarts.
//
// AppKit answers that event itself. It takes "no" as the answer unless the app ends inside
// applicationShouldTerminate: or a loop nested in it, and the app's own loop can run in neither. So the event waits
// here for its answer while the app goes on. It is yes when the last window has closed, and macOS then waits for the
// process to end. It is no when the app says so with blood_ui_refuse_quit, which stops logging out.

static bool count_window(void *shell, void *count) {
    if (!((MacShell *)shell)->headless) ++*(uint32_t *)count;
    return false;
}

@interface UiQuitEvents : NSObject
@end
@implementation UiQuitEvents {
    NSPointerArray *_waiting;
}
- (void)quit:(NSAppleEventDescriptor *)event reply:(NSAppleEventDescriptor *)reply {
    (void)event;
    (void)reply;
    if (fan_out_quit_app() == 0u) { [NSApp terminate:nil]; return; }
    if (!_waiting) {
        _waiting = [[NSPointerArray alloc] initWithOptions:NSPointerFunctionsOpaqueMemory | NSPointerFunctionsOpaquePersonality];
    }
    [_waiting addPointer:(void *)[NSAppleEventManager.sharedAppleEventManager suspendCurrentAppleEvent]];
}
// Every event that waits gets the same answer.
- (uint64_t)answer:(bool)yes {
    NSAppleEventManager *events = NSAppleEventManager.sharedAppleEventManager;
    NSPointerArray *waiting = _waiting;
    _waiting = nil;
    for (NSUInteger i = 0u; i < waiting.count; i++) {
        NSAppleEventManagerSuspensionID one = (NSAppleEventManagerSuspensionID)[waiting pointerAtIndex:i];
        if (!yes) {
            [[events replyAppleEventForSuspensionID:one]
                setParamDescriptor:[NSAppleEventDescriptor descriptorWithInt32:userCanceledErr] forKeyword:keyErrorNumber];
        }
        [events resumeWithSuspensionID:one];
    }
    return waiting.count;
}
- (void)answerWhenClosed {
    uint32_t windows = 0u;
    if (!_waiting) return;
    (void)ui_host_table_for_each(&g_shells, count_window, &windows);
    if (windows == 0u) (void)[self answer:true];
}
@end

static UiQuitEvents *g_quit_events;

uint64_t blood_ui_refuse_quit(void) {
    if (![NSThread isMainThread]) return 0u;
    @autoreleasepool { return [g_quit_events answer:false]; }
}

static void take_quit_events(void) {
    g_quit_events = [[UiQuitEvents alloc] init];
    [NSAppleEventManager.sharedAppleEventManager setEventHandler:g_quit_events andSelector:@selector(quit:reply:)
                                                   forEventClass:kCoreEventClass andEventID:kAEQuitApplication];
}
