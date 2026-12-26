// Icons from NSWorkspace and thumbnails from Quick Look. A few are made at a time, the last ones asked for first.
#import <QuickLookThumbnailing/QuickLookThumbnailing.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <sys/stat.h>
#include <sys/xattr.h>
#include "source.h"

// At once from one volume, so that a server that doesn't answer holds up only its own.
enum { ICONS_AT_ONCE = 4, THUMBNAILS_AT_ONCE = 8 };

@implementation FileJob
@end

/// All below belongs to this queue.
static dispatch_queue_t control;
static NSMutableArray<FileJob *> *waiting, *running;
static NSCountedSet<NSString *> *busy;

static void pump(void);

/// "/Volumes/NAME", or nothing for the Mac's own disk. From the name alone, since even asking could wait.
static NSString *volume_of(FileJob *j) {
    if (j->any || ![j->path hasPrefix:@"/Volumes/"]) return @"";
    NSArray<NSString *> *parts = [j->path componentsSeparatedByString:@"/"];
    return parts[2];
}

static void draw_image(CGContextRef c, NSImage *image, NSRect r) {
    NSGraphicsContext *was = NSGraphicsContext.currentContext;
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:c flipped:YES];
    NSGraphicsContext.currentContext.imageInterpolation = NSImageInterpolationHigh;
    [image drawInRect:r fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1.0 respectFlipped:YES hints:nil];
    NSGraphicsContext.currentContext = was;
}

/// A bitmap of the job's size that counts in points.
static CGContextRef canvas(FileJob *j) {
    CGContextRef c = ui_picture_context(j->width, j->height);
    if (c) CGContextScaleCTM(c, j->scale, j->scale);
    return c;
}
static NSRect box_of(FileJob *j) { return NSMakeRect(0, 0, j->width / j->scale, j->height / j->scale); }

/// What an alias or a link leads to, without asking the person or connecting to a server. Nil if it is none, or broken.
static NSURL *target_of(NSURL *url) {
    struct stat s;
    if (lstat(url.fileSystemRepresentation, &s) != 0) return nil;
    if (S_ISLNK(s.st_mode)) {
        NSURL *to = url.URLByResolvingSymlinksInPath;
        return [to checkResourceIsReachableAndReturnError:NULL] ? to : nil;
    }
    NSNumber *alias = nil;
    if (!S_ISREG(s.st_mode) || ![url getResourceValue:&alias forKey:NSURLIsAliasFileKey error:NULL] || !alias.boolValue) return nil;
    NSURLBookmarkResolutionOptions how = NSURLBookmarkResolutionWithoutUI | NSURLBookmarkResolutionWithoutMounting;
    return [NSURL URLByResolvingAliasFileAtURL:url options:how error:NULL];
}

/// Whether its content is only on a server: to read it would download it.
static bool is_away(NSURL *url) {
    struct stat s;
    return stat(url.fileSystemRepresentation, &s) == 0 && (s.st_flags & SF_DATALESS) != 0;
}

/// The arrow that NSWorkspace puts on the icon of an alias, for the thumbnail of one. macOS has the arrow in a file, but
/// not the disk under it.
static void draw_arrow(CGContextRef c, NSRect box) {
    static NSImage *arrow;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        arrow = [[NSImage alloc] initWithContentsOfFile:@"/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/AliasBadgeIcon.icns"];
    });
    double w = box.size.width, h = box.size.height;
    CGContextSaveGState(c);
    CGContextSetShadowWithColor(c, CGSizeMake(0, -0.5), w / 50.0, CGColorGetConstantColor(kCGColorBlack));
    CGContextSetGrayFillColor(c, 0.9, 1.0);
    CGContextFillEllipseInRect(c, CGRectMake(0, h * 0.75, w * 0.25, h * 0.25));
    CGContextRestoreGState(c);
    // The arrow is in the corner of its picture.
    if (arrow) draw_image(c, arrow, NSMakeRect(w * 0.055, -h * 0.05, w, h));
}

