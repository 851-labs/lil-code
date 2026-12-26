// Glass and blurs: quads that show what was drawn before them. Included by metal_mac.m.
//
// The encoder puts them first in their draw band, so a frame stops at most once in a band (glass_draw).
// There it closes the pass, blurs all that is drawn so far and goes on. When every place that glass can see
// looks as it did in the last frame, the blur is kept and the pass isn't closed at all.

// The blur, like the shaders of glass, is from ZeroKit (github.com/OskarGroth/ZeroKit), Copyright (c) 2026
// Oskar Groth / Cindori, MIT License. Every program carries the notice, however it is packaged.
__attribute__((used)) static const char ui_third_party_notices[] = {
#embed "../../../THIRD_PARTY_NOTICES.md"
, 0 };

#define QUAD_LIQUID 6u

// Watched pieces have the numbers below this one (MAX_WATCHES in motion/book.blood).
#define GLASS_SEEN 64u

// How far the shadow of raised glass goes.
#define GLASS_SHADOW 40.0f

// How much of each kind the frame has drawn so far. The base layer comes first in every array.
typedef struct { uint32_t quads, tris, images, strokes, icons, glyphs; } GlassUnder;

typedef struct {
    id<MTLCommandBuffer>    cb;
    id<MTLTexture>          target;
    const UiLastFrame      *f;
    const UiMetalPipelines *psos;
} GlassPass;

static bool is_glass_quad(const QuadInst *q) {
    if (!(q->rect[2] > 0.0f) || !(q->rect[3] > 0.0f) || !((float)q->border[3] > 0.004f)) return false;
    return q->kind == QUAD_LIQUID || (q->flags & QUAD_FROST) != 0u;
}

static inline bool is_solid_glass(const QuadInst *q) { return q->kind == QUAD_LIQUID && ((uint32_t)(float)q->shadow[1] & 2u); }

// How far around itself it looks. Large glass takes on the color of what lies around it (glass_body).
static inline float glass_sight(const QuadInst *q) {
    if (is_solid_glass(q)) return 0.0f;
    if (q->kind != QUAD_LIQUID) return 60.0f;
    return fminf(q->rect[2], q->rect[3]) > 40.0f ? 140.0f : 40.0f;
}

// For glass that a frame has no room for.
static void glass_flatten(QuadInst *q) {
    q->flags &= ~QUAD_FROST;
    if (q->kind != QUAD_LIQUID) return;
    q->kind = 0u;
    uint32_t tone = (uint32_t)(float)q->shadow[1];
    float gray = 0.9f - 0.87f * (float)q->second_ink[3];
    q->fill = q->second_ink;
    // Only solid glass has a color of its own. A lens lies over words, which a plain one would hide.
    if (!(tone & 2u)) q->fill = (blood_f16x4){ (_Float16)gray, (_Float16)gray, (_Float16)gray, 1 };
    if (tone & 8u) q->fill = (blood_f16x4){ 0 };
    q->border = q->shadow = (blood_f16x4){ 0 };
}

static void glass_forget(UiMetal *m) {
    for (uint32_t i = 0; i < GLASS_CUTS; i++) m->glass[i].places = 0u;
}

// A command buffer keeps what it still reads.
static void glass_release(UiMetal *m) {
    for (uint32_t i = 0; i < GLASS_CUTS; i++) m->glass[i] = (GlassCut){ 0 };
    m->glass_idle_frames = 0u;
}

typedef struct { uint64_t hash; } GlassSum;

static void glass_add(GlassSum *s, const void *bytes, size_t len) {
    const uint8_t *at = bytes;
    uint64_t h = s->hash;
    for (; len >= 8u; len -= 8u, at += 8u) {
        uint64_t word;
        memcpy(&word, at, 8u);
        h = (h ^ word) * 0x9E3779B97F4A7C15uLL;
        h ^= h >> 32;
    }
    uint64_t rest = len;
    memcpy(&rest, at, len);
    h = (h ^ rest) * 0x9E3779B97F4A7C15uLL;
    s->hash = h ^ (h >> 32);
}

