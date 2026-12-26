// Glass blurs what is under it only when that changed.
#include "harness.h"

uint32_t ui_metal_test_glass_blurs(const UiMetal *m);

enum { W = 400u, H = 100u, LIQUID = 6u, FROST = 16u, BAND = 1u << 8, MANY = 66u };

static QuadInst rect(float x, float y, float w, float h, float r, float g, float b) {
    QuadInst q = { .rect = { x, y, w, h } };
    q.fill = (blood_f16x4){ (_Float16)r, (_Float16)g, (_Float16)b, 1 };
    return q;
}

static QuadInst glass(float x, float y, float w, float h, uint32_t band) {
    QuadInst q = rect(x, y, w, h, 0, 0, 0);
    q.kind = LIQUID;
    q.flags = band * BAND;
    q.fill = (blood_f16x4){ 0, 0, 0, 0 };
    q.second_ink = (blood_f16x4){ 0, 0, 1, 1 };
    q.radii = (blood_f16x4){ 12, 12, 12, 12 };
    q.border = (blood_f16x4){ 1, 0, 0, 1 };
    q.shadow = (blood_f16x4){ 0, 0, 1, 1 };
    return q;
}

static uint32_t show(UiMetal *m, const QuadInst *quads, uint32_t n) {
    uint64_t drawn = ui_metal_render_frame(m, quads, n, NULL, 0u, NULL, 0u, NULL, 0u, NULL, 0u, NULL, 0u, NULL, 0u,
                                           NULL, 0u, 0u);
    CHECK(drawn != 0u);
    return ui_metal_test_glass_blurs(m);
}

// A black page with a dark red mark under the glass, and one far from it at `far`.
static uint32_t draw(UiMetal *m, float red, float far) {
    QuadInst quads[4] = { rect(0, 0, W, H, 0, 0, 0), rect(40, 40, 20, 20, red, 0, 0), rect(far, 40, 10, 10, 0, 1, 0) };
    quads[3] = glass(20, 20, 60, 60, 1u);
    return show(m, quads, 4u);
}

// The same with a blurred bar on the way to the far mark. The bar shows some of it, and the glass some of the bar.
static uint32_t draw_over_bar(UiMetal *m, float far) {
    QuadInst quads[4] = { rect(0, 0, W, H, 0, 0, 0), rect(far, 40, 10, 10, 0, 1, 0), rect(70, 20, 60, 60, 0, 0, 0) };
    quads[2].flags = BAND | FROST;
    quads[2].fill = (blood_f16x4){ 0, 0, 0, (_Float16)0.5f };
    quads[2].border = (blood_f16x4){ 0, 0, 0, 1 };
    quads[3] = glass(20, 20, 60, 60, 2u);
    return show(m, quads, 4u);
}

static const uint8_t *pixel(UiMetal *m, uint32_t x, uint32_t y) {
    static uint8_t px[W * H * 4u];
    CHECK(ui_metal_read_pixels(m, px, sizeof(px)) == sizeof(px));
    return px + (y * W + x) * 4u;
}

int main(void) {
    @autoreleasepool {
        UiMetal *m = ui_metal_create(NULL, W, H, 1.0f, true);
        CHECK(m != NULL);
        CHECK(draw(m, 0.3f, 300.0f) == 1u);
        CHECK(draw(m, 0.3f, 300.0f) == 1u, "the same frame blurred again");
        CHECK(draw(m, 0.3f, 320.0f) == 1u, "something far away counted");
        CHECK(pixel(m, 5, 5)[1] == 0u);
        uint8_t before = pixel(m, 50, 50)[2];
        CHECK(before > pixel(m, 50, 50)[1], "the mark doesn't show through");
        CHECK(pixel(m, 25, 50)[1] > 60u, "the glass has no color of its own");
        CHECK(draw(m, 1.0f, 320.0f) == 2u);
        CHECK(pixel(m, 50, 50)[2] > before);
        uint32_t blurs = draw_over_bar(m, 150.0f);
        CHECK(draw_over_bar(m, 150.0f) == blurs);
        CHECK(draw_over_bar(m, 170.0f) == blurs + 2u, "the glass kept a blur of the old bar");
        // More glass than a frame has room for is plain.
        static QuadInst many[MANY];
        for (uint32_t i = 0; i < MANY; i++) many[i] = glass(0, 0, 10, 10, 1u);
        many[MANY - 1u] = glass(100, 20, 60, 60, 1u);
        show(m, many, MANY);
        CHECK(pixel(m, 130, 50)[0] == 255u && pixel(m, 130, 50)[2] == 0u);
        ui_metal_destroy(m);
        puts("ok");
    }
    return 0;
}
