// A press on a window without the keyboard says so.
#include "harness.h"
#import <objc/runtime.h>

static int g_raised;
static void raised(id self, SEL _cmd, id sender) { (void)self; (void)_cmd; (void)sender; g_raised++; }

static void click_at(NSPoint at, NSEventModifierFlags flags) {
    for (int up = 0; up < 2; up++) {
        NSEvent *e = [NSEvent mouseEventWithType:up ? NSEventTypeLeftMouseUp : NSEventTypeLeftMouseDown location:at
                                   modifierFlags:flags timestamp:NSProcessInfo.processInfo.systemUptime
                                    windowNumber:g_window.windowNumber context:nil eventNumber:1 clickCount:1 pressure:1.0f];
        [NSApp postEvent:e atStart:NO];
    }
    take(4u);
}

static void click(NSEventModifierFlags flags) { click_at(NSMakePoint(200.0, 150.0), flags); }

int main(void) {
    @autoreleasepool {
        start();
        click(0);
        CHECK(g_count == 1u && g_got[0].mods == UI_PRESS_FIRST, "%llu %x", g_count, g_got[0].mods);
        click(NSEventModifierFlagControl);
        CHECK(g_count == 1u && g_got[0].mods == (CTRL | 1u << 16), "%x", g_got[0].mods);
        // macOS keeps a press on the top edge for itself. The next one is not the first because of it.
        click_at(NSMakePoint(200.0, g_window.frame.size.height - 4.0), 0);
        CHECK(g_count == 0u, "%llu", g_count);
        // On what lies over glass the shell raises the window itself, though not for a Command-click.
        ClipRect over = { .rect = { 0.0f, 60.0f, 100.0f, 40.0f } };
        CHECK(blood_ui_set_overlay_hits(g_host, &over, 1u, 1u) != 0u);
        (void)blood_ui_present_frame(g_host, NULL, 0u, NULL, 0u, NULL, 0u, NULL, 0u, NULL, 0u, NULL, 0u, NULL, 0u,
                                     NULL, 0u, 0u, 0u);
        class_replaceMethod(g_window.class, @selector(makeKeyAndOrderFront:), (IMP)raised, "v@:@");
        NSPoint on_glass = NSMakePoint(50.0, g_window.frame.size.height - 80.0);
        click_at(on_glass, NSEventModifierFlagCommand);
        CHECK(g_count == 1u && (g_got[0].mods & CMD) != 0u && g_raised == 0, "%llu %d", g_count, g_raised);
        click_at(on_glass, 0);
        CHECK(g_count == 1u && g_got[0].mods == UI_PRESS_FIRST && g_raised == 1, "%x %d", g_got[0].mods, g_raised);
        // AppKit doesn't ask a view of the key window about its first press. This window can't be the key one.
        NSEvent *press = [NSEvent mouseEventWithType:NSEventTypeLeftMouseDown location:NSMakePoint(200.0, 150.0)
                                       modifierFlags:0 timestamp:0.0 windowNumber:g_window.windowNumber context:nil
                                         eventNumber:2 clickCount:1 pressure:1.0f];
        [g_window.firstResponder mouseDown:press];
        take(4u);
        CHECK(g_count == 1u && g_got[0].mods == 0u, "%llu %x", g_count, g_got[0].mods);
        blood_ui_close(g_host);
        puts("ok");
    }
    return 0;
}
