// Native panes under and over the Metal content, one per `View.surface` slot. Included at the end
// of shell_mac.m. macOS owns the pixels of a pane; Blood owns its place. Every pane lets the
// pointer through, so the Metal view keeps all input.
//
// slot = kind << 24 | id. Sidebar and inspector lie under the Metal view, glass over it. What
// belongs on glass is drawn in the overlay Metal layer, above every pane.
enum { UI_PANE_SIDEBAR = 1u, UI_PANE_INSPECTOR = 2u, UI_PANE_GLASS = 3u };

typedef struct NativePane { uint32_t slot, visible; float x, y, w, h, radius, pad; } NativePane;
_Static_assert(sizeof(NativePane) == 32, "NativePane matches ui.engine.PaneInst");

@interface UiNativePane : NSView
@property uint32_t slot;
@property NSView *material;
@property bool nativeGlass;
@end
@implementation UiNativePane
- (NSView *)hitTest:(NSPoint)p { (void)p; return nil; }
- (BOOL)isFlipped { return YES; }
- (BOOL)isAccessibilityElement { return NO; }
@end

// LIL_GLASS_FALLBACK=1 shows what macOS 15 gets.
static bool glass_fallback_forced(void) {
    static int forced = -1;
    if (forced < 0) { const char *v = getenv("LIL_GLASS_FALLBACK"); forced = v && v[0] == '1'; }
    return forced == 1;
}

static UiNativePane *make_native_pane(uint32_t slot, NSRect frame) {
    UiNativePane *pane = [[UiNativePane alloc] initWithFrame:frame];
    pane.slot = slot;
    pane.wantsLayer = YES;
    uint32_t kind = slot >> 24;
    NSRect inside = NSMakeRect(0, 0, frame.size.width, frame.size.height);
    if (kind == UI_PANE_GLASS && !glass_fallback_forced()) {
        if (@available(macOS 26.0, *)) {
            bool native = false;
            pane.material = make_glass_view(inside, &native);
            pane.nativeGlass = native;
        }
    }
    if (!pane.material) {
        NSVisualEffectView *v = [[NSVisualEffectView alloc] initWithFrame:inside];
        v.material = kind == UI_PANE_GLASS ? NSVisualEffectMaterialPopover : NSVisualEffectMaterialSidebar;
        v.blendingMode = kind == UI_PANE_GLASS ? NSVisualEffectBlendingModeWithinWindow : NSVisualEffectBlendingModeBehindWindow;
        v.state = getenv("LIL_BACKGROUND") ? NSVisualEffectStateActive : NSVisualEffectStateFollowsWindowActiveState;
        v.wantsLayer = YES;
        v.layer.cornerCurve = kCACornerCurveContinuous;
        v.layer.masksToBounds = YES;
        pane.material = v;
    }
    pane.material.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    [pane addSubview:pane.material];
    return pane;
}

// Places every pane of the frame about to be presented and removes the rest. The caller presents
// with UI_PRESENT_SYNC_TX, so panes and pixels land in one transaction.
uint64_t blood_ui_place_panes(uint64_t host, const NativePane *panes, uint64_t count) {
    BORROW_SHELL(s, host);
    if (!s || s->headless || !s->window || !s->metal_view || ![NSThread isMainThread]) return 0;
    @autoreleasepool {
        NSView *root = s->window.contentView;
        CGFloat sc = s->ui_scale > 0.0f ? s->ui_scale : 1.0f;
        CGFloat height = root.bounds.size.height, left = 0, right = root.bounds.size.width;
        NSMutableArray<UiNativePane *> *old = [NSMutableArray array];
        for (NSView *v in root.subviews) if ([v isKindOfClass:[UiNativePane class]]) [old addObject:(UiNativePane *)v];
        [CATransaction begin];
        [CATransaction setDisableActions:YES];
        for (uint64_t i = 0; i < count; i++) {
            NativePane p = panes[i];
            uint32_t kind = p.slot >> 24;
            if (!p.visible || kind < UI_PANE_SIDEBAR || kind > UI_PANE_GLASS) continue;
            NSRect f = NSMakeRect(p.x * sc, height - (p.y + p.h) * sc, p.w * sc, p.h * sc);
            UiNativePane *pane = nil;
            for (UiNativePane *o in old) if (o.slot == p.slot) { pane = o; break; }
            if (pane) [old removeObject:pane];
            else {
                pane = make_native_pane(p.slot, f);
                if (kind == UI_PANE_GLASS) [root addSubview:pane positioned:NSWindowAbove relativeTo:s->metal_view];
                else [root addSubview:pane positioned:NSWindowBelow relativeTo:s->metal_view];
            }
            if (!NSEqualRects(pane.frame, f)) pane.frame = f;
            CGFloat r = p.radius * sc;
            if (pane.nativeGlass) set_glass_kvc_safe(pane.material, @(r), @"cornerRadius", @"setCornerRadius:");
            else pane.material.layer.cornerRadius = r;
            if (kind == UI_PANE_SIDEBAR) left = MAX(left, NSMaxX(f));
            if (kind == UI_PANE_INSPECTOR) right = MIN(right, NSMinX(f));
        }
        for (UiNativePane *o in old) [o removeFromSuperview];
        // The opaque backing ends where a material begins, or the desktop could not show through.
        if (s->content_bg) s->content_bg.frame = NSMakeRect(left, 0, MAX(right - left, 0), height);
        [CATransaction commit];
    }
    return 1;
}
