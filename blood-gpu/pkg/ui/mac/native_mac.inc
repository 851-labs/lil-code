// Native panes under and over the Metal content, one per `View.surface` slot. Included at the end
// of shell_mac.m. macOS owns the pixels of a pane; Blood owns its place. Every pane lets the
// pointer through, so the Metal view keeps all input.
//
// slot = kind << 24 | group << 16 | id. Sidebar and inspector lie under the Metal view, glass over
// it. A material lies under it anywhere in the window; its group byte says which one, and its tint
// which corners are round. What belongs on glass is drawn in the overlay Metal layer, above every pane.
enum { UI_PANE_SIDEBAR = 1u, UI_PANE_INSPECTOR = 2u, UI_PANE_GLASS = 3u, UI_PANE_GLASS_CLEAR = 4u, UI_PANE_MATERIAL = 5u };

// Glass closer than this flows together inside one group, in points.
static const CGFloat UI_GLASS_MERGE = 20.0;
// Glass kept hidden for the next panel, so one that opens again costs no new view. Glass that was
// in a group is never kept: NSGlassEffectContainerView traps in its layout when a view that it once
// held is used outside it.
enum { UI_GLASS_SPARES = 4 };
static uint32_t pane_group_of(uint32_t slot) { return (slot >> 16) & 0xFFu; }

@class UiPaneCover;
@interface UiNativePane : NSView
@property uint32_t slot;
@property NSView *material;
@property UiPaneCover *cover;
@property NSSplitViewController *split;
@property bool nativeGlass;
@property bool seen;
@property CGFloat radius;
@property uint32_t tint;
@end
@implementation UiNativePane
- (NSView *)hitTest:(NSPoint)p { (void)p; return nil; }
- (BOOL)isFlipped { return YES; }
- (BOOL)isAccessibilityElement { return NO; }
- (NSArray *)accessibilityChildren { return @[]; }
@end

// Lies on a material while Reduce Transparency is on. macOS makes its materials opaque by itself, each in a
// color of its own; with this one, what Metal draws on a pane matches it (`under_pane_bar` in scroll.blood).
@interface UiPaneCover : NSView
@property NSColor *fill;
@property NSColor *tint;
@property NSColor *edge;
@end
@implementation UiPaneCover
- (NSView *)hitTest:(NSPoint)p { (void)p; return nil; }
- (BOOL)isAccessibilityElement { return NO; }
- (BOOL)wantsUpdateLayer { return YES; }
- (void)updateLayer {
    NSColor *solid = [self.tint colorWithAlphaComponent:1.0];
    // Mixed here, where AppKit has set the appearance that the fill depends on.
    NSColor *mixed = solid ? [self.fill blendedColorWithFraction:self.tint.alphaComponent ofColor:solid] : nil;
    self.layer.backgroundColor = (mixed ?: self.fill).CGColor;
    self.layer.borderColor = self.edge.CGColor;
    self.layer.borderWidth = self.edge ? 1.0 : 0.0;
}
@end

// Holds the panes on one side of the Metal view. Its origin is the window's top left corner, so
// panes keep their place while the window is resized.
@interface UiPaneHost : NSView
@property NSMutableDictionary<NSNumber *, UiNativePane *> *panes;
@property NSMutableArray<UiNativePane *> *spares;
@property NSMutableDictionary<NSNumber *, NSView *> *groups;
@end
@implementation UiPaneHost
- (NSView *)hitTest:(NSPoint)p { (void)p; return nil; }
- (BOOL)isFlipped { return YES; }
- (BOOL)isAccessibilityElement { return NO; }
- (NSArray *)accessibilityChildren { return @[]; }
@end

// MISO_GLASS_FALLBACK=1 shows what macOS 15 gets.
static bool glass_fallback_forced(void) {
    static int forced = -1;
    if (forced < 0) { const char *v = getenv("MISO_GLASS_FALLBACK"); forced = v && v[0] == '1'; }
    return forced == 1;
}

static bool is_pane_host(NSView *v) { return [v isKindOfClass:UiPaneHost.class]; }

static UiPaneHost *pane_host(MacShell *s, bool over, bool make) {
    NSView *root = s->window.contentView;
    NSString *name = over ? @"panes.over" : @"panes.under";
    for (NSView *v in root.subviews) if ([v isKindOfClass:[UiPaneHost class]] && [v.identifier isEqualToString:name]) return (UiPaneHost *)v;
    if (!make) return nil;
    UiPaneHost *h = [[UiPaneHost alloc] initWithFrame:root.bounds];
    h.identifier = name;
    h.wantsLayer = YES;
    h.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    h.panes = [NSMutableDictionary dictionary];
    h.spares = [NSMutableArray array];
    h.groups = [NSMutableDictionary dictionary];
    [root addSubview:h positioned:over ? NSWindowAbove : NSWindowBelow relativeTo:s->metal_view];
    return h;
}

