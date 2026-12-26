// The container of glass that flows together goes with its last pane.
#include "harness.h"

static int boxes(NSView *view) {
    int found = [view isKindOfClass:NSClassFromString(@"NSGlassEffectContainerView")] ? 1 : 0;
    for (NSView *inside in view.subviews) found += boxes(inside);
    return found;
}

static int boxes_with(uint32_t groups) {
    NativePane panes[4];
    for (uint32_t i = 0u; i < groups; i++) {
        panes[i] = (NativePane){
            .slot = 3u << 24 | (i + 1u) << 16 | 1u, .x = 120.0f + 60.0f * (float)i, .y = 60.0f,
            .w = 40.0f, .h = 36.0f, .radius = 10.0f, .alpha = 1.0f,
        };
    }
    CHECK(blood_ui_place_panes(g_host, panes, groups) != 0u);
    return boxes(g_window.contentView);
}

int main(void) {
    @autoreleasepool {
        start();
        int none = boxes_with(0u);
        // Before macOS 26 there is no glass, and nothing to hold it.
        int each = NSClassFromString(@"NSGlassEffectContainerView") ? 1 : 0;
        CHECK(boxes_with(2u) == none + 2 * each);
        CHECK(boxes_with(1u) == none + each, "%d", boxes(g_window.contentView));
        CHECK(boxes_with(0u) == none, "%d", boxes(g_window.contentView));
        CHECK(boxes_with(2u) == none + 2 * each);
        blood_ui_close(g_host);
        puts("ok");
    }
    return 0;
}