// What the clip in `ix` cuts, not where it lies: its number changes with what comes before it. Letters and symbols
// have their soft edge and their kind of ink above the number.
static void glass_add_clip(GlassSum *s, const InstanceBuffer *clips, uint32_t ix) {
    uint32_t at = ix & 0xFFFFu, marks = ix & ~0xFFFFu;
    if (at >= clips->capacity) { glass_add(s, &ix, sizeof(ix)); return; }
    glass_add(s, &((const ClipRect *)clips->items)[at], sizeof(ClipRect));
    glass_add(s, &marks, sizeof(marks));
}

// Boxes here are x0, y0, x1, y1.
static inline bool boxes_meet(simd_float4 a, simd_float4 b) {
    return a.x < b.z && b.x < a.z && a.y < b.w && b.y < a.w;
}
static inline simd_float4 box_grow(simd_float4 b, float by) { return b + (simd_float4){ -by, -by, by, by }; }
static inline simd_float4 box_join(simd_float4 a, simd_float4 b) {
    return (simd_float4){ fminf(a.x, b.x), fminf(a.y, b.y), fmaxf(a.z, b.z), fmaxf(a.w, b.w) };
}
static inline simd_float4 quad_box(const QuadInst *q) {
    return (simd_float4){ q->rect[0], q->rect[1], q->rect[0] + q->rect[2], q->rect[1] + q->rect[3] };
}

static void glass_add_marks(GlassSum *s, const GlyphInst *g, const uint16_t *tex, uint32_t n, simd_float4 place, float scale,
    const InstanceBuffer *clips) {
    simd_float4 px = place * scale;
    for (uint32_t i = 0; i < n; i++) {
        simd_float4 box = { g[i].pos[0], g[i].pos[1], g[i].pos[0] + (float)g[i].size[0] + 1.0f, g[i].pos[1] + (float)g[i].size[1] + 1.0f };
        if (!boxes_meet(box, px)) continue;
        GlyphInst one = g[i];
        one.clip_ix = 0u;
        glass_add(s, &one, sizeof(one));
        glass_add_clip(s, clips, g[i].clip_ix);
        if (tex) glass_add(s, &tex[i], sizeof(tex[i]));
    }
}