static NSVisualEffectView *make_blur(NSRect frame, NSVisualEffectMaterial material, NSVisualEffectBlendingMode mode) {
    NSVisualEffectView *v = [[NSVisualEffectView alloc] initWithFrame:frame];
    v.material = material;
    v.blendingMode = mode;
    v.state = getenv("MISO_BACKGROUND") ? NSVisualEffectStateActive : NSVisualEffectStateFollowsWindowActiveState;
    v.wantsLayer = YES;
    return v;
}

// Only a split view item has the sidebar and inspector material of the running macOS, so a pane
// hosts one, empty. The Swift client's MaterialPane does the same.
static NSSplitViewController *make_split_material(uint32_t kind, NSRect frame) {
    NSViewController *empty = [[NSViewController alloc] init];
    empty.view = [[NSView alloc] initWithFrame:frame];
    NSSplitViewItem *item = kind == UI_PANE_SIDEBAR ? [NSSplitViewItem sidebarWithViewController:empty]
                                                    : [NSSplitViewItem inspectorWithViewController:empty];
    item.canCollapse = NO;
    item.minimumThickness = NSSplitViewItemUnspecifiedDimension;
    item.maximumThickness = NSSplitViewItemUnspecifiedDimension;
    NSSplitViewController *split = [[NSSplitViewController alloc] init];
    split.splitView.vertical = YES;
    [split addSplitViewItem:item];
    split.view.frame = frame;
    return split;
}

static UiNativePane *make_native_pane(uint32_t slot, NSRect frame) {
    UiNativePane *pane = [[UiNativePane alloc] initWithFrame:frame];
    pane.wantsLayer = YES;
    uint32_t kind = slot >> 24;
    NSRect inside = NSMakeRect(0, 0, frame.size.width, frame.size.height);
    uint32_t which = pane_group_of(slot);
    if (kind == UI_PANE_MATERIAL && which >= 2u) {
        static const NSVisualEffectMaterial materials[3] = { NSVisualEffectMaterialSidebar, NSVisualEffectMaterialWindowBackground, NSVisualEffectMaterialPopover };
        pane.material = make_blur(inside, materials[(which - 2u) % 3u], which < 5u ? NSVisualEffectBlendingModeBehindWindow : NSVisualEffectBlendingModeWithinWindow);
    } else if (kind == UI_PANE_SIDEBAR || kind == UI_PANE_INSPECTOR || kind == UI_PANE_MATERIAL) {
        if (kind == UI_PANE_MATERIAL) kind = which == 0u ? UI_PANE_SIDEBAR : UI_PANE_INSPECTOR;
        if (glass_fallback_forced()) {
            pane.material = make_blur(inside, NSVisualEffectMaterialSidebar, NSVisualEffectBlendingModeBehindWindow);
        } else {
            pane.split = make_split_material(kind, inside);
            pane.material = pane.split.view;
        }
    } else {
        if (!glass_fallback_forced()) {
            bool native = false;
            NSView *glass = make_glass_view(inside, &native);
            if (native) {
                pane.material = glass;
                pane.nativeGlass = true;
            }
        }
        if (!pane.material) {
            pane.material = make_blur(inside, NSVisualEffectMaterialPopover, NSVisualEffectBlendingModeWithinWindow);
            pane.material.layer.cornerCurve = kCACornerCurveContinuous;
            pane.material.layer.masksToBounds = YES;
        }
    }
    pane.radius = -1;
    [pane addSubview:pane.material];
    return pane;
}

static NSColor *pane_tint(uint32_t c) {
    if ((c & 0xFFu) == 0u) return nil;
    return [NSColor colorWithSRGBRed:((c >> 24) & 0xFFu) / 255.0 green:((c >> 16) & 0xFFu) / 255.0
                                blue:((c >> 8) & 0xFFu) / 255.0 alpha:(c & 0xFFu) / 255.0];
}

// The view that holds the panes of a group. Glass in one container flows together when it is near.
static NSView *pane_group(UiPaneHost *host, uint32_t group, bool native) {
    if (group == 0u || !native) return host;
    if (@available(macOS 26.0, *)) {
        NSGlassEffectContainerView *box = (NSGlassEffectContainerView *)host.groups[@(group)];
        if (box) return box.contentView;
        box = [[NSGlassEffectContainerView alloc] initWithFrame:host.bounds];
        box.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        UiPaneHost *inside = [[UiPaneHost alloc] initWithFrame:host.bounds];
        inside.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        inside.wantsLayer = YES;
        box.contentView = inside;
        box.spacing = UI_GLASS_MERGE;
        [host addSubview:box];
        host.groups[@(group)] = box;
        return inside;
    }
    return host;
}

