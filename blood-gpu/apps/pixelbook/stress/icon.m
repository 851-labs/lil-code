// The picture "app-icon": this app's own icon, which is the image in the stress test's transcript.
#import <AppKit/AppKit.h>
#include "../../../pkg/ui/mac/ui_pictures.h"

static bool paint_icon(CGContextRef c, const char *name, uint32_t w, uint32_t h) {
    NSImage *icon = [NSImage imageNamed:NSImageNameApplicationIcon];
    if (!icon) return false;
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:c flipped:YES];
    [icon drawInRect:NSMakeRect(0, 0, w, h) fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1 respectFlipped:YES hints:nil];
    [NSGraphicsContext restoreGraphicsState];
    return true;
}

__attribute__((constructor)) static void offer_icon(void) { ui_picture_painter("app-icon", paint_icon); }
