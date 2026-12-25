// The layer over the native panes is drawn only when it looks different. Included by metal_mac.m.
//
// It holds a toolbar and a composer that mostly stay as they are while the transcript moves under them.
// A frame that leaves it alone takes no surface, which is as large as the window, and draws one layer less.

// How many frames in a row leave the layer alone before its spare surfaces go.
enum { OVERLAY_SPARE_FRAMES = 30 };

typedef struct { uint64_t hash; } OverlaySum;

static void overlay_add(OverlaySum *s, const void *bytes, size_t len) {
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

// What the clip in `ix` cuts, not where it lies: the clips of the layer below come first in the table
// and their number changes as it scrolls.
static void overlay_add_clip(OverlaySum *s, const ClipRect *clips, uint32_t count, uint32_t ix) {
    if (ix < count) overlay_add(s, &clips[ix], sizeof(clips[ix]));
    else overlay_add(s, &ix, sizeof(ix));
}

static void overlay_add_glyphs(OverlaySum *s, const GlyphInst *g, uint32_t n, const ClipRect *clips, uint32_t clip_n) {
    for (uint32_t i = 0; i < n; i++) {
        GlyphInst one = g[i];
        one.clip_ix = 0u;
        overlay_add(s, &one, sizeof(one));
        overlay_add_clip(s, clips, clip_n, g[i].clip_ix);
    }
}

// A number for all that the overlay of `f` shows, or 0 when something in it can change by itself.
static uint64_t overlay_key(UiMetal *m, const UiLastFrame *f, uint32_t clip_n) {
    if (f->ov_i_count || m->materials.any || m->icon_atlas_prev) return 0u;
    if (m->atlas_needs_clear || m->color_atlas_needs_clear) return 0u;
    const InstanceSlot *slot = &m->slots[f->ri];
    const ClipRect *clips = slot->clips.items;
    OverlaySum s = { 1u };
    overlay_add(&s, &m->shader_reload_gen, sizeof(m->shader_reload_gen));
    overlay_add(&s, &f->uniforms, offsetof(FrameUniforms, frame_ix));
    const uint32_t counts[] = {
        f->ov_q_count, f->ov_t_count, f->ov_s_count, f->ov_ic_count, f->ov_g_count, f->ov_max_band,
    };
    overlay_add(&s, counts, sizeof(counts));
    for (uint32_t i = 0; i < f->ov_q_count; i++) {
        QuadInst q = ((const QuadInst *)slot->quads.items)[f->ov_q_start + i];
        if (q.flags & UI_FLAG_CLIP_INDEX) {
            overlay_add_clip(&s, clips, clip_n, q.flags >> 16u);
            q.flags &= 0xFFFFu;
        }
        overlay_add(&s, &q, sizeof(q));
    }
    for (uint32_t i = 0; i < f->ov_t_count; i++) {
        TriInst t = ((const TriInst *)slot->tris.items)[f->base_t_count + i];
        overlay_add_clip(&s, clips, clip_n, t.meta[0]);
        t.meta[0] = 0u;
        overlay_add(&s, &t, sizeof(t));
    }
    for (uint32_t i = 0; i < f->ov_s_count; i++) {
        StrokeInst t = ((const StrokeInst *)slot->strokes.items)[f->ov_s_start + i];
        overlay_add_clip(&s, clips, clip_n, t.meta[0]);
        t.meta[0] = 0u;
        overlay_add(&s, &t, sizeof(t));
    }
    overlay_add_glyphs(&s, (const GlyphInst *)slot->icons.items + f->ov_ic_start, f->ov_ic_count, clips, clip_n);
    overlay_add_glyphs(&s, (const GlyphInst *)slot->glyphs.items + f->ov_g_start, f->ov_g_count, clips, clip_n);
    overlay_add(&s, glyph_textures(&slot->glyphs) + f->ov_g_start, f->ov_g_count * sizeof(uint16_t));
    if (f->ov_max_band) {
        overlay_add(&s, slot->ov_bands.icons.count, sizeof(slot->ov_bands.icons.count));
        overlay_add(&s, slot->ov_bands.glyphs.count, sizeof(slot->ov_bands.glyphs.count));
    }
    return s.hash ? s.hash : 1u;
}

// Whether the layer already shows `key`, so that this frame can leave it alone.
static bool overlay_stays(UiMetal *m, uint64_t key) {
    const UiLayerRing *r = &m->overlay_ring;
    bool shows = r->layer.superlayer == m->overlay_layer && (r->layer.contents || r->bands);
    if (!key || key != m->overlay_shown || !shows) {
        m->overlay_same = 0u;
        return false;
    }
    if (++m->overlay_same == OVERLAY_SPARE_FRAMES) layer_ring_trim(&m->overlay_ring, false);
    return true;
}