// Takes out the containers whose last pane is gone.
static void drop_empty_groups(UiPaneHost *host) {
    if (@available(macOS 26.0, *)) {
        for (NSNumber *group in host.groups.allKeys) {
            NSGlassEffectContainerView *box = (NSGlassEffectContainerView *)host.groups[group];
            if (box.contentView.subviews.count > 0) continue;
            [box removeFromSuperview];
            [host.groups removeObjectForKey:group];
        }
    }
}

static void place_pane(UiNativePane *pane, const NativePane *p, CGFloat sc) {
    NSRect f = NSMakeRect(p->x * sc, p->y * sc, p->w * sc, p->h * sc);
    NSRect shown = f;
    bool clipped = false;
    if (p->clip_w > 0.0f && p->clip_h > 0.0f) {
        NSRect clip = NSMakeRect(p->clip_x * sc, p->clip_y * sc, p->clip_w * sc, p->clip_h * sc);
        // Glass has a shadow outside its edge, so a pane is cut only where the clip crosses it.
        if (!NSContainsRect(clip, f)) { shown = NSIntersectionRect(clip, f); clipped = true; }
    }
    if (pane.clipsToBounds != clipped) pane.clipsToBounds = clipped;
    if (!NSEqualRects(pane.frame, shown)) pane.frame = shown;
    NSRect inside = NSMakeRect(f.origin.x - shown.origin.x, f.origin.y - shown.origin.y, f.size.width, f.size.height);
    if (!NSEqualRects(pane.material.frame, inside)) pane.material.frame = inside;
    CGFloat alpha = clamp01(p->alpha);
    if (pane.alphaValue != alpha) pane.alphaValue = alpha;
    CGFloat r = MIN(p->radius * sc, MIN(f.size.width, f.size.height) / 2);
    bool material = (p->slot >> 24) == UI_PANE_MATERIAL;
    if (material && (pane.radius != r || pane.tint != p->tint)) {
        CALayer *layer = pane.material.layer;
        layer.cornerRadius = r;
        layer.cornerCurve = kCACornerCurveContinuous;
        layer.masksToBounds = r > 0;
        // The layer's larger y is the top, whatever the view says.
        layer.maskedCorners = (p->tint & 1u ? kCALayerMinXMaxYCorner : 0) | (p->tint & 2u ? kCALayerMaxXMaxYCorner : 0)
            | (p->tint & 4u ? kCALayerMinXMinYCorner : 0) | (p->tint & 8u ? kCALayerMaxXMinYCorner : 0);
        pane.radius = r;
        pane.tint = p->tint;
    }
    if (material) return;
    if (pane.radius != r) {
        pane.radius = r;
        if (pane.nativeGlass) {
            if (@available(macOS 26.0, *)) ((NSGlassEffectView *)pane.material).cornerRadius = r;
        } else if (!pane.split) pane.material.layer.cornerRadius = r;
    }
    if (pane.tint != p->tint) {
        pane.tint = p->tint;
        if (pane.nativeGlass) {
            if (@available(macOS 26.0, *)) ((NSGlassEffectView *)pane.material).tintColor = pane_tint(p->tint);
        } else if (!pane.split) pane.material.layer.backgroundColor = pane_tint(p->tint).CGColor;
    }
}

// Covers the material of `pane` with an opaque color, or uncovers it. Glass of the system is opaque enough by
// itself, and keeps its rim. The panes at the sides have the color of the area around a page.
static void cover_pane(UiNativePane *pane, bool opaque) {
    if (!opaque || pane.nativeGlass) {
        if (pane.cover) { [pane.cover removeFromSuperview]; pane.cover = nil; }
        return;
    }
    uint32_t kind = pane.slot >> 24;
    bool glass = kind == UI_PANE_GLASS || kind == UI_PANE_GLASS_CLEAR;
    if (!pane.cover) {
        pane.cover = [[UiPaneCover alloc] initWithFrame:pane.material.frame];
        pane.cover.wantsLayer = YES;
        pane.cover.layer.cornerCurve = kCACornerCurveContinuous;
        pane.cover.fill = glass ? NSColor.windowBackgroundColor : NSColor.underPageBackgroundColor;
        pane.cover.edge = glass ? NSColor.separatorColor : nil;
        [pane addSubview:pane.cover positioned:NSWindowAbove relativeTo:pane.material];
    }
    NSColor *tint = glass ? pane_tint(pane.tint) : nil;
    if (pane.cover.tint != tint && ![pane.cover.tint isEqual:tint]) {
        pane.cover.tint = tint;
        pane.cover.needsDisplay = YES;
    }
    if (!NSEqualRects(pane.cover.frame, pane.material.frame)) pane.cover.frame = pane.material.frame;
    CALayer *shape = pane.material.layer;
    pane.cover.layer.cornerRadius = pane.split ? 0.0 : shape.cornerRadius;
    pane.cover.layer.maskedCorners = shape.maskedCorners;
}

