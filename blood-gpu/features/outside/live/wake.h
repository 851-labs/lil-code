#pragma once
#import <AppKit/AppKit.h>

/// The app's loop may be asleep, and there is news for it.
static inline void outside_wake(void) {
    [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint modifierFlags:0 timestamp:0
        windowNumber:0 context:nil subtype:0 data1:0 data2:0] atStart:NO];
}
