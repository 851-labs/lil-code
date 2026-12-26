// Glass blurs what is under it only when that changed.
#include "harness.h"

uint32_t ui_metal_test_glass_blurs(const UiMetal *m);

enum { W = 200u, H = 100u, LIQUID = 6u, BAND = 1u << 8 };

static QuadInst rect(float x, float y, float w, float h, float r, float g, float b) {
    QuadInst q = { .rect = { x, y, w, h } };
    q.fill = (blood_f16x4){ (_Float16)r, (_Float16)g, (_Float16)b, 1 };
    return q;
}

// A black page with a dark red mark under the glass, and one far from it at `far`.
static uint32_t draw(UiMetal *m, float red, float far) {
    QuadInst quads[4] = { rect(0, 0, W, H, 0, 0, 0), rect(40, 40, 20, 20, red, 0, 0), rect(far, 40, 10, 10, 0, 1, 0) };
    QuadInst glass = rect(20, 20, 60, 60, 0, 0, 0);
    glass.kind = LIQUID;
    glass.flags = BAND;
    glass.fill = (blood_f16x4){ 0, 0, 0, 0 };
    glass.radii = (blood_f16x4){ 12, 12, 12, 12 };
    glass.border = (blood_f16x4){ 0, 0, 0, 1 };
    glass.shadow = (blood_f16x4){ 0, 0, 1, 1 };
    quads[3] = glass;
    uint64_t drawn = ui_metal_render_frame(m, quads, 4u, NULL, 0u, NULL, 0u, NULL, 0u, NULL, 0u, NULL, 0u, NULL, 0u,
                                           NULL, 0u, 0.0f, 0u);
    CHECK(drawn != 0u);
    return ui_metal_test_glass_blurs(m);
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
        CHECK(draw(m, 0.3f, 150.0f) == 1u);
        CHECK(draw(m, 0.3f, 150.0f) == 1u, "the same frame blurred again");
        CHECK(draw(m, 0.3f, 170.0f) == 1u, "something far away counted");
        CHECK(pixel(m, 5, 5)[1] == 0u);
        uint8_t before = pixel(m, 50, 50)[2];
        CHECK(before > pixel(m, 50, 50)[1], "the mark doesn't show through");
        CHECK(pixel(m, 25, 50)[1] > 60u, "the glass has no color of its own");
        CHECK(draw(m, 1.0f, 170.0f) == 2u);
        CHECK(pixel(m, 50, 50)[2] > before);
        ui_metal_destroy(m);
        puts("ok");
    }
    return 0;
}
