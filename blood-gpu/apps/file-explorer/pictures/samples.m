// Files as they look without a Mac behind them: a blue folder, a sheet with its ending, a small landscape in place of a
// photo. They come from the name alone.
#include "source.h"

static NSColor *rgb(unsigned v) {
    return [NSColor colorWithSRGBRed:(v >> 16) / 255.0 green:((v >> 8) & 255) / 255.0 blue:(v & 255) / 255.0 alpha:1.0];
}
static NSBezierPath *rounded(CGFloat x, CGFloat y, CGFloat w, CGFloat h, CGFloat r) {
    return [NSBezierPath bezierPathWithRoundedRect:NSMakeRect(x, y, w, h) xRadius:r yRadius:r];
}

static void paint_folder(void) {
    [rgb(0x3FA2D6) setFill];
    [rounded(4, 18, 44, 30, 7) fill];
    [rounded(4, 25, 92, 60, 7) fill];
    [rgb(0x66C4F2) setFill];
    [rounded(4, 32, 92, 53, 7) fill];
}

static void paint_app(NSString *name) {
    static const unsigned grounds[] = { 0x5E5CE6, 0xFF9F0A, 0x30D158, 0xFF375F, 0x64D2FF };
    [rgb(grounds[name.length % 5]) setFill];
    [rounded(10, 10, 80, 80, 19) fill];
    [NSColor.whiteColor setFill];
    [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(32, 32, 36, 36)] fill];
}

static void paint_sheet(NSString *ending) {
    NSBezierPath *sheet = [NSBezierPath bezierPath];
    [sheet moveToPoint:NSMakePoint(18, 6)];
    for (int i = 0; i < 4; i++) [sheet lineToPoint:((NSPoint[]){ { 60, 6 }, { 82, 28 }, { 82, 94 }, { 18, 94 } })[i]];
    [sheet closePath];
    [rgb(0xF4F4F6) setFill];
    [sheet fill];
    [rgb(0xC9C9CE) setStroke];
    [sheet stroke];
    [rgb(0xD9D9DE) setFill];
    NSBezierPath *corner = [NSBezierPath bezierPath];
    [corner moveToPoint:NSMakePoint(60, 6)];
    [corner lineToPoint:NSMakePoint(60, 28)];
    [corner lineToPoint:NSMakePoint(82, 28)];
    [corner fill];
    if (ending.length == 0 || ending.length > 5) return;
    NSDictionary *look = @{ NSFontAttributeName: [NSFont systemFontOfSize:15 weight:NSFontWeightMedium], NSForegroundColorAttributeName: rgb(0x8E8E93) };
    NSString *text = ending.uppercaseString;
    [text drawAtPoint:NSMakePoint(50 - [text sizeWithAttributes:look].width / 2, 68) withAttributes:look];
}

static void paint_photo(NSString *name, bool framed) {
    static const unsigned skies[] = { 0x5485A7, 0xDB8780, 0x6E989E, 0x3D4272 }, hills[] = { 0x1E455D, 0x593F60, 0x275C5D, 0x211E3D };
    unsigned n = 0;
    for (NSUInteger i = 0; i < name.length; i++) n = n * 31 + [name characterAtIndex:i];
    NSRect r = n % 3 == 0 ? NSMakeRect(22, 4, 56, 92) : NSMakeRect(4, 20, 92, 60);
    [NSGraphicsContext saveGraphicsState];
    [(framed ? [NSBezierPath bezierPathWithRoundedRect:r xRadius:5 yRadius:5] : [NSBezierPath bezierPathWithRect:r]) addClip];
    [rgb(skies[n / 3 % 4]) setFill];
    NSRectFill(r);
    [rgb(0xFFF1C6) setFill];
    [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(NSMidX(r) + n % 17, NSMinY(r) + 10, 12, 12)] fill];
    [rgb(hills[n / 3 % 4]) setFill];
    [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(NSMinX(r) - 30, NSMaxY(r) - 26, 100, 60)] fill];
    [NSGraphicsContext restoreGraphicsState];
}

void file_sample_paint(CGContextRef c, FileJob *j) {
    NSGraphicsContext *was = NSGraphicsContext.currentContext;
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:c flipped:YES];
    // All of them are drawn on a square of 100.
    CGContextScaleCTM(c, j->width / j->scale / 100.0, j->height / j->scale / 100.0);
    NSString *ending = j->path.pathExtension.lowercaseString, *name = j->path.lastPathComponent;
    bool photo = [@[ @"png", @"jpg", @"jpeg", @"heic", @"gif", @"webp", @"mov", @"mp4" ] containsObject:ending];
    if (j->kind == KIND_FOLDER) paint_folder();
    else if (j->kind == KIND_PACKAGE) paint_app(j->any ? @"" : name);
    else if (photo && j->look != LOOK_ICON) paint_photo(name, j->look == LOOK_THUMBNAIL);
    else paint_sheet(ending);
    NSGraphicsContext.currentContext = was;
}
