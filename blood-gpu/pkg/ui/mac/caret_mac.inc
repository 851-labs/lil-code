// The caret in a layer of its own. Included by metal_mac.m after layer_ring_mac.inc.
//
// Metal draws the caret once, with the same shader as every other quad, and Core Animation fades it.
// So a window with the keyboard draws no frames while nobody types. The layer lies on the pixels it
// belongs to and changes in their transaction. A caret that something is drawn over stays in the frame,
// where it doesn't blink.

// The fade is as long as four frames of a 120 Hz display on both sides of a second-long blink.
static const double CARET_HALF_S = 0.53, CARET_FADE_S = 0.033;
// Pixels around the caret for soft edges and for a place between two pixels.
enum { CARET_PAD_PX = 2 };

typedef struct UiCaret {
    UiLayerRing ring;       // ring.layer is the caret's layer
    QuadInst    quad;       // as last drawn, from the corner of its texture
    ClipRect    clip;
    bool        drawn;
    uint32_t    beat;       // the blink that runs, or 0
    bool        held;       // solid for now
} UiCaret;

// Where the caret of one frame goes.
typedef struct UiCaretPlan {
    bool           on;
    bool           overlay;
    QuadInst       quad;
    ClipRect       clip;
    NSInteger      x, y, w, h;  // pixels from the top left corner of the window
    uint32_t       beat;
    id<MTLTexture> tex;         // nil when the last picture still fits
} UiCaretPlan;

static bool rects_meet(blood_f32x4 a, blood_f32x4 b) {
    return a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3];
}

// Whether one of these quads puts anything on `rect`.
static bool quads_meet(const QuadInst *quads, uint32_t from, uint32_t to, const ClipRect *clips, blood_f32x4 rect) {
    for (uint32_t i = from; i < to; i++) {
        const QuadInst *q = &quads[i];
        if (!rects_meet(q->rect, rect)) continue;
        if (q->kind == 0u && !((float)q->fill[3] > 0.0f)) continue;
        blood_f32x4 clip = (q->flags & UI_FLAG_CLIP_INDEX) ? clips[q->flags >> 16].rect : q->clip;
        bool clipped = (q->flags & UI_FLAG_CLIP_INDEX) || clip[0] != 0 || clip[1] != 0 || clip[2] != 0 || clip[3] != 0;
        if (!clipped || rects_meet(clip, rect)) return true;
    }
    return false;
}

// Reads the caret `q` and measures the piece of the window that it needs.
static UiCaretPlan caret_plan(const QuadInst *q, const ClipRect *clips, float scale, bool overlay) {
    UiCaretPlan p = { .on = true, .overlay = overlay, .quad = *q, .beat = (uint32_t)q->shadow[2] };
    p.x = (NSInteger)floorf(q->rect[0] * scale) - CARET_PAD_PX;
    p.y = (NSInteger)floorf(q->rect[1] * scale) - CARET_PAD_PX;
    // One pixel more than it covers, so that the size is the same wherever it stands.
    p.w = (NSInteger)ceilf(q->rect[2] * scale) + 1 + 2 * CARET_PAD_PX;
    p.h = (NSInteger)ceilf(q->rect[3] * scale) + 1 + 2 * CARET_PAD_PX;
    float x = (float)p.x / scale, y = (float)p.y / scale;
    bool indexed = (q->flags & UI_FLAG_CLIP_INDEX) != 0u;
    bool clipped = indexed || q->clip[0] != 0 || q->clip[1] != 0 || q->clip[2] != 0 || q->clip[3] != 0;
    if (indexed) p.clip = clips[q->flags >> 16];
    else p.clip.rect = q->clip;
    if (!clipped) p.clip.rect = q->rect;
    p.clip.rect[0] -= x;
    p.clip.rect[1] -= y;
    p.quad.rect[0] -= x;
    p.quad.rect[1] -= y;
    p.quad.clip = clipped ? p.clip.rect : (blood_f32x4){ 0, 0, 0, 0 };
    p.quad.flags = indexed ? UI_FLAG_CLIP_INDEX : 0u;
    p.quad.shadow[2] = 0;
    if (clipped && !rects_meet(p.clip.rect, p.quad.rect)) p.on = false;
    return p;
}

