// Glass and blurs: quads that show what was drawn before them. Included by metal_mac.m.
//
// The encoder puts them first in their draw band, so a frame stops at most once in a band (glass_draw).
// There it closes the pass, blurs the places that glass can see and goes on. A place that looks as it did
// in the last frame keeps its blur, and when all do, the pass isn't closed at all.

#define QUAD_LIQUID 6u

// How far the shadow of raised glass goes.
#define GLASS_SHADOW 32.0f

// How much of each kind the frame has drawn so far. The base layer comes first in every array.
typedef struct { uint32_t quads, tris, images, strokes, icons, glyphs; } GlassUnder;

typedef struct {
    id<MTLCommandBuffer>    cb;
    id<MTLTexture>          target;
    const UiLastFrame      *f;
    const UiMetalPipelines *psos;
} GlassPass;

// The blurs of a cut. The wide one starts from the close one, and has a quarter of its texels.
enum { GLASS_CLOSE, GLASS_WIDE };
static const float GLASS_TEXEL[GLASS_BLURS] = { 2.0f, 4.0f };

static bool is_glass_quad(const QuadInst *q) {
    if (!(q->rect[2] > 0.0f) || !(q->rect[3] > 0.0f) || !((float)q->border[3] > 0.004f)) return false;
    return q->kind == QUAD_LIQUID || (q->flags & QUAD_FROST) != 0u;
}

static inline bool is_solid_glass(const QuadInst *q) { return q->kind == QUAD_LIQUID && ((uint32_t)(float)q->shadow[1] & 2u); }

// Clear glass shows only the close blur.
static inline uint32_t glass_level(const QuadInst *q) {
    return q->kind == QUAD_LIQUID && (float)q->border[0] >= 0.5f ? GLASS_CLOSE : GLASS_WIDE;
}

// How far around itself it looks.
static inline float glass_sight(const QuadInst *q) {
    if (is_solid_glass(q)) return 0.0f;
    return glass_level(q) == GLASS_CLOSE ? 12.0f : 60.0f;
}

// For glass that a frame has no room for.
static void glass_flatten(QuadInst *q) {
    q->flags &= ~QUAD_FROST;
    if (q->kind != QUAD_LIQUID) return;
    q->kind = 0u;
    q->fill = q->second_ink;
    q->border = q->shadow = (blood_f16x4){ 0 };
}

static void glass_forget(UiMetal *m) {
    for (uint32_t i = 0; i < GLASS_CUTS; i++) m->glass[i].places = 0u;
}

// A command buffer keeps what it still reads.
static void glass_release(UiMetal *m) {
    for (uint32_t i = 0; i < GLASS_CUTS; i++) m->glass[i] = (GlassCut){ 0 };
    for (uint32_t i = 0; i < GLASS_BLURS; i++) m->glass_work[i] = nil;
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

// What the clip in `ix` cuts, not where it lies: its number changes with what comes before it.
static void glass_add_clip(GlassSum *s, const ClipRect *clips, uint32_t count, uint32_t ix) {
    if (ix < count) glass_add(s, &clips[ix], sizeof(clips[ix]));
    else glass_add(s, &ix, sizeof(ix));
}

static void glass_add_glyphs(GlassSum *s, const GlyphInst *g, uint32_t n, const ClipRect *clips, uint32_t clip_n) {
    for (uint32_t i = 0; i < n; i++) {
        GlyphInst one = g[i];
        one.clip_ix = 0u;
        glass_add(s, &one, sizeof(one));
        glass_add_clip(s, clips, clip_n, g[i].clip_ix);
    }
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
    const ClipRect *clips) {
    simd_float4 px = place * scale;
    for (uint32_t i = 0; i < n; i++) {
        simd_float4 box = { g[i].pos[0], g[i].pos[1], g[i].pos[0] + (float)g[i].size[0] + 1.0f, g[i].pos[1] + (float)g[i].size[1] + 1.0f };
        if (!boxes_meet(box, px)) continue;
        glass_add_glyphs(s, &g[i], 1u, clips, MAX_CLIPS);
        if (tex) glass_add(s, &tex[i], sizeof(tex[i]));
    }
}

// A number for all that is drawn at `place`, or 0 when something there can change by itself.
static uint64_t glass_key(UiMetal *m, const GlassPass *p, GlassUnder n, simd_float4 place, uint32_t levels) {
    if (m->materials.any || m->icon_atlas_prev || m->atlas_needs_clear || m->color_atlas_needs_clear) return 0u;
    const InstanceSlot *slot = &m->slots[p->f->ri];
    const ClipRect *clips = slot->clips.items;
    GlassSum s = { 1u };
    glass_add(&s, &m->shader_reload_gen, sizeof(m->shader_reload_gen));
    glass_add(&s, &p->f->uniforms, offsetof(FrameUniforms, frame_ix));
    glass_add(&s, &levels, sizeof(levels));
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
            glass_add_clip(&s, clips, MAX_CLIPS, q.flags >> 16u);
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
        glass_add_clip(&s, clips, MAX_CLIPS, t.meta[0]);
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
        glass_add_clip(&s, clips, MAX_CLIPS, t.meta[0]);
        t.meta[0] = 0u;
        glass_add(&s, &t, sizeof(t));
    }
    float scale = p->f->uniforms.scale;
    glass_add_marks(&s, slot->icons.items, NULL, n.icons, place, scale, clips);
    if (n.glyphs) glass_add_marks(&s, slot->glyphs.items, glyph_textures(&slot->glyphs), n.glyphs, place, scale, clips);
    return s.hash ? s.hash : 1u;
}