// A number for all that is drawn at `place`, or 0 when something there can change by itself.
static uint64_t glass_key(UiMetal *m, const GlassPass *p, GlassUnder n, simd_float4 place) {
    if (m->materials.any || m->icon_atlas_prev || m->atlas_needs_clear || m->color_atlas_needs_clear) return 0u;
    const InstanceSlot *slot = &m->slots[p->f->ri];
    const InstanceBuffer *clips = &slot->clips;
    GlassSum s = { 1u };
    glass_add(&s, &m->shader_reload_gen, sizeof(m->shader_reload_gen));
    glass_add(&s, &p->f->uniforms, offsetof(FrameUniforms, frame_ix));
    glass_add(&s, &m->clear, sizeof(m->clear));
    const QuadInst *quads = slot->quads.items;
    // Glass down there shows more than what is right under it, and that counts here too.
    for (uint32_t i = n.quads; i > 0u; i--) {
        const QuadInst *q = &quads[i - 1u];
        if (!is_glass_quad(q) || !boxes_meet(box_grow(quad_box(q), q->kind == QUAD_LIQUID ? GLASS_SHADOW : 2.0f), place)) continue;
        place = box_join(place, box_grow(quad_box(q), glass_sight(q)));
    }
    const ImageInst *images = slot->images.items;
    for (uint32_t i = 0; i < n.images; i++) {
        simd_float4 box = { images[i].rect[0], images[i].rect[1], images[i].rect[0] + images[i].rect[2], images[i].rect[1] + images[i].rect[3] };
        if (boxes_meet(box, place)) return 0u;
    }
    for (uint32_t i = 0; i < n.quads; i++) {
        QuadInst q = quads[i];
        float around = 2.0f;
        if (q.kind == 0u && (float)q.shadow[3] > 0.0f) around += (float)q.shadow[0] * 2.5f + fabsf((float)q.shadow[1]);
        if (q.kind == QUAD_LIQUID) around = GLASS_SHADOW;
        if (!boxes_meet(box_grow(quad_box(&q), around), place)) continue;
        if (q.flags & UI_FLAG_CLIP_INDEX) {
            glass_add_clip(&s, clips, q.flags >> 16u);
            q.flags &= 0xFFFFu;
        }
        q.flags &= ~UI_FLAG_DRAW_BAND_MASK;
        glass_add(&s, &q, sizeof(q));
    }
    const TriInst *tris = slot->tris.items;
    for (uint32_t i = 0; i < n.tris; i++) {
        TriInst t = tris[i];
        simd_float4 box = {
            fminf(t.a[0], fminf(t.b[0], t.c[0])) - 1.0f, fminf(t.a[1], fminf(t.b[1], t.c[1])) - 1.0f,
            fmaxf(t.a[0], fmaxf(t.b[0], t.c[0])) + 1.0f, fmaxf(t.a[1], fmaxf(t.b[1], t.c[1])) + 1.0f,
        };
        if (!boxes_meet(box, place)) continue;
        glass_add_clip(&s, clips, t.meta[0]);
        t.meta[0] = 0u;
        glass_add(&s, &t, sizeof(t));
    }
    const StrokeInst *strokes = slot->strokes.items;
    for (uint32_t i = 0; i < n.strokes; i++) {
        StrokeInst t = strokes[i];
        // An arc can go around its whole circle, whose size only the shader works out. Any arc counts.
        float w = t.end_w[2] + 2.0f;
        simd_float4 box = {
            fminf(t.ctrl[0], fminf(t.ctrl[2], t.end_w[0])) - w, fminf(t.ctrl[1], fminf(t.ctrl[3], t.end_w[1])) - w,
            fmaxf(t.ctrl[0], fmaxf(t.ctrl[2], t.end_w[0])) + w, fmaxf(t.ctrl[1], fmaxf(t.ctrl[3], t.end_w[1])) + w,
        };
        if ((t.meta[3] & 3u) != 2u && !boxes_meet(box, place)) continue;
        glass_add_clip(&s, clips, t.meta[0]);
        t.meta[0] = 0u;
        glass_add(&s, &t, sizeof(t));
    }
    float scale = p->f->uniforms.scale;
    glass_add_marks(&s, slot->icons.items, NULL, n.icons, place, scale, clips);
    if (n.glyphs) glass_add_marks(&s, slot->glyphs.items, glyph_textures(&slot->glyphs), n.glyphs, place, scale, clips);
    return s.hash ? s.hash : 1u;
}

// 10 bits a color keep wide blurs smooth, and unlike floats can't hold a value that isn't a number, which the
// levels would spread over all glass.
static bool glass_texture(UiMetal *m, GlassCut *cut) {
    NSUInteger w = MAX((NSUInteger)m->width_pt / 2u, 1u), h = MAX((NSUInteger)m->height_pt / 2u, 1u);
    if (cut->tex && cut->tex.width == w && cut->tex.height == h) return true;
    MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGB10A2Unorm width:w height:h mipmapped:YES];
    td.mipmapLevelCount = MIN(td.mipmapLevelCount, GLASS_LEVELS);
    td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
    td.storageMode = MTLStorageModePrivate;
    *cut = (GlassCut){ .tex = [m->device newTextureWithDescriptor:td] };
    for (NSUInteger i = 0; i < td.mipmapLevelCount; i++) {
        cut->level[i] = [cut->tex newTextureViewWithPixelFormat:td.pixelFormat textureType:MTLTextureType2D levels:NSMakeRange(i, 1u) slices:NSMakeRange(0u, 1u)];
        if (!cut->level[i]) { *cut = (GlassCut){ 0 }; return false; }
    }
    return cut->tex != nil;
}

// The places that the glass in [from, to) of the list can see, apart from each other.
static uint32_t glass_places(const UiMetal *m, const GlassPass *p, uint32_t from, uint32_t to,
    simd_float4 place[GLASS_PLACES]) {
    const QuadInst *quads = m->slots[p->f->ri].quads.items;
    simd_float4 window = { 0.0f, 0.0f, (float)m->width_pt, (float)m->height_pt };
    uint32_t n = 0u;
    for (uint32_t i = from; i < to; i++) {
        const QuadInst *q = &quads[p->f->glass_ix[i]];
        if (is_solid_glass(q)) continue;
        simd_float4 box = box_grow(quad_box(q), glass_sight(q));
        box = (simd_float4){ fmaxf(box.x, 0.0f), fmaxf(box.y, 0.0f), fminf(box.z, window.z), fminf(box.w, window.w) };
        if (!(box.z > box.x) || !(box.w > box.y)) continue;
        for (uint32_t k = 0; k < n;) {
            if (!boxes_meet(place[k], box)) { k++; continue; }
            box = box_join(place[k], box);
            place[k] = place[--n];
            k = 0u;
        }
        if (n == GLASS_PLACES) {
            n--;
            box = box_join(place[n], box);
        }
        place[n++] = box;
    }
    return n;
}

