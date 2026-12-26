// The layer over the native panes is drawn only when it looks different. Included by metal_mac.m.
//
// It holds a toolbar and a composer that mostly stay as they are while the transcript moves under them.
// A frame that leaves it alone takes no surface, which is as large as the window, and draws one layer less.

// How many frames in a row leave the layer alone before its spare surfaces go.
enum { OVERLAY_SPARE_FRAMES = 30 };

// A number for all that the overlay of `f` shows, or 0 when something in it can change by itself.
static uint64_t overlay_key(UiMetal *m, const UiLastFrame *f, uint32_t clip_n) {
    if (f->ov_i_count || m->materials.any || m->icon_atlas_prev) return 0u;
    if (m->atlas_needs_clear || m->color_atlas_needs_clear) return 0u;
    const InstanceSlot *slot = &m->slots[f->ri];
    const ClipRect *clips = slot->clips.items;
    GlassSum s = { 1u };
    glass_add(&s, &m->shader_reload_gen, sizeof(m->shader_reload_gen));
    glass_add(&s, &f->uniforms, offsetof(FrameUniforms, frame_ix));
    const uint32_t counts[] = {
        f->ov_q_count, f->ov_t_count, f->ov_s_count, f->ov_ic_count, f->ov_g_count, f->ov_max_band,
    };
    glass_add(&s, counts, sizeof(counts));
    for (uint32_t i = 0; i < f->ov_q_count; i++) {
        QuadInst q = ((const QuadInst *)slot->quads.items)[f->ov_q_start + i];
        if (q.flags & UI_FLAG_CLIP_INDEX) {
            glass_add_clip(&s, clips, clip_n, q.flags >> 16u);
            q.flags &= 0xFFFFu;
        }
        glass_add(&s, &q, sizeof(q));
    }
    for (uint32_t i = 0; i < f->ov_t_count; i++) {
        TriInst t = ((const TriInst *)slot->tris.items)[f->base_t_count + i];
        glass_add_clip(&s, clips, clip_n, t.meta[0]);
        t.meta[0] = 0u;
        glass_add(&s, &t, sizeof(t));
    }
    for (uint32_t i = 0; i < f->ov_s_count; i++) {
        StrokeInst t = ((const StrokeInst *)slot->strokes.items)[f->ov_s_start + i];
        glass_add_clip(&s, clips, clip_n, t.meta[0]);
        t.meta[0] = 0u;
        glass_add(&s, &t, sizeof(t));
    }
    glass_add_glyphs(&s, (const GlyphInst *)slot->icons.items + f->ov_ic_start, f->ov_ic_count, clips, clip_n);
    glass_add_glyphs(&s, (const GlyphInst *)slot->glyphs.items + f->ov_g_start, f->ov_g_count, clips, clip_n);
    glass_add(&s, glyph_textures(&slot->glyphs) + f->ov_g_start, f->ov_g_count * sizeof(uint16_t));
    if (f->ov_max_band) {
        glass_add(&s, slot->ov_bands.icons.count, sizeof(slot->ov_bands.icons.count));
        glass_add(&s, slot->ov_bands.glyphs.count, sizeof(slot->ov_bands.glyphs.count));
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
