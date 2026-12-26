// Symbols that a package brings along as outlines, for names macOS doesn't know. They go wherever an SF Symbol's
// name goes: icons, buttons and menus. They follow the size and weight that is asked for, and take one color.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// 100 units are one point size at the small scale. x starts at the left margin and y 0 is the baseline, with y going
// down. A number at some weight is `at + step * weight`, where 0 is Regular and 1 is Black.
typedef struct UiOutline UiOutline;
typedef struct UiOutlineFade UiOutlineFade;
struct UiOutline {
    const char *name;
    // x, y, width and height at Regular. The middle of the box goes to the middle of the icon.
    float view_box[4];
    float width_step;
    // Overlaps cut holes. Otherwise the direction of a path decides.
    bool even_odd;
    // M and L take one point, C takes three and Z none. A bar starts the next layer.
    const char *commands;
    // The x and y of every point. Without steps, the symbol is the same at every weight.
    const float *at, *step;
    // For an icon drawn on a grid, in one or more layers: how much each covers in percent, with
    // UI_OUTLINE_EVEN_ODD added where overlaps cut holes. Its units are those of the grid, it has no weights, and all
    // of its box is the image: as tall as 16/13 of the point size, on whole pixels. So a grid of 16 is sharp at the
    // 13 points of controls, and layers of separate symbols with the same box lie exactly over one another.
    const uint8_t *layers;
    // The color of each layer as 0xRRGGBB, for `ui.IconTint.Native`. With any other tint they are left out.
    const uint32_t *inks;
    // The layers that fade from color to color instead, up to one without stops.
    const UiOutlineFade *fades;
};
// From one point of the grid to the other. Beyond them the first and the last color go on.
struct UiOutlineFade {
    uint8_t layer, count;
    float from[2], to[2];
    struct { float at; uint32_t ink; } stops[8];
};
enum { UI_OUTLINE_EVEN_ODD = 0x80 };

// Adds symbols for all windows of the process. The table has to stay. Call it before the first window opens, such as
// from a constructor.
void ui_add_outlines(const UiOutline *outlines, size_t count);
