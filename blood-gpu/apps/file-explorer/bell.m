// Wakes the app's loop, from any thread. The loop then looks for answers itself.
#import <AppKit/AppKit.h>
#include <stdatomic.h>

static atomic_bool g_rung;

void file_explorer_ring(void) {
    if (atomic_exchange(&g_rung, true)) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        atomic_store(&g_rung, false);
        if (!NSApp) return;
        NSEvent *event = [NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint
                                       modifierFlags:0 timestamp:0 windowNumber:0 context:nil
                                             subtype:0 data1:0 data2:0];
        [NSApp postEvent:event atStart:NO];
    });
}
