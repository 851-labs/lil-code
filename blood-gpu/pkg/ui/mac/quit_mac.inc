// Quitting when another program asks: the Dock, a script, or macOS before it logs out or restarts.
//
// AppKit answers that event itself. It takes "no" as the answer unless the app ends inside
// applicationShouldTerminate: or a loop nested in it, and the app's own loop can run in neither. So the event waits
// here for its answer while the app goes on, and gets it when the last window has closed. Nothing says no: an app
// that has something to keep does so before it closes its windows or after, and macOS waits for the process to end.

static bool count_window(void *shell, void *count) {
    if (!((MacShell *)shell)->headless) ++*(uint32_t *)count;
    return false;
}

@interface UiQuitEvents : NSObject
@end
@implementation UiQuitEvents {
    NSAppleEventManagerSuspensionID _waiting;
}
- (void)quit:(NSAppleEventDescriptor *)event reply:(NSAppleEventDescriptor *)reply {
    (void)event;
    (void)reply;
    if (fan_out_quit_app() == 0u) { [NSApp terminate:nil]; return; }
    // One that comes while another waits is answered at once: the app is quitting.
    if (!_waiting) _waiting = [NSAppleEventManager.sharedAppleEventManager suspendCurrentAppleEvent];
}
- (void)answerWhenClosed {
    uint32_t windows = 0u;
    if (_waiting) (void)ui_host_table_for_each(&g_shells, count_window, &windows);
    if (!_waiting || windows > 0u) return;
    NSAppleEventManagerSuspensionID waiting = _waiting;
    _waiting = NULL;
    [NSAppleEventManager.sharedAppleEventManager resumeWithSuspensionID:waiting];
}
@end

static UiQuitEvents *g_quit_events;

static void take_quit_events(void) {
    g_quit_events = [[UiQuitEvents alloc] init];
    [NSAppleEventManager.sharedAppleEventManager setEventHandler:g_quit_events andSelector:@selector(quit:reply:)
                                                   forEventClass:kCoreEventClass andEventID:kAEQuitApplication];
}
