// Draws the symbols of ui_outlines.h from their outlines at the size and weight that is asked for, as AppKit draws a
// symbol set.
#include "ui_outlines.h"

enum { UI_OUTLINE_TABLES = 8 };
static struct { const UiOutline *outlines; size_t count; } g_outline_tables[UI_OUTLINE_TABLES];
static size_t g_outline_table_count;

void ui_add_outlines(const UiOutline *outlines, size_t count) {
    if (g_outline_table_count == UI_OUTLINE_TABLES) {
        fprintf(stderr, "ui: more than %d tables of outline symbols\n", UI_OUTLINE_TABLES);
        abort();
    }
    g_outline_tables[g_outline_table_count].outlines = outlines;
    g_outline_tables[g_outline_table_count++].count = count;
}

// Symbols come at the medium scale: larger, and a little lighter to make up for it. Measured from AppKit on macOS 27,
// in the order of the weights in `ui.IconSpec`: Regular, Medium, Semibold, Bold, Heavy, Black, Light, Thin, Ultralight.
#define OUTLINE_SCALE 1.276
static const double outline_weights[9] = { -0.1816, 0.0164, 0.1684, 0.3692, 0.6614, 0.9206, -0.478, -0.8682, -1.0679 };

static const UiOutline *outline_named(const uint8_t *name, size_t len) {
    for (size_t t = 0; t < g_outline_table_count; t++) {
        for (size_t i = 0; i < g_outline_tables[t].count; i++) {
            const UiOutline *k = &g_outline_tables[t].outlines[i];
            if (strlen(k->name) == len && memcmp(k->name, name, len) == 0) return k;
        }
    }
    return NULL;
}

/// How many pixels one unit is, with `px` pixels to a point size.
static double outline_unit(const UiOutline *k, double px) {
    return k->layers ? px * 16.0 / 13.0 / k->view_box[3] : px * OUTLINE_SCALE / 100.0;
}

/// Where the reading of an outline is, one layer after the other.
typedef struct { const char *command; const float *at, *step; } OutlineCursor;

/// The next layer with the middle of the outline at (0, 0) and y going up, `s` pixels to a unit.
static CGPathRef outline_path(const UiOutline *k, OutlineCursor *from, double weight, double s) {
    CGMutablePathRef path = CGPathCreateMutable();
    const double middle_x = k->view_box[0] + (k->view_box[2] + k->width_step * weight) / 2.0;
    const double middle_y = k->view_box[1] + k->view_box[3] / 2.0;
    const float *a = from->at, *d = from->step;
    const char *c = from->command;
    for (; *c && *c != '|'; c++) {
        CGPoint p[3];
        int n = *c == 'C' ? 3 : *c == 'Z' ? 0 : 1;
        for (int i = 0; i < n; i++, a += 2) {
            double x = a[0], y = a[1];
            if (d) { x += d[0] * weight; y += d[1] * weight; d += 2; }
            p[i] = CGPointMake((x - middle_x) * s, (middle_y - y) * s);
        }
        if (*c == 'M') CGPathMoveToPoint(path, NULL, p[0].x, p[0].y);
        else if (*c == 'L') CGPathAddLineToPoint(path, NULL, p[0].x, p[0].y);
        else if (*c == 'C') CGPathAddCurveToPoint(path, NULL, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y);
        else CGPathCloseSubpath(path);
    }
    *from = (OutlineCursor){ *c ? c + 1 : c, a, d };
    return path;
}

static void draw_layers(CGContextRef ctx, const UiOutline *k, double px, double real_w, double real_h) {
    double s = outline_unit(k, px);
    s *= fmin(1.0, fmin(real_w / (k->view_box[2] * s), real_h / (k->view_box[3] * s)));
    // The box starts on a whole pixel, so what is sharp in the grid stays sharp.
    double left = round((real_w - k->view_box[2] * s) / 2.0), low = round((real_h - k->view_box[3] * s) / 2.0);
    CGContextTranslateCTM(ctx, left + k->view_box[2] * s / 2.0, low + k->view_box[3] * s / 2.0);
    OutlineCursor from = { k->commands, k->at, NULL };
    for (const uint8_t *layer = k->layers; *from.command; layer++) {
        CGPathRef path = outline_path(k, &from, 0.0, s);
        CGContextAddPath(ctx, path);
        CGContextSetGrayFillColor(ctx, 0.0, (*layer & 0x7f) / 100.0);
        if (*layer & UI_OUTLINE_EVEN_ODD) CGContextEOFillPath(ctx); else CGContextFillPath(ctx);
        CGPathRelease(path);
    }
}

/// Fills a `w` by `h` bitmap that stands for `real_w` by `real_h` pixels, with `px` pixels to a point size.
static void draw_outline(CGContextRef ctx, const UiOutline *k, uint8_t weight, double px, double w, double h, double real_w, double real_h) {
    if (k->layers) {
        CGContextScaleCTM(ctx, w / real_w, h / real_h);
        draw_layers(ctx, k, px, real_w, real_h);
        return;
    }
    OutlineCursor from = { k->commands, k->at, k->step };
    CGPathRef path = outline_path(k, &from, outline_weights[weight < 9u ? weight : 0u], outline_unit(k, px));
    CGRect ink = CGPathGetBoundingBox(path);
    // A box that is too small shrinks the symbol instead of cutting it off.
    double fit = fmin(1.0, fmin(real_w / fmax(ink.size.width, 0.01), real_h / fmax(ink.size.height, 0.01)));
    CGContextScaleCTM(ctx, w / real_w, h / real_h);
    // AppKit puts the left and bottom edges of a symbol on whole pixels, which keeps straight sides sharp.
    double x = round(real_w / 2.0 + ink.origin.x * fit) - ink.origin.x * fit;
    double y = round(real_h / 2.0 + ink.origin.y * fit) - ink.origin.y * fit;
    CGContextTranslateCTM(ctx, x, y);
    CGContextScaleCTM(ctx, fit, fit);
    CGContextAddPath(ctx, path);
    CGContextSetGrayFillColor(ctx, 0.0, 1.0);
    if (k->even_odd) CGContextEOFillPath(ctx); else CGContextFillPath(ctx);
    CGPathRelease(path);
}

#if !TARGET_OS_IOS
/// The symbol called `name` as a template image, for AppKit's menus. Nil for any other name.
NSImage *ui_outline_image(NSString *name, CGFloat points) {
    const char *utf8 = name.UTF8String;
    const UiOutline *k = utf8 ? outline_named((const uint8_t *)utf8, strlen(utf8)) : NULL;
    if (!k) return nil;
    double s = outline_unit(k, points);
    double wide = ceil((k->view_box[2] + k->width_step * outline_weights[0]) * s), high = ceil(k->view_box[3] * s);
    NSImage *image = [NSImage imageWithSize:NSMakeSize(wide, high) flipped:NO drawingHandler:^BOOL(NSRect r) {
        draw_outline(NSGraphicsContext.currentContext.CGContext, k, 0u, points, r.size.width, r.size.height, r.size.width, r.size.height);
        return YES;
    }];
    image.template = YES;
    return image;
}
#endif