/// Whether the person gave a folder a symbol or a color, which comes from its tags. Only Quick Look draws them.
static bool is_styled(FileJob *j) {
    const char *path = j->path.fileSystemRepresentation;
    return getxattr(path, "com.apple.icon.folder#S", NULL, 0, 0, XATTR_NOFOLLOW) > 0
        || getxattr(path, "com.apple.metadata:_kMDItemUserTags", NULL, 0, 0, XATTR_NOFOLLOW) > 0;
}

static NSImage *icon_of_kind(FileJob *j) {
    UTType *type = j->kind == KIND_FOLDER ? UTTypeFolder : nil;
    if (!type && j->path.pathExtension.length > 0) type = [UTType typeWithFilenameExtension:j->path.pathExtension];
    if (!type) type = j->kind == KIND_PACKAGE ? UTTypeApplicationBundle : UTTypeData;
    return [NSWorkspace.sharedWorkspace iconForContentType:type];
}

static void make_icon(FileJob *j) {
    CGContextRef c = canvas(j);
    if (!c) return;
    draw_image(c, j->any ? icon_of_kind(j) : [NSWorkspace.sharedWorkspace iconForFile:j->path], box_of(j));
    j->styled = !j->any && j->kind == KIND_FOLDER && is_styled(j);
    ui_picture_give(j->job, c);
    CGContextRelease(c);
}

static void show_thumbnail(FileJob *j, CGImageRef image, bool alias) {
    CGContextRef c = canvas(j);
    if (!c) return;
    NSRect box = box_of(j);
    double w = CGImageGetWidth(image), h = CGImageGetHeight(image), fit = MIN(box.size.width / w, box.size.height / h);
    // On whole pixels, or a picture made at this size gets soft.
    double x = floor((box.size.width - w * fit) / 2.0 * j->scale) / j->scale, y = floor((box.size.height - h * fit) / 2.0 * j->scale) / j->scale;
    draw_image(c, [[NSImage alloc] initWithCGImage:image size:NSZeroSize], NSMakeRect(x, y, w * fit, h * fit));
    if (alias) draw_arrow(c, box);
    ui_picture_give(j->job, c);
    CGContextRelease(c);
}

static void finished(FileJob *j, bool lapsed) {
    [running removeObjectIdenticalTo:j];
    j->thumbnail = nil;
    if (lapsed) ui_picture_lapse(j->job); else ui_picture_end(j->job);
}

static void start_icon(FileJob *j, NSString *slot) {
    [busy addObject:slot];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        @autoreleasepool { make_icon(j); }
        dispatch_async(control, ^{
            [busy removeObject:slot];
            j->has_icon = true;
            // An app has no thumbnail, and to look for one takes long.
            bool inside = j->look != LOOK_ICON && j->kind != KIND_FOLDER && ![j->path.pathExtension isEqualToString:@"app"];
            bool more = !j->any && (j->styled || inside);
            if (more) [waiting addObject:j]; else finished(j, false);
            pump();
        });
    });
}

static void start_thumbnail(FileJob *j, NSString *slot) {
    [busy addObject:slot];
    [running addObject:j];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        NSURL *url = [NSURL fileURLWithPath:j->path], *to = target_of(url);
        if (is_away(to ?: url)) {
            dispatch_async(control, ^{
                [busy removeObject:slot];
                finished(j, false);
                pump();
            });
            return;
        }
        QLThumbnailGenerationRequest *r = [[QLThumbnailGenerationRequest alloc] initWithFileAtURL:to ?: url size:box_of(j).size
            scale:j->scale representationTypes:j->styled ? QLThumbnailGenerationRequestRepresentationTypeIcon : QLThumbnailGenerationRequestRepresentationTypeThumbnail];
        r.iconMode = j->look == LOOK_THUMBNAIL && !j->styled;
        dispatch_async(control, ^{ if ([running indexOfObjectIdenticalTo:j] != NSNotFound) j->thumbnail = r; });
        [QLThumbnailGenerator.sharedGenerator generateBestRepresentationForRequest:r completionHandler:^(QLThumbnailRepresentation *made, NSError *error) {
            if (made) @autoreleasepool { show_thumbnail(j, made.CGImage, to != nil); }
            dispatch_async(control, ^{
                [busy removeObject:slot];
                finished(j, !made && j->cancelled);
                pump();
            });
        }];
    });
}