// The pieces that want to know what they lie over, as the quads have it: which slot, and what the app holds for true.
typedef struct {
    uint32_t    n;
    simd_float4 box[MAX_GLASS];   // By number, for the shader.
    uint32_t    slot[MAX_GLASS];
    uint32_t    known[MAX_GLASS]; // 0 not yet, 1 bright, 2 dark
    bool        dark[MAX_GLASS];  // The look it keeps in the dead band. Nothing known, that is the window's.
    uint32_t    group[MAX_GLASS]; // Pieces that flow together turn together. 0 is on its own.
} GlassWatches;

static void glass_watches(const QuadInst *quads, const uint32_t *ix, uint32_t from, uint32_t to, GlassWatches *w) {
    w->n = 0u;
    for (uint32_t i = from; i < to; i++) {
        const QuadInst *q = &quads[ix[i]];
        uint32_t slot = q->kind == QUAD_LIQUID ? (uint32_t)(float)q->shadow[1] >> 5u : 0u;
        if (!slot || slot >= GLASS_SEEN) continue;
        w->box[w->n] = quad_box(q);
        w->slot[w->n] = slot;
        w->known[w->n] = (uint32_t)(float)q->shadow[0] >> 8u;
        w->dark[w->n] = w->known[w->n] ? w->known[w->n] == 2u : (uint32_t)(float)q->shadow[1] & 1u;
        w->group[w->n] = (uint32_t)(float)q->shadow[0] & 255u;
        w->n++;
    }
}

// How bright, from 0 to 1, a place has to be for its glass to turn to the light look, and how dark to turn back.
// Between them the glass stays as it is, so it doesn't flicker while a page scrolls under it.
#define GLASS_BRIGHT 0.5f
#define GLASS_DIM    0.4f

// Reads what the GPU measured once the frame is done. Nobody waits for it: the answer changes a later frame.
static void glass_tell(UiMetal *m, const GlassPass *p, const GlassWatches *w) {
    void (*turned)(uint64_t, uint32_t, bool) = m->glass_turned;
    if (!turned) return;
    uint64_t host = m->glass_host;
    id<MTLBuffer> seen = m->glass_seen[p->f->ri];
    GlassWatches all = *w;
    [p->cb addCompletedHandler:^(id<MTLCommandBuffer> done) {
        if (done.status != MTLCommandBufferStatusCompleted) return;
        const float *bright = seen.contents;
        for (uint32_t i = 0; i < all.n; i++) {
            float b = 0.0f, n = 0.0f;
            uint32_t first = i;
            for (uint32_t k = 0; k < all.n; k++) {
                if (k != i && (!all.group[i] || all.group[k] != all.group[i])) continue;
                first = MIN(first, k);
                b += bright[all.slot[k]];
                n += 1.0f;
            }
            b /= n;
            bool dark = b < (all.dark[first] ? GLASS_BRIGHT : GLASS_DIM);
            if (all.known[i] != (dark ? 2u : 1u)) turned(host, all.slot[i], dark);
        }
    }];
}