static bool glass_texture(UiMetal *m, __strong id<MTLTexture> *tex, uint32_t level, bool *made) {
    NSUInteger w = MAX((NSUInteger)((float)m->width_pt / GLASS_TEXEL[level]), 1u);
    NSUInteger h = MAX((NSUInteger)((float)m->height_pt / GLASS_TEXEL[level]), 1u);
    if (*tex && (*tex).width == w && (*tex).height == h) return true;
    MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:UI_TARGET_FORMAT width:w height:h mipmapped:NO];
    td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
    td.storageMode = MTLStorageModePrivate;
    *tex = [m->device newTextureWithDescriptor:td];
    *made = true;
    return *tex != nil;
}

// The places that the glass in [from, to) of the list can see, apart from each other.
static uint32_t glass_places(const UiMetal *m, const GlassPass *p, uint32_t from, uint32_t to,
    simd_float4 place[GLASS_PLACES], uint32_t levels[GLASS_PLACES]) {
    const QuadInst *quads = m->slots[p->f->ri].quads.items;
    simd_float4 window = { 0.0f, 0.0f, (float)m->width_pt, (float)m->height_pt };
    uint32_t n = 0u;
    for (uint32_t i = from; i < to; i++) {
        const QuadInst *q = &quads[p->f->glass_ix[i]];
        if (is_solid_glass(q)) continue;
        simd_float4 box = box_grow(quad_box(q), glass_sight(q));
        box = (simd_float4){ fmaxf(box.x, 0.0f), fmaxf(box.y, 0.0f), fminf(box.z, window.z), fminf(box.w, window.w) };
        if (!(box.z > box.x) || !(box.w > box.y)) continue;
        uint32_t level = glass_level(q);
        for (uint32_t k = 0; k < n;) {
            if (!boxes_meet(place[k], box)) { k++; continue; }
            box = box_join(place[k], box);
            level = MAX(level, levels[k]);
            n--;
            place[k] = place[n];
            levels[k] = levels[n];
            k = 0u;
        }
        if (n == GLASS_PLACES) {
            n--;
            box = box_join(place[n], box);
            level = MAX(level, levels[n]);
        }
        place[n] = box;
        levels[n++] = level;
    }
    return n;
}