// Places every pane of the frame about to be presented and hides the rest. The changes stay in the
// thread's open transaction. The caller presents with UI_PRESENT_SYNC_TX, which adds the pixels to
// that transaction and then commits it, so panes and pixels appear together (layer_ring_mac.inc).
uint64_t blood_ui_place_panes(uint64_t host, const NativePane *panes, uint64_t count) {
    BORROW_SHELL(s, host);
    if (!s || s->headless || !s->window || !s->metal_view || ![NSThread isMainThread]) return 0;
    @autoreleasepool {
        [CATransaction setDisableActions:YES];
        if (count > 0) ui_metal_use_layer_contents(s->metal);
        NSView *root = s->window.contentView;
        CGFloat sc = s->ui_scale > 0.0f ? s->ui_scale : 1.0f;
        CGFloat left = 0, right = root.bounds.size.width;
        UiPaneHost *sides[2] = { pane_host(s, false, false), pane_host(s, true, false) };
        for (int side = 0; side < 2; side++) for (UiNativePane *p in sides[side].panes.allValues) p.seen = false;
        UiNativePane *under = nil;
        for (uint64_t i = 0; i < count; i++) {
            const NativePane *p = &panes[i];
            uint32_t kind = p->slot >> 24;
            if (kind < UI_PANE_SIDEBAR || kind > UI_PANE_MATERIAL || !(p->w > 0.0f) || !(p->h > 0.0f)) continue;
            int side = kind == UI_PANE_GLASS || kind == UI_PANE_GLASS_CLEAR;
            UiPaneHost *h = sides[side] ? sides[side] : (sides[side] = pane_host(s, side == 1, true));
            UiNativePane *pane = h.panes[@(p->slot)];
            if (!pane) {
                bool native = false;
                if (side == 1 && pane_group_of(p->slot) == 0u && h.spares.count > 0) {
                    pane = h.spares.lastObject;
                    [h.spares removeLastObject];
                } else {
                    pane = make_native_pane(p->slot, NSMakeRect(p->x * sc, p->y * sc, p->w * sc, p->h * sc));
                }
                native = pane.nativeGlass;
                pane.slot = p->slot;
                if (native) {
                    if (@available(macOS 26.0, *)) {
                        ((NSGlassEffectView *)pane.material).style = glass_style(kind == UI_PANE_GLASS_CLEAR);
                    }
                }
                h.panes[@(p->slot)] = pane;
                NSView *parent = side == 1 ? pane_group(h, pane_group_of(p->slot), native) : h;
                if (pane.superview != parent) [parent addSubview:pane];
            }
            pane.seen = true;
            if (pane.hidden) pane.hidden = NO;
            place_pane(pane, p, sc);
            cover_pane(pane, s->look_opaque);
            // Loose glass stacks in the order it was declared.
            if (side == 1 && pane.superview == h) {
                if (under && [h.subviews indexOfObjectIdenticalTo:under] > [h.subviews indexOfObjectIdenticalTo:pane]) {
                    [h addSubview:pane positioned:NSWindowAbove relativeTo:under];
                }
                under = pane;
            }
            if (kind == UI_PANE_SIDEBAR) left = MAX(left, (p->x + p->w) * sc);
            if (kind == UI_PANE_INSPECTOR) right = MIN(right, p->x * sc);
        }
        for (int side = 0; side < 2; side++) {
            UiPaneHost *h = sides[side];
            for (UiNativePane *p in h.panes.allValues) {
                if (p.seen) continue;
                [h.panes removeObjectForKey:@(p.slot)];
                if (side == 1 && pane_group_of(p.slot) == 0u && h.spares.count < UI_GLASS_SPARES) {
                    p.hidden = YES;
                    [h.spares addObject:p];
                } else {
                    [p removeFromSuperview];
                }
            }
            if (h) drop_empty_groups(h);
            // Split items and glass lay out in their own time. Do it now, inside this transaction.
            if (h) [h layoutSubtreeIfNeeded];
        }
        // The opaque backing ends where a material begins, or the desktop could not show through.
        s->pane_left = left;
        s->pane_right = root.bounds.size.width - right;
        if (s->content_bg) {
            NSRect f = NSMakeRect(left, 0, MAX(right - left, 0), root.bounds.size.height);
            if (!NSEqualRects(s->content_bg.frame, f)) s->content_bg.frame = f;
        }
    }
    return 1;
}