// Every level is drawn whole, so that none has a texel that was never set.
static bool glass_blur(UiMetal *m, const GlassPass *p, const GlassCut *cut, const GlassWatches *w) {
    float scale = p->f->uniforms.scale;
    NSUInteger levels = cut->tex.mipmapLevelCount;
    __strong id<MTLBuffer> *seen = &m->glass_seen[p->f->ri];
    if (w->n && !*seen) *seen = [m->device newBufferWithLength:GLASS_SEEN * sizeof(float) options:MTLResourceStorageModeShared];
    for (NSUInteger i = 0; i < levels; i++) {
        MTLRenderPassDescriptor *bp = [MTLRenderPassDescriptor renderPassDescriptor];
        bp.colorAttachments[0].texture = cut->level[i];
        bp.colorAttachments[0].loadAction = MTLLoadActionDontCare;
        bp.colorAttachments[0].storeAction = MTLStoreActionStore;
        id<MTLRenderCommandEncoder> be = [p->cb renderCommandEncoderWithDescriptor:bp];
        if (!be) return false;
        [be setRenderPipelineState:p->psos->state[i ? PIPE_BLUR : PIPE_BLUR_FIRST]];
        [be setFragmentTexture:i ? cut->level[i - 1u] : p->target atIndex:0];
        float half_pt[2] = { 0.5f * scale / (float)p->target.width, 0.5f * scale / (float)p->target.height };
        if (i == 0u) [be setFragmentBytes:half_pt length:sizeof(half_pt) atIndex:0];
        [be drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3]; ui_probe_draw();
        // One pixel in the pass of the last level looks at the ones before it.
        if (w->n && *seen && i > 0u && i + 1u == levels) {
            float size[2] = { (float)m->width_pt, (float)m->height_pt };
            [be setRenderPipelineState:p->psos->state[PIPE_LOOK]];
            [be setScissorRect:(MTLScissorRect){ 0u, 0u, 1u, 1u }];
            [be setFragmentTexture:cut->level[MIN(i - 1u, 2u)] atIndex:0];
            [be setFragmentBytes:w->box length:w->n * sizeof(w->box[0]) atIndex:0];
            [be setFragmentBytes:w->slot length:w->n * sizeof(w->slot[0]) atIndex:1];
            [be setFragmentBytes:&w->n length:sizeof(w->n) atIndex:2];
            [be setFragmentBytes:size length:sizeof(size) atIndex:3];
            [be setFragmentBuffer:*seen offset:0 atIndex:4];
            [be drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3]; ui_probe_draw();
        }
        [be endEncoding];
    }
    return true;
}

// Makes the blur for the glass in [from, to). Closes and reopens the pass only when something changed.
static id<MTLRenderCommandEncoder> glass_look(UiMetal *m, id<MTLRenderCommandEncoder> enc, const GlassPass *p, GlassCut *cut,
    uint32_t from, uint32_t to, GlassUnder under) {
    simd_float4 place[GLASS_PLACES];
    uint64_t key[GLASS_PLACES];
    uint32_t n = glass_places(m, p, from, to, place);
    if (n == 0u || p->target.framebufferOnly || !glass_texture(m, cut)) return enc;
    bool same = true;
    for (uint32_t i = 0; i < n; i++) {
        key[i] = glass_key(m, p, under, place[i]);
        bool kept = false;
        for (uint32_t k = 0; k < cut->places && key[i]; k++) {
            kept |= cut->key[k] == key[i] && simd_equal(cut->place[k], place[i]);
        }
        same &= kept;
    }
    GlassWatches w;
    glass_watches(m->slots[p->f->ri].quads.items, p->f->glass_ix, from, to, &w);
    GlassSum sum = { 1u };
    glass_add(&sum, w.slot, w.n * sizeof(w.slot[0]));
    glass_add(&sum, w.known, w.n * sizeof(w.known[0]));
    glass_add(&sum, w.box, w.n * sizeof(w.box[0]));
    if (same && cut->watched == sum.hash) return enc;
    cut->watched = sum.hash;
    memcpy(cut->place, place, n * sizeof(place[0]));
    memcpy(cut->key, key, n * sizeof(key[0]));
    cut->places = n;
#ifdef UI_METAL_TEST
    m->test_glass_blurs++;
#endif
    [enc endEncoding];
    if (!glass_blur(m, p, cut, &w)) return nil;
    if (w.n && m->glass_seen[p->f->ri] && cut->tex.mipmapLevelCount > 1u) glass_tell(m, p, &w);
    MTLRenderPassDescriptor *op = [MTLRenderPassDescriptor renderPassDescriptor];
    op.colorAttachments[0].texture = p->target;
    op.colorAttachments[0].loadAction = MTLLoadActionLoad;
    op.colorAttachments[0].storeAction = MTLStoreActionStore;
    enc = [p->cb renderCommandEncoderWithDescriptor:op];
    if (enc) bind_target_px(enc, p->target);
    return enc;
}