static void pump(void) {
    for (FileJob *j in running) {
        if (j->thumbnail && !ui_picture_wanted(j->job)) {
            [QLThumbnailGenerator.sharedGenerator cancelRequest:j->thumbnail];
            j->thumbnail = nil;
            j->cancelled = true;
        }
    }
    for (NSUInteger i = waiting.count; i-- > 0;) {
        FileJob *j = waiting[i];
        if (!ui_picture_wanted(j->job)) {
            [waiting removeObjectAtIndex:i];
            ui_picture_lapse(j->job);
            continue;
        }
        NSString *slot = [volume_of(j) stringByAppendingString:j->has_icon ? @"/thumbnails" : @"/icons"];
        if ([busy countForObject:slot] >= (j->has_icon ? THUMBNAILS_AT_ONCE : ICONS_AT_ONCE)) continue;
        [waiting removeObjectAtIndex:i];
        if (j->has_icon) start_thumbnail(j, slot); else start_icon(j, slot);
    }
}

static int one_of(NSString *word, NSArray<NSString *> *words) {
    NSUInteger i = [words indexOfObject:word];
    return i == NSNotFound ? 0 : (int)i;
}

/// Reads a name. Nil, with the job ended, if it is damaged.
static FileJob *read_job(UiPictureJob job, const char *name, uint32_t width, uint32_t height, float scale) {
    NSString *text = @(name);
    FileJob *j = [FileJob new];
    j->job = job;
    j->width = width;
    j->height = height;
    j->scale = scale;
    // The path is all that follows the fifth colon.
    NSMutableArray<NSString *> *parts = [NSMutableArray array];
    for (int i = 0; i < 5; i++) {
        NSRange colon = [text rangeOfString:@":"];
        if (colon.location == NSNotFound) { ui_picture_end(job); return nil; }
        [parts addObject:[text substringToIndex:colon.location]];
        text = [text substringFromIndex:NSMaxRange(colon)];
    }
    j->any = [parts[1] isEqualToString:@"any"];
    j->look = (Look)one_of(parts[2], @[ @"icon", @"thumbnail", @"preview" ]);
    j->kind = (Kind)one_of(parts[3], @[ @"file", @"folder", @"package" ]);
    j->path = text;
    return j;
}

static void ask_mac(UiPictureJob job, const char *name, uint32_t width, uint32_t height, float scale) {
    FileJob *j = read_job(job, name, width, height, scale);
    if (!j) return;
    dispatch_async(control, ^{
        [waiting addObject:j];
        pump();
    });
}

static void ask_samples(UiPictureJob job, const char *name, uint32_t width, uint32_t height, float scale) {
    FileJob *j = read_job(job, name, width, height, scale);
    if (!j) return;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        @autoreleasepool {
            CGContextRef c = canvas(j);
            if (c) {
                file_sample_paint(c, j);
                ui_picture_give(job, c);
                CGContextRelease(c);
            }
        }
        ui_picture_end(job);
    });
}

__attribute__((constructor)) static void offer(void) {
    control = dispatch_queue_create("file.pictures", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0));
    waiting = [NSMutableArray array];
    running = [NSMutableArray array];
    busy = [NSCountedSet set];
    ui_picture_source("file-mac:", ask_mac);
    ui_picture_source("file-samples:", ask_samples);
}
