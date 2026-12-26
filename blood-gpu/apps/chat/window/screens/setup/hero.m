// Gives the renderer the welcome film: `hero.metal`, and what shows until that is compiled.
#import <AppKit/AppKit.h>
#include "../../../../../pkg/ui/mac/ui_pictures.h"

static const char hero_scene[] = {
#embed "hero.metal"
};

static NSColor *rgb(unsigned value) {
    return [NSColor colorWithSRGBRed:(value >> 16) / 255.0 green:((value >> 8) & 255) / 255.0 blue:(value & 255) / 255.0 alpha:1];
}

/// The closed prism of the film's first moment, near enough. `WelcomeMark.swift` draws the same.
static bool paint_opening(CGContextRef c, const char *name, uint32_t w, uint32_t h) {
    static const unsigned dark[16] = {
        0x0D0E23, 0x22263F, 0x181B31, 0x2A3A6B, 0x546FC6, 0x6080EC, 0x609CFF, 0xFFFFFF, 0xFFFFFF, 0xEE85DB, 0xBC5EB3, 0xA15398, 0x522A51, 0x1D182F, 0x21263E, 0x0F0E23,
    }, light[16] = {
        0xC7C7E5, 0xD3D5F7, 0xCBCAE8, 0xCCC9EA, 0xE6E1FF, 0xF0E9FF, 0xA6C9FF, 0xFFFFFF, 0xFFFFFF, 0xFFBFFF, 0xFFE3FF, 0xEFDDFF, 0xC9C9EC, 0xC9CAE9, 0xD2D4F7, 0xC8C7E6,
    };
    static const CGFloat stops[16] = { 0, 0.2, 0.3, 0.38, 0.43, 0.464, 0.484, 0.494, 0.506, 0.516, 0.536, 0.57, 0.62, 0.70, 0.8, 1 };
    bool night = strcmp(name, "hero-opening-dark") == 0;
    NSMutableArray<NSColor *> *colors = [NSMutableArray array];
    for (int i = 0; i < 16; i++) [colors addObject:rgb(night ? dark[i] : light[i])];
    NSColor *background = night ? rgb(0x1E1E1E) : NSColor.whiteColor;
    [NSGraphicsContext saveGraphicsState];
    // The numbers count from the bottom, as in the view this comes from.
    CGContextTranslateCTM(c, 0, h);
    CGContextScaleCTM(c, 1, -1);
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:c flipped:NO];
    CGFloat x = w / 2.0, y = h * 0.482, span = w * 0.464;
    [[[NSGradient alloc] initWithColors:colors atLocations:stops colorSpace:NSColorSpace.sRGBColorSpace]
        drawFromPoint:NSMakePoint(x - span, y + span * 0.28) toPoint:NSMakePoint(x + span, y - span * 0.28)
              options:NSGradientDrawsBeforeStartingLocation | NSGradientDrawsAfterEndingLocation];
    [[[NSGradient alloc] initWithStartingColor:background endingColor:[background colorWithAlphaComponent:0]]
        drawFromPoint:NSZeroPoint toPoint:NSMakePoint(0, h * 0.246) options:NSGradientDrawsBeforeStartingLocation];
    [NSGraphicsContext restoreGraphicsState];
    return true;
}

__attribute__((constructor)) static void offer_hero(void) {
    ui_picture_shader("hero", hero_scene, sizeof(hero_scene));
    ui_picture_painter("hero-opening-", paint_opening);
}