// The pieces that flow together with the one at `at`, itself first. The others are marked as drawn.
static uint32_t glass_group(const QuadInst *quads, const uint32_t *ix, uint32_t at, uint32_t to, uint64_t *drawn, uint32_t out[16]) {
    uint32_t n = 0u, group = (uint32_t)(float)quads[ix[at]].shadow[0] & 255u;
    out[n++] = ix[at];
    for (uint32_t i = at + 1u; group && i < to && n < 16u; i++) {
        const QuadInst *q = &quads[ix[i]];
        if (q->kind != QUAD_LIQUID || ((uint32_t)(float)q->shadow[0] & 255u) != group || (*drawn & (1uLL << i))) continue;
        *drawn |= 1uLL << i;
        out[n++] = ix[i];
    }
    return n;
}

// Draws the glass among the quads [q_from, q_to), which one band has. `under` is what lies under it.
static id<MTLRenderCommandEncoder> glass_draw(UiMetal *m, id<MTLRenderCommandEncoder> enc, const GlassPass *p,
    uint32_t q_from, uint32_t q_to, GlassUnder under) {
    const UiLastFrame *f = p->f;
    uint32_t from = 0u, cut_ix = 0u, band = UINT32_MAX;
    const QuadInst *quads = m->slots[f->ri].quads.items;
    // Bands before this one each took a cut. The base layer and the overlay number theirs apart.
    for (; from < f->glass_n && f->glass_ix[from] < q_from; from++) {
        uint32_t at = ui_draw_band(quads[f->glass_ix[from]].flags) | (f->glass_ix[from] >= f->ov_q_start ? 256u : 0u);
        if (at != band) cut_ix++;
        band = at;
    }
    uint32_t to = from;
    while (to < f->glass_n && f->glass_ix[to] < q_to) to++;
    if (from == to) return enc;
    GlassCut *cut = &m->glass[MIN(cut_ix, GLASS_CUTS - 1u)];
    enc = glass_look(m, enc, p, cut, from, to, under);
    if (!enc) return nil;
    const InstanceSlot *slot = &m->slots[f->ri];
    [enc setVertexBytes:&f->uniforms length:sizeof(f->uniforms) atIndex:1];
    [enc setFragmentBuffer:slot->quads.buffer offset:0 atIndex:0];
    [enc setFragmentBytes:&f->uniforms length:sizeof(f->uniforms) atIndex:1];
    [enc setFragmentBuffer:slot->clips.buffer offset:0 atIndex:2];
    [enc setFragmentTexture:cut->tex atIndex:0];
    uint64_t drawn = 0u;
    for (uint32_t i = from; i < to; i++) {
        if (drawn & (1uLL << i)) continue;
        const QuadInst *q = &quads[f->glass_ix[i]];
        bool glass = q->kind == QUAD_LIQUID;
        uint32_t ix[16] = { f->glass_ix[i] }, n = 1u;
        if (glass) n = glass_group(quads, f->glass_ix, i, to, &drawn, ix);
        simd_float4 box = quad_box(q);
        float lift = (float)q->border[2];
        for (uint32_t k = 1; k < n; k++) {
            box = box_join(box, quad_box(&quads[ix[k]]));
            lift = fmaxf(lift, (float)quads[ix[k]].border[2]);
        }
        // Room for the shadow.
        if (glass) box = box_grow(box, 2.0f + 38.0f * lift);
        simd_float4 rect = { box.x, box.y, box.z - box.x, box.w - box.y };
        [enc setRenderPipelineState:p->psos->state[glass ? PIPE_GLASS : PIPE_EDGE]];
        [enc setVertexBytes:&rect length:sizeof(rect) atIndex:0];
        [enc setFragmentBytes:ix length:sizeof(ix) atIndex:3];
        [enc setFragmentBytes:&n length:sizeof(n) atIndex:5];
        [enc drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4]; ui_probe_draw();
    }
    return enc;
}

#ifdef UI_METAL_TEST
uint32_t ui_metal_test_glass_blurs(const UiMetal *m) { return m ? m->test_glass_blurs : 0u; }
#endif
