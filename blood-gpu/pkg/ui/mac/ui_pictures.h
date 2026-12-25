// Pictures a program paints itself and names in `View.picture`. Register them before the window opens, for
// example in a constructor. `metal_mac.m` holds the pixels, see `pictures_mac.inc`.
#pragma once
#import <CoreGraphics/CoreGraphics.h>
#import <ImageIO/ImageIO.h>
#include <stdbool.h>
#include <stdint.h>

/// Paints `name` into a context `width` by `height` pixels large with the origin at the top left. It runs away from
/// the main thread. False leaves the picture empty.
typedef bool (*UiPicturePainter)(CGContextRef context, const char *name, uint32_t width, uint32_t height);

/// `paint` answers for every picture whose name starts with `prefix`.
void ui_picture_painter(const char *prefix, UiPicturePainter paint);

/// Draws the first image of `source` over the whole context, for a painter that has the bytes of one.
bool ui_picture_draw(CGContextRef context, CGImageSourceRef source, uint32_t width, uint32_t height);

/// Paints the picture `name` once more, `width` by `height` pixels large, for the clipboard or another app. NULL if
/// nothing paints it. The caller releases it.
CGImageRef ui_picture_image(const char *name, uint32_t width, uint32_t height) CF_RETURNS_RETAINED;

/// The GPU draws the picture `name`, again whenever its four numbers change. `source` is Metal's language with
/// functions `pictureVertex` and `pictureFragment`; it writes opaque sRGB. The vertex function covers the target with
/// three vertices. The fragment function gets float4(width, height, a, b) as buffer 0 and float4(c, d, 0, 0) as buffer 1.
void ui_picture_shader(const char *name, const char *source, size_t length);