// Each round blurs across and then down. The spacings are in texels of the blur that it makes.
static bool glass_blur(UiMetal *m, const GlassPass *p, GlassCut *cut, const simd_float4 *place, const uint32_t *levels, uint32_t n) {
    static const struct { float step; int from, to; } rounds[] = {
        { 0.42f, -1, GLASS_CLOSE }, { 0.46f, GLASS_CLOSE, GLASS_CLOSE },
        { 1.5f, GLASS_CLOSE, GLASS_WIDE }, { 3.2f, GLASS_WIDE, GLASS_WIDE },
    };
    uint32_t most = 0u;
    for (uint32_t i = 0; i < n; i++) most = MAX(most, levels[i]);
    for (size_t r = 0; r < sizeof(rounds) / sizeof(rounds[0]) && (uint32_t)rounds[r].to <= most; r++) {
        id<MTLTexture> work = m->glass_work[rounds[r].to];
        NSUInteger w = work.width, h = work.height;
        float texel = GLASS_TEXEL[rounds[r].to];
        for (int down = 0; down < 2; down++) {
            MTLRenderPassDescriptor *bp = [MTLRenderPassDescriptor renderPassDescriptor];
            bp.colorAttachments[0].texture = down ? cut->tex[rounds[r].to] : work;
            bp.colorAttachments[0].loadAction = down ? MTLLoadActionLoad : MTLLoadActionDontCare;
            bp.colorAttachments[0].storeAction = MTLStoreActionStore;
            id<MTLRenderCommandEncoder> be = [p->cb renderCommandEncoderWithDescriptor:bp];
            if (!be) return false;
            float step[2] = { down ? 0.0f : rounds[r].step / (float)w, down ? rounds[r].step / (float)h : 0.0f };
            [be setRenderPipelineState:p->psos->state[PIPE_BLUR]];
            [be setFragmentTexture:down ? work : rounds[r].from < 0 ? p->target : cut->tex[rounds[r].from] atIndex:0];
            [be setFragmentBytes:step length:sizeof(step) atIndex:0];
            for (uint32_t i = 0; i < n; i++) {
                if ((uint32_t)rounds[r].to > levels[i]) continue;
                NSUInteger x0 = MIN((NSUInteger)(place[i].x / texel), w - 1u), y0 = MIN((NSUInteger)(place[i].y / texel), h - 1u);
                NSUInteger x1 = MIN((NSUInteger)ceilf(place[i].z / texel), w), y1 = MIN((NSUInteger)ceilf(place[i].w / texel), h);
                if (x1 <= x0 || y1 <= y0) continue;
                [be setScissorRect:(MTLScissorRect){ x0, y0, x1 - x0, y1 - y0 }];
                [be drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3]; ui_probe_draw();
            }
            [be endEncoding];
        }
    }
    return true;
}

// Makes the blurs for the glass in [from, to). Closes and reopens the pass only when something changed.
static id<MTLRenderCommandEncoder> glass_look(UiMetal *m, id<MTLRenderCommandEncoder> enc, const GlassPass *p, GlassCut *cut,
    uint32_t from, uint32_t to, GlassUnder under) {
    simd_float4 place[GLASS_PLACES], stale[GLASS_PLACES];
    uint32_t levels[GLASS_PLACES], stale_levels[GLASS_PLACES], stale_n = 0u, most = 0u;
    uint64_t key[GLASS_PLACES];
    uint32_t n = glass_places(m, p, from, to, place, levels);
    if (n == 0u || p->target.framebufferOnly) return enc;
    for (uint32_t i = 0; i < n; i++) most = MAX(most, levels[i]);
    bool made = false;
    for (uint32_t i = 0; i <= most; i++) if (!glass_texture(m, &m->glass_work[i], i, &made)) return enc;
    made = false;
    for (uint32_t i = 0; i <= most; i++) if (!glass_texture(m, &cut->tex[i], i, &made)) return enc;
    if (made) cut->places = 0u;
    for (uint32_t i = 0; i < n; i++) {
        key[i] = glass_key(m, p, under, place[i], levels[i]);
        bool same = false;
        for (uint32_t k = 0; k < cut->places && key[i]; k++) {
            same |= cut->key[k] == key[i] && simd_equal(cut->place[k], place[i]);
        }
        if (same) continue;
        stale[stale_n] = place[i];
        stale_levels[stale_n++] = levels[i];
    }
    memcpy(cut->place, place, n * sizeof(place[0]));
    memcpy(cut->key, key, n * sizeof(key[0]));
    cut->places = n;
    if (stale_n == 0u) return enc;
#ifdef UI_METAL_TEST
    m->test_glass_blurs += stale_n;
#endif
    [enc endEncoding];
    if (!glass_blur(m, p, cut, stale, stale_levels, stale_n)) return nil;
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
    uint32_t n = 0u, group = (uint32_t)(float)quads[ix[at]].shadow[0];
    out[n++] = ix[at];
    for (uint32_t i = at + 1u; group && i < to && n < 16u; i++) {
        const QuadInst *q = &quads[ix[i]];
        if (q->kind != QUAD_LIQUID || (uint32_t)(float)q->shadow[0] != group || (*drawn & (1uLL << i))) continue;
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
    for (uint32_t i = 0; i < GLASS_BLURS; i++) [enc setFragmentTexture:cut->tex[i] atIndex:i];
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
        if (glass) box = box_grow(box, 9.0f + 21.0f * lift);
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
