// The harness marks of the Mac app, for symbol names macOS doesn't know. They are drawn from their outlines at
// the size and weight that is asked for, as AppKit draws a symbol set, and take their color like an SF Symbol.
//
// 100 units are one point size at the small scale. x starts at the left margin and y 0 is the baseline, with y
// going down. A point at some weight is `at + step * weight`, where 0 is Regular and 1 is Black.
// See harness-licenses.txt for where the artwork comes from.
typedef struct { const char *name; float width, width_step; const char *commands; const float *at, *step; } HarnessMark;
#include "harness_outlines_mac.inc"

// Symbols come at the medium scale: larger, and a little lighter to make up for it. Measured from AppKit on macOS 27,
// in the order of the weights in `ui.IconSpec`: Regular, Medium, Semibold, Bold, Heavy, Black, Light, Thin, Ultralight.
#define HARNESS_SCALE 1.276
static const double harness_weights[9] = { -0.1816, 0.0164, 0.1684, 0.3692, 0.6614, 0.9206, -0.478, -0.8682, -1.0679 };
// The middle of a capital letter, which AppKit centers.
#define HARNESS_MIDDLE -35.23

static const HarnessMark *harness_mark(const uint8_t *name, uint32_t len) {
    if (len < 8u || memcmp(name, "Harness", 7u) != 0) return NULL;
    for (size_t i = 0; i < sizeof harness_marks / sizeof harness_marks[0]; i++) {
        if (strlen(harness_marks[i].name) == len && memcmp(harness_marks[i].name, name, len) == 0) return &harness_marks[i];
    }
    return NULL;
}

/// The outline with its middle at (0, 0) and y going up, `px` pixels to a point size.
static CGPathRef harness_mark_path(const HarnessMark *k, double weight, double px) {
    CGMutablePathRef path = CGPathCreateMutable();
    const double s = px * HARNESS_SCALE / 100.0, middle = (k->width + k->width_step * weight) / 2.0;
    const float *a = k->at, *d = k->step;
    for (const char *c = k->commands; *c; c++) {
        CGPoint p[3];
        int n = *c == 'C' ? 3 : *c == 'Z' ? 0 : 1;
        for (int i = 0; i < n; i++, a += 2, d += 2) {
            p[i] = CGPointMake((a[0] + d[0] * weight - middle) * s, (HARNESS_MIDDLE - a[1] - d[1] * weight) * s);
        }
        if (*c == 'M') CGPathMoveToPoint(path, NULL, p[0].x, p[0].y);
        else if (*c == 'L') CGPathAddLineToPoint(path, NULL, p[0].x, p[0].y);
        else if (*c == 'C') CGPathAddCurveToPoint(path, NULL, p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y);
        else CGPathCloseSubpath(path);
    }
    return path;
}

/// Fills a `w` by `h` bitmap that stands for `real_w` by `real_h` pixels, with `px` pixels to a point size.
static void draw_harness_mark(CGContextRef ctx, const HarnessMark *k, uint8_t weight, double px, double w, double h, double real_w, double real_h) {
    CGPathRef path = harness_mark_path(k, harness_weights[weight < 9u ? weight : 0u], px);
    CGRect ink = CGPathGetBoundingBox(path);
    // A box that is too small shrinks the mark instead of cutting it off.
    double fit = fmin(1.0, fmin(real_w / fmax(ink.size.width, 0.01), real_h / fmax(ink.size.height, 0.01)));
    CGContextScaleCTM(ctx, w / real_w, h / real_h);
    // AppKit puts the left and bottom edges of a symbol on whole pixels, which keeps straight sides sharp.
    double x = round(real_w / 2.0 + ink.origin.x * fit) - ink.origin.x * fit;
    double y = round(real_h / 2.0 + ink.origin.y * fit) - ink.origin.y * fit;
    CGContextTranslateCTM(ctx, x, y);
    CGContextScaleCTM(ctx, fit, fit);
    CGContextAddPath(ctx, path);
    CGContextSetGrayFillColor(ctx, 0.0, 1.0);
    CGContextFillPath(ctx);
    CGPathRelease(path);
}

#if !TARGET_OS_IOS
/// The mark called `name` as a template image, for AppKit's menus. Nil for any other name.
NSImage *ui_harness_image(NSString *name, CGFloat points) {
    const HarnessMark *k = harness_mark((const uint8_t *)name.UTF8String, (uint32_t)[name lengthOfBytesUsingEncoding:NSUTF8StringEncoding]);
    if (!k) return nil;
    double s = points * HARNESS_SCALE / 100.0, wide = ceil((k->width + k->width_step * harness_weights[0]) * s), high = ceil(96.0 * s);
    NSImage *image = [NSImage imageWithSize:NSMakeSize(wide, high) flipped:NO drawingHandler:^BOOL(NSRect r) {
        draw_harness_mark(NSGraphicsContext.currentContext.CGContext, k, 0u, points, r.size.width, r.size.height, r.size.width, r.size.height);
        return YES;
    }];
    image.template = YES;
    return image;
}
#endif
