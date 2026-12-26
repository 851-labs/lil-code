// Glass blurs what is under it only when that changed.
#include "harness.h"
#include "ui_clips.h"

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
    q.second_ink = (blood_f16x4){ 0 };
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

// Light words on a dark page, cut at `wide` and drawn under the glass.
static uint32_t draw_words(UiMetal *m, float wide) {
    static const char words[] = "MMMMMM";
    QuadInst quads[2] = { rect(0, 0, W, H, 0, 0, 0), glass(20, 20, 60, 60, 1u) };
    ClipRect clip = { .rect = { 0, 0, wide, H } };
    TextRun run = { .rect = { 22, 40, 60, 20 }, .byte_len = sizeof(words) - 1u, .size_milli = 13u * 16u,
                    .align = UI_RUN_CLIP_INDEX | UI_RUN_ON_DARK, .rgba = { 255, 255, 255, 255 } };
    uint32_t first = 0u;
    memcpy(&run.clip, &first, sizeof(first));
    CHECK(ui_metal_render_frame(m, quads, 2u, NULL, 0u, NULL, 0u, &run, 1u, (const uint8_t *)words, sizeof(words) - 1u,
                                NULL, 0u, NULL, 0u, &clip, 1u, 0u) != 0u);
    return ui_metal_test_glass_blurs(m);
}

// What the last frame told about the glass in slot 5, and that in 6: 0 nothing, 1 bright, 2 dark.
static _Atomic uint32_t told, neighbor;
static void on_turned(uint64_t host, uint32_t slot, bool dark) {
    CHECK(host == 7u && (slot == 5u || slot == 6u));
    *(slot == 5u ? &told : &neighbor) = dark ? 2u : 1u;
}

// Watched glass over `gray`, by an app that holds `known` for true.
static uint32_t look(UiMetal *m, float gray, uint32_t known) {
    QuadInst quads[2] = { rect(0, 0, W, H, gray, gray, gray), glass(20, 20, 60, 60, 1u) };
    quads[1].shadow[0] = (_Float16)(known << 8u);
    quads[1].shadow[1] = 5u << 5u;
    told = 0u;
    show(m, quads, 2u);
    (void)pixel(m, 0, 0);
    // The handler of a finished frame can run a little after the frame can be read.
    for (int i = 0; i < 50 && !told; i++) usleep(1000);
    return told;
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
        // A word that is cut at another place looks different, although it lies where it did.
        blurs = draw_words(m, 50.0f);
        CHECK(draw_words(m, 50.0f) <= blurs + 1u);
        blurs = ui_metal_test_glass_blurs(m);
        CHECK(draw_words(m, 50.0f) == blurs, "words at rest blurred again");
        CHECK(draw_words(m, 35.0f) == blurs + 1u, "the glass kept a blur of the longer word");
        // An app hears once what its glass lies over, and again only when that has clearly changed.
        ui_metal_set_glass_cb(m, on_turned, 7u);
        CHECK(look(m, 0.05f, 0u) == 2u && look(m, 0.9f, 0u) == 1u);
        CHECK(look(m, 0.9f, 1u) == 0u && look(m, 0.05f, 2u) == 0u);
        CHECK(look(m, 0.9f, 2u) == 1u && look(m, 0.05f, 1u) == 2u);
        // The colors of quads are linear: this is 0.45 as sRGB has it.
        float half = 0.171f;
        CHECK(look(m, half, 1u) == 0u && look(m, half, 2u) == 0u, "it turns in the dead band");
        blurs = ui_metal_test_glass_blurs(m);
        CHECK(look(m, half, 2u) == 0u && ui_metal_test_glass_blurs(m) == blurs, "a frame at rest looked again");
        // A number that the buffer has no place for is no watched piece.
        QuadInst past[2] = { rect(0, 0, W, H, 1, 1, 1), glass(20, 20, 60, 60, 1u) };
        past[1].shadow[1] = (_Float16)(64u << 5u);
        show(m, past, 2u);
        (void)pixel(m, 0, 0);
        usleep(20000);
        // Pieces of one group turn together: one is over white here and the other over dark gray, and white wins.
        QuadInst both[4] = { rect(0, 0, W, H, 0.1f, 0.1f, 0.1f), rect(0, 0, 200, H, 1, 1, 1),
                             glass(20, 20, 60, 60, 1u), glass(300, 20, 60, 60, 1u) };
        for (int i = 2; i < 4; i++) both[i].shadow[0] = (_Float16)(3u | (2u << 8u));
        both[3].shadow[1] = 5u << 5u;
        both[2].shadow[1] = 6u << 5u;
        told = 0u;
        show(m, both, 4u);
        (void)pixel(m, 0, 0);
        for (int i = 0; i < 50 && !(told && neighbor); i++) usleep(1000);
        CHECK(told == 1u && neighbor == 1u, "a group of glass fell apart");
        // More glass than a frame has room for is plain.
        static QuadInst many[MANY];
        for (uint32_t i = 0; i < MANY; i++) many[i] = glass(0, 0, 10, 10, 1u);
        many[MANY - 1u] = glass(100, 20, 60, 60, 1u);
        show(m, many, MANY);
        CHECK(pixel(m, 130, 50)[0] > 225u && pixel(m, 130, 50)[2] > 225u);
        ui_metal_destroy(m);
        puts("ok");
    }
    return 0;
}
