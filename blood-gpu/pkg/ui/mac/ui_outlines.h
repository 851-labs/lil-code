// Symbols that a package brings along as outlines, for names macOS doesn't know. They go wherever an SF Symbol's
// name goes: icons, buttons and menus. They follow the size and weight that is asked for, and take one color.
#pragma once
#include <stdbool.h>
#include <stddef.h>

// 100 units are one point size at the small scale. x starts at the left margin and y 0 is the baseline, with y going
// down. A number at some weight is `at + step * weight`, where 0 is Regular and 1 is Black.
typedef struct UiOutline {
    const char *name;
    // x, y, width and height at Regular. The middle of the box goes to the middle of the icon.
    float view_box[4];
    float width_step;
    // Overlaps cut holes. Otherwise the direction of a path decides.
    bool even_odd;
    // M and L take one point, C takes three and Z none.
    const char *commands;
    // The x and y of every point. Without steps, the symbol is the same at every weight.
    const float *at, *step;
} UiOutline;

// Adds symbols for all windows of the process. The table has to stay. Call it before the first window opens, such as
// from a constructor.
void ui_add_outlines(const UiOutline *outlines, size_t count);