// Draws the caret if it looks different from last time.
static bool caret_encode(UiCaret *c, UiCaretPlan *p, id<MTLCommandBuffer> cb,
    id<MTLRenderPipelineState> pso, CAMetalLayer *host, float scale) {
    bool same = memcmp(&c->quad, &p->quad, sizeof(p->quad)) == 0 && memcmp(&c->clip, &p->clip, sizeof(p->clip)) == 0;
    if (c->drawn && same) return true;
    p->tex = layer_ring_next_sized(&c->ring, cb.device, host, p->w, p->h);
    if (!p->tex) return false;
    MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
    pass.colorAttachments[0].texture = p->tex;
    pass.colorAttachments[0].loadAction = MTLLoadActionClear;
    pass.colorAttachments[0].storeAction = MTLStoreActionStore;
    pass.colorAttachments[0].clearColor = MTLClearColorMake(0.0, 0.0, 0.0, 0.0);
    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass];
    if (!enc) return false;
    FrameUniforms u = { { (float)p->w / scale, (float)p->h / scale }, scale, 0u };
    float px[2] = { (float)p->w, (float)p->h };
    [enc setRenderPipelineState:pso];
    [enc setVertexBytes:&p->quad length:sizeof(p->quad) atIndex:0];
    [enc setVertexBytes:&u length:sizeof(u) atIndex:1];
    [enc setFragmentBytes:&p->quad length:sizeof(p->quad) atIndex:0];
    [enc setFragmentBytes:&u length:sizeof(u) atIndex:1];
    [enc setFragmentBytes:&p->clip length:sizeof(p->clip) atIndex:2];
    [enc setFragmentBytes:px length:sizeof(px) atIndex:4];
    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6];
    [enc endEncoding];
    return true;
}

// Solid for half a second, then off and on for as long as nothing happens.
static void caret_blink(UiCaret *c, uint32_t beat) {
    bool blinks = beat != 0u && !c->held && !AXPrefersNonBlinkingTextInsertionIndicator();
    if (c->beat == (blinks ? beat : 0u)) return;
    c->beat = blinks ? beat : 0u;
    [c->ring.layer removeAnimationForKey:@"blink"];
    if (!blinks) return;
    double whole = 2.0 * CARET_HALF_S, step = CARET_FADE_S / whole;
    CAKeyframeAnimation *a = [CAKeyframeAnimation animationWithKeyPath:@"opacity"];
    a.calculationMode = kCAAnimationDiscrete;
    a.values = @[ @(2.0 / 3.0), @(1.0 / 3.0), @0.0, @(1.0 / 3.0), @(2.0 / 3.0), @1.0 ];
    a.keyTimes = @[ @0.0, @(step), @(2.0 * step), @0.5, @(0.5 + step), @(0.5 + 2.0 * step), @1.0 ];
    a.duration = whole;
    a.repeatCount = HUGE_VALF;
    a.beginTime = [c->ring.layer convertTime:CACurrentMediaTime() fromLayer:nil] + CARET_HALF_S;
    a.preferredFrameRateRange = CAFrameRateRangeMake(10.0f, 30.0f, 30.0f);
    [c->ring.layer addAnimation:a forKey:@"blink"];
}

static void caret_hide(UiCaret *c) {
    if (!c->ring.layer || c->ring.layer.hidden) return;
    caret_blink(c, 0u);
    c->ring.layer.hidden = YES;
}

// Puts the caret on the pixels of `under`. The change waits in the open transaction, as theirs does.
static void caret_show(UiCaret *c, const UiCaretPlan *p, CALayer *under, CGFloat scale) {
    if (!c->ring.layer) c->ring.layer = layer_ring_layer();
    CALayer *layer = c->ring.layer;
    if (layer.superlayer != under) {
        [under addSublayer:layer];
        c->beat = 0u;
    }
    if (p->tex) {
        layer.contents = c->ring.surf[c->ring.ix];
        c->quad = p->quad;
        c->clip = p->clip;
        c->drawn = true;
    }
    CGRect b = CGRectMake(0, 0, (CGFloat)p->w / scale, (CGFloat)p->h / scale);
    CGFloat y = (CGFloat)p->y / scale;
    if (![under contentsAreFlipped]) y = under.bounds.size.height - y - b.size.height;
    CGPoint at = CGPointMake((CGFloat)p->x / scale, y);
    if (layer.contentsScale != scale) layer.contentsScale = scale;
    if (!CGRectEqualToRect(layer.bounds, b)) layer.bounds = b;
    if (!CGPointEqualToPoint(layer.position, at)) layer.position = at;
    if (layer.hidden) layer.hidden = NO;
    caret_blink(c, p->beat);
}

// Keeps the caret solid, or lets it blink again as `beat`.
static void caret_hold(UiCaret *c, bool held, uint32_t beat) {
    if (c->held == held) return;
    c->held = held;
    if (c->ring.layer && !c->ring.layer.hidden) caret_blink(c, beat);
}
