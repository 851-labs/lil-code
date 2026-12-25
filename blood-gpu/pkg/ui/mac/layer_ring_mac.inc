// Metal pixels as plain layer contents, for windows with native panes. Included by metal_mac.m.
//
// A CAMetalLayer has its own queue: once the window is in view, a drawable shows one frame after the
// layer changes it was committed with, even with presentsWithTransaction. Glass would run ahead of
// what is drawn on it. The contents of a plain CALayer have no queue. They change in the same
// transaction as the panes, so both appear in the same frame.
#define UI_LAYER_RING_CAP 6

typedef struct UiLayerRing {
    IOSurface     *surf[UI_LAYER_RING_CAP];
    id<MTLTexture> tex[UI_LAYER_RING_CAP];
    CALayer       *layer;
    uint32_t       ix;
} UiLayerRing;

static void layer_ring_reset(UiLayerRing *r) {
    [r->layer removeFromSuperlayer];
    r->layer = nil;
    r->ix = 0u;
    for (uint32_t i = 0; i < UI_LAYER_RING_CAP; i++) { r->surf[i] = nil; r->tex[i] = nil; }
}

static bool layer_ring_make(UiLayerRing *r, uint32_t i, id<MTLDevice> device, MTLPixelFormat format, CGColorSpaceRef space, NSInteger w, NSInteger h) {
    r->tex[i] = nil;
    r->surf[i] = [[IOSurface alloc] initWithProperties:@{
        IOSurfacePropertyKeyWidth: @(w), IOSurfacePropertyKeyHeight: @(h),
        IOSurfacePropertyKeyBytesPerElement: @4, IOSurfacePropertyKeyPixelFormat: @((uint32_t)kCVPixelFormatType_32BGRA),
    }];
    if (!r->surf[i]) return false;
    CFTypeRef plist = space ? CGColorSpaceCopyPropertyList(space) : NULL;
    if (plist) { IOSurfaceSetValue((__bridge IOSurfaceRef)r->surf[i], kIOSurfaceColorSpace, plist); CFRelease(plist); }
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:format width:(NSUInteger)w height:(NSUInteger)h mipmapped:NO];
    d.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
    d.storageMode = MTLStorageModeShared;
    r->tex[i] = [device newTextureWithDescriptor:d iosurface:(__bridge IOSurfaceRef)r->surf[i] plane:0];
    if (!r->tex[i]) r->surf[i] = nil;
    return r->tex[i] != nil;
}

// A texture of `w` by `h` pixels that the window server has finished with, in the colors of `host`.
// Older ones come first and a new one is made only when all are busy.
static id<MTLTexture> layer_ring_next_sized(UiLayerRing *r, id<MTLDevice> device, CAMetalLayer *host, NSInteger w, NSInteger h) {
    if (w < 1 || h < 1) return nil;
    uint32_t pick = UI_LAYER_RING_CAP, empty = UI_LAYER_RING_CAP;
    for (uint32_t k = 1; k <= UI_LAYER_RING_CAP; k++) {
        uint32_t i = (r->ix + k) % UI_LAYER_RING_CAP;
        if (r->surf[i] && (r->surf[i].width != w || r->surf[i].height != h)) { r->surf[i] = nil; r->tex[i] = nil; }
        if (!r->surf[i]) { if (empty == UI_LAYER_RING_CAP) empty = i; }
        else if (!r->surf[i].inUse) { pick = i; break; }
    }
    if (pick == UI_LAYER_RING_CAP) {
        if (empty == UI_LAYER_RING_CAP) return nil;
        pick = empty;
        if (!layer_ring_make(r, pick, device, host.pixelFormat, host.colorspace, w, h)) return nil;
    }
    r->ix = pick;
    return r->tex[pick];
}

// One as large as `host` draws.
static id<MTLTexture> layer_ring_next(UiLayerRing *r, id<MTLDevice> device, CAMetalLayer *host) {
    return layer_ring_next_sized(r, device, host, (NSInteger)host.drawableSize.width, (NSInteger)host.drawableSize.height);
}

// Keeps the shown surface and the one after it. The others hold a window's worth of pixels each, and
// a window at rest has no use for them.
static void layer_ring_trim(UiLayerRing *r) {
    bool spare = false;
    for (uint32_t k = 1; k < UI_LAYER_RING_CAP; k++) {
        uint32_t i = (r->ix + k) % UI_LAYER_RING_CAP;
        if (!r->surf[i] || r->surf[i].inUse) continue;
        if (!spare) { spare = true; continue; }
        r->surf[i] = nil;
        r->tex[i] = nil;
    }
}

// A layer that changes at once, without the fades of Core Animation.
static CALayer *layer_ring_layer(void) {
    CALayer *layer = [CALayer layer];
    layer.anchorPoint = CGPointZero;
    layer.contentsGravity = kCAGravityResize;
    layer.actions = @{ @"contents": NSNull.null, @"bounds": NSNull.null, @"position": NSNull.null, @"hidden": NSNull.null,
        @"sublayers": NSNull.null, kCAOnOrderIn: NSNull.null, kCAOnOrderOut: NSNull.null };
    return layer;
}

// Shows the texture that layer_ring_next returned. The change waits in the open transaction.
static void layer_ring_show(UiLayerRing *r, CAMetalLayer *host) {
    if (!r->layer) r->layer = layer_ring_layer();
    if (r->layer.superlayer != host) [host insertSublayer:r->layer atIndex:0];
    IOSurface *surf = r->surf[r->ix];
    CGFloat scale = host.contentsScale > 0 ? host.contentsScale : 1;
    CGRect b = CGRectMake(0, 0, (CGFloat)surf.width / scale, (CGFloat)surf.height / scale);
    // Pinned to the top left, also while the view is another size than the pixels.
    CGPoint at = CGPointMake(0, host.isGeometryFlipped ? 0 : host.bounds.size.height - b.size.height);
    if (r->layer.contentsScale != scale) r->layer.contentsScale = scale;
    if (!CGRectEqualToRect(r->layer.bounds, b)) r->layer.bounds = b;
    if (!CGPointEqualToPoint(r->layer.position, at)) r->layer.position = at;
    r->layer.contents = surf;
}
