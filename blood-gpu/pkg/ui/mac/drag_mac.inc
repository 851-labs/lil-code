// Files and pictures from other apps (drop.blood): the clipboard, drags over a window, and the pictures among
// them that have no file. Included at the end of shell_mac.m. Nothing is read before the person drops or
// pastes it, a drag only shows its names, and nothing is written to disk.

#import <ImageIO/ImageIO.h>
#include <sys/stat.h>
#include "ui_pictures.h"

enum { UI_PARCEL_IMAGE = 0u, UI_PARCEL_TEXT = 1u, UI_PARCEL_FOLDER = 2u, UI_PARCEL_OTHER = 3u };
enum { UI_PARCEL_LISTED = 0u, UI_PARCEL_READY = 1u, UI_PARCEL_TOO_LARGE = 2u, UI_PARCEL_UNREADABLE = 3u };
enum { UI_PARCELS_CLIPBOARD = 1u, UI_PARCELS_OVER = 2u, UI_PARCELS_LANDED = 3u };
enum { UI_DROP_OVER = 1u, UI_DROP_LEAVE = 2u, UI_DROP_LAND = 3u };

#define PARCELS_MAX 64u
#define PARCEL_IMAGE_BYTES (64uLL * 1024 * 1024)
#define PARCEL_IMAGE_SIDE 16384u
// As much text as the server takes in one attachment.
#define PARCEL_TEXT_BYTES (64uLL * 1024)
#define HELD_BYTES (256uLL * 1024 * 1024)

// ---- The clipboard

static NSPasteboard *g_private_board;

// The person's clipboard, or the board that `blood_ui_private_board` made. A window nobody can see never gets
// the real one.
static NSPasteboard *clipboard_board(const MacShell *s) {
    if (g_private_board) return g_private_board;
    return s->window && !s->headless ? NSPasteboard.generalPasteboard : nil;
}

// For tests: from now on everything uses a board of its own, which holds `bytes` as `type`. Without a type
// the board goes away again. With `more` the board keeps what it has.
uint64_t blood_ui_private_board(const uint8_t *type, uint64_t type_len, const uint8_t *bytes, uint64_t len, uint64_t more) {
    if (type_len == 0uLL) {
        [g_private_board releaseGlobally];
        g_private_board = nil;
        return 1;
    }
    NSString *name = [[NSString alloc] initWithBytes:type length:type_len encoding:NSUTF8StringEncoding];
    if (!name || (len > 0uLL && !bytes)) return 0;
    if (!g_private_board) g_private_board = [NSPasteboard pasteboardWithUniqueName];
    if (more == 0uLL) [g_private_board clearContents];
    NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
    return [item setData:[NSData dataWithBytes:bytes length:len] forType:name] && [g_private_board writeObjects:@[ item ]];
}

// Whether an editor can paste something.
static bool board_has_parcels(NSPasteboard *board) {
    if ([board availableTypeFromArray:@[ NSPasteboardTypeString, NSPasteboardTypeFileURL ]]) return true;
    return [board canReadItemWithDataConformingToTypes:@[ UTTypeImage.identifier ]];
}

// ---- Pictures without a file

static NSMutableDictionary<NSNumber *, NSData *> *g_held;
static uint64_t g_held_last, g_held_bytes;

static NSObject *held_lock(void) {
    static NSObject *lock;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ lock = [[NSObject alloc] init]; });
    return lock;
}

static NSData *held_data(uint64_t id) {
    @synchronized(held_lock()) { return g_held[@(id)]; }
}

static bool paint_held(CGContextRef c, const char *name, uint32_t w, uint32_t h) {
    NSData *data = held_data(strtoull(name + strlen("held:"), NULL, 10));
    CGImageSourceRef source = data ? CGImageSourceCreateWithData((__bridge CFDataRef)data, NULL) : NULL;
    if (!source) return false;
    bool painted = ui_picture_draw(c, source, w, h);
    CFRelease(source);
    return painted;
}

__attribute__((constructor)) static void offer_held(void) { ui_picture_painter("held:", paint_held); }

// 0 if there is no room for it.
static uint64_t hold_data(NSData *data) {
    @synchronized(held_lock()) {
        if (g_held_bytes + data.length > HELD_BYTES) return 0;
        if (!g_held) g_held = [NSMutableDictionary dictionary];
        g_held[@(++g_held_last)] = data;
        g_held_bytes += data.length;
        return g_held_last;
    }
}

uint64_t blood_ui_release_parcel(uint64_t id) {
    @synchronized(held_lock()) {
        NSData *data = g_held[@(id)];
        if (!data) return 0;
        g_held_bytes -= data.length;
        [g_held removeObjectForKey:@(id)];
        return 1;
    }
}

// ---- What is on a board

typedef struct Parcel { uint32_t kind, state, width, height; uint64_t bytes; } Parcel;

static void put_number(NSMutableData *out, uint32_t v) {
    uint32_t le = NSSwapHostIntToLittle(v);
    [out appendBytes:&le length:4];
}

static void put_text(NSMutableData *out, NSString *text) {
    NSData *bytes = [text dataUsingEncoding:NSUTF8StringEncoding] ?: [NSData data];
    put_number(out, (uint32_t)bytes.length);
    [out appendData:bytes];
}

// `[kind: u32][state: u32][width: u32][height: u32][bytes: u32][source][name]`, both texts after their length.
static void put_parcel(NSMutableData *out, Parcel p, NSString *source, NSString *name) {
    put_number(out, p.kind);
    put_number(out, p.state);
    put_number(out, p.width);
    put_number(out, p.height);
    put_number(out, (uint32_t)MIN(p.bytes, (uint64_t)UINT32_MAX));
    put_text(out, source);
    put_text(out, name);
}

// Reads how large the picture is from its header, without decoding it.
static bool measure_image(CGImageSourceRef source, Parcel *p) {
    if (!source || CGImageSourceGetCount(source) == 0) return false;
    NSDictionary *about = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(source, 0, NULL));
    uint32_t w = [about[(id)kCGImagePropertyPixelWidth] unsignedIntValue], h = [about[(id)kCGImagePropertyPixelHeight] unsignedIntValue];
    if (w == 0 || h == 0) return false;
    bool turned = [about[(id)kCGImagePropertyOrientation] unsignedIntValue] >= 5;
    p->kind = UI_PARCEL_IMAGE;
    p->width = turned ? h : w;
    p->height = turned ? w : h;
    p->state = MAX(w, h) > PARCEL_IMAGE_SIDE ? UI_PARCEL_TOO_LARGE : UI_PARCEL_READY;
    return true;
}

// UTF-8 without control characters other than tabs and line ends.
static bool is_plain_text(NSData *data) {
    if (![[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding]) return false;
    const uint8_t *bytes = data.bytes;
    for (NSUInteger i = 0; i < data.length; i++) {
        uint8_t b = bytes[i];
        if ((b < 32 && b != '\n' && b != '\r' && b != '\t') || b == 127) return false;
    }
    return true;
}

// What the file at `url` is. Its name says most, and with `read` its content decides.
static Parcel look_at_file(NSURL *url, bool read) {
    Parcel p = { .kind = UI_PARCEL_OTHER, .state = read ? UI_PARCEL_UNREADABLE : UI_PARCEL_LISTED };
    struct stat info;
    if (stat(url.fileSystemRepresentation, &info) != 0) return p;
    if (S_ISDIR(info.st_mode)) return (Parcel){ .kind = UI_PARCEL_FOLDER, .state = read ? UI_PARCEL_READY : UI_PARCEL_LISTED };
    if (!S_ISREG(info.st_mode)) return p;
    p.bytes = (uint64_t)info.st_size;
    UTType *type = url.pathExtension.length ? [UTType typeWithFilenameExtension:url.pathExtension] : nil;
    bool image = [type conformsToType:UTTypeImage];
    bool text = [type conformsToType:UTTypeText];
    bool unknown = !type || type.isDynamic;
    p.kind = image ? UI_PARCEL_IMAGE : text || (unknown && p.bytes <= PARCEL_TEXT_BYTES) ? UI_PARCEL_TEXT : UI_PARCEL_OTHER;
    if (!read) return p;
    // Reading a file that is only in iCloud would stop the window until it is here.
    if ((info.st_flags & SF_DATALESS) != 0) return p;
    if (image || unknown) {
        if (p.bytes > PARCEL_IMAGE_BYTES) { p.state = image ? UI_PARCEL_TOO_LARGE : UI_PARCEL_READY; return p; }
        CGImageSourceRef source = CGImageSourceCreateWithURL((__bridge CFURLRef)url, NULL);
        bool measured = measure_image(source, &p);
        if (source) CFRelease(source);
        if (measured) return p;
    }
    if (p.bytes > PARCEL_TEXT_BYTES) {
        p.state = text ? UI_PARCEL_TOO_LARGE : image ? UI_PARCEL_UNREADABLE : UI_PARCEL_READY;
        return p;
    }
    NSData *data = [NSData dataWithContentsOfURL:url options:0 error:NULL];
    if (!data) return p;
    p.state = UI_PARCEL_READY;
    if (is_plain_text(data)) p.kind = UI_PARCEL_TEXT;
    else if (image) p.state = UI_PARCEL_UNREADABLE;
    else p.kind = UI_PARCEL_OTHER;
    return p;
}

// The picture on `board`. A PNG or JPEG comes before a TIFF of the same, which is much larger.
static NSString *image_type(NSPasteboard *board) {
    NSString *found = nil;
    for (NSString *name in board.types) {
        if (![[UTType typeWithIdentifier:name] conformsToType:UTTypeImage]) continue;
        if (![name isEqualToString:NSPasteboardTypeTIFF]) return name;
        found = name;
    }
    return found;
}

static void put_image(NSMutableData *out, NSPasteboard *board, NSString *type, bool read) {
    Parcel p = { .kind = UI_PARCEL_IMAGE, .state = read ? UI_PARCEL_UNREADABLE : UI_PARCEL_LISTED };
    NSString *source = @"";
    NSData *data = read ? [board dataForType:type] : nil;
    p.bytes = data.length;
    if (data.length > PARCEL_IMAGE_BYTES) p.state = UI_PARCEL_TOO_LARGE;
    else if (data) {
        CGImageSourceRef image = CGImageSourceCreateWithData((__bridge CFDataRef)data, NULL);
        if (measure_image(image, &p) && p.state == UI_PARCEL_READY) {
            uint64_t id = hold_data(data);
            if (id) source = [NSString stringWithFormat:@"held:%llu", id];
            else p.state = UI_PARCEL_TOO_LARGE;
        }
        if (image) CFRelease(image);
    }
    put_parcel(out, p, source, @"");
}

// Files come first, then text, which the caller reads itself, then a picture.
static NSData *parcels_on(NSPasteboard *board, bool read, bool text_first) {
    NSMutableData *out = [NSMutableData data];
    NSArray<NSURL *> *files = [board readObjectsForClasses:@[ NSURL.class ] options:@{ NSPasteboardURLReadingFileURLsOnlyKey : @YES }];
    for (NSUInteger i = 0; i < MIN(files.count, PARCELS_MAX); i++) {
        NSURL *url = files[i].filePathURL ?: files[i];
        put_parcel(out, look_at_file(url, read), [@"file:" stringByAppendingString:url.path ?: @""], url.lastPathComponent ?: @"");
    }
    if (files.count > 0 || (text_first && [board availableTypeFromArray:@[ NSPasteboardTypeString ]])) return out;
    NSString *type = image_type(board);
    if (type) put_image(out, board, type, read);
    return out;
}

static NSData *g_pasted, *g_over, *g_landed;

// Copies the parcels of `from`. Without `out` it only returns their size, and for the clipboard reads them first.
uint64_t blood_ui_parcels(uint64_t host, uint64_t from, uint8_t *out, uint64_t cap) {
    BORROW_SHELL(s, host);
    if (!s) return 0;
    @autoreleasepool {
        if (from == UI_PARCELS_CLIPBOARD && cap == 0uLL) {
            NSPasteboard *board = clipboard_board(s);
            g_pasted = board ? parcels_on(board, true, true) : nil;
        }
        NSData *wire = from == UI_PARCELS_CLIPBOARD ? g_pasted : from == UI_PARCELS_OVER ? g_over : g_landed;
        if (out && cap >= wire.length) memcpy(out, wire.bytes, wire.length);
        return wire.length;
    }
}

// ---- A drag over a window

// One pointer, so one drag. `takes` is what the app said about the place the pointer was at last.
static struct { uint64_t host; NSInteger number; int32_t x, y; bool over, takes; } g_drop;

static void push_drop(uint64_t host, uint32_t phase) {
    {
        BORROW_SHELL(s, host);
        if (!s) return;
        inbox_push(s, (HostEvent){ .kind = UI_EV_DROP, .mods = phase, .a = g_drop.x, .b = g_drop.y, .t_ns = shell_now_ns(s) });
    }
    post_wakeup_event();
}

// The drag is at `at`, in points from the top left of the window. Returns whether the app takes it there. The
// app answers after this, so AppKit hears of it when it asks again, a few times a second even at rest.
static bool drop_over(uint64_t host, NSPasteboard *board, NSInteger number, NSPoint at) {
    double scale = 1.0;
    {
        BORROW_SHELL(s, host);
        if (!s) return false;
        if (s->ui_scale > 0.0f) scale = 1.0 / (double)s->ui_scale;
    }
    int32_t x = (int32_t)lround(at.x * scale * 16.0), y = (int32_t)lround(at.y * scale * 16.0);
    bool same = g_drop.over && g_drop.host == host && g_drop.number == number;
    if (same && g_drop.x == x && g_drop.y == y) return g_drop.takes;
    if (!same) {
        g_drop.host = host;
        g_drop.number = number;
        g_drop.over = true;
        g_drop.takes = false;
        g_over = parcels_on(board, false, false);
    }
    g_drop.x = x;
    g_drop.y = y;
    push_drop(host, UI_DROP_OVER);
    return g_drop.takes;
}

static void drop_left(uint64_t host) {
    if (!g_drop.over || g_drop.host != host) return;
    g_drop.over = g_drop.takes = false;
    push_drop(host, UI_DROP_LEAVE);
}

static bool drop_lands(uint64_t host, NSPasteboard *board) {
    if (!g_drop.over || g_drop.host != host || !g_drop.takes) { drop_left(host); return false; }
    g_drop.over = g_drop.takes = false;
    // The board is only ours until this returns.
    g_landed = parcels_on(board, true, false);
    push_drop(host, UI_DROP_LAND);
    return true;
}

uint64_t blood_ui_answer_drop(uint64_t host, uint64_t takes) {
    if (!g_drop.over || g_drop.host != host) return 0;
    g_drop.takes = takes != 0uLL;
    return 1;
}

// For tests: what AppKit does with a drag that carries the private board. Returns whether the app takes it.
uint64_t blood_ui_drag_private(uint64_t host, uint64_t phase, float x, float y) {
    if (!g_private_board) return 0;
    if (phase == UI_DROP_OVER) return drop_over(host, g_private_board, g_private_board.changeCount, NSMakePoint(x, y));
    if (phase == UI_DROP_LAND) return drop_lands(host, g_private_board);
    drop_left(host);
    return 0;
}

static NSDragOperation drop_operation(NSView *view, uint64_t host, id<NSDraggingInfo> drag) {
    // What this window lent out isn't dropped on itself.
    if (drag.draggingSource) return NSDragOperationNone;
    NSPoint at = [view convertPoint:drag.draggingLocation fromView:nil];
    if (!drop_over(host, drag.draggingPasteboard, drag.draggingSequenceNumber, at)) return NSDragOperationNone;
    NSDragOperation offered = drag.draggingSourceOperationMask;
    return (offered & NSDragOperationCopy) ? NSDragOperationCopy : offered & NSDragOperationGeneric;
}

static void take_drops(NSView *view) {
    [view registerForDraggedTypes:[@[ NSPasteboardTypeFileURL, NSPasteboardTypePNG, NSPasteboardTypeTIFF ] arrayByAddingObjectsFromArray:NSImage.imageTypes]];
}

// The view of the content and the one above the native panes both take drags. The panes have no types
// registered, so AppKit passes over them.
#define TAKES_DROPS(View) \
@implementation View (Drops) \
- (NSDragOperation)draggingEntered:(id<NSDraggingInfo>)drag { return drop_operation(self, self.shellHandle, drag); } \
- (NSDragOperation)draggingUpdated:(id<NSDraggingInfo>)drag { return drop_operation(self, self.shellHandle, drag); } \
- (void)draggingExited:(id<NSDraggingInfo>)drag { (void)drag; drop_left(self.shellHandle); } \
- (BOOL)performDragOperation:(id<NSDraggingInfo>)drag { return drop_lands(self.shellHandle, drag.draggingPasteboard); } \
@end
TAKES_DROPS(UiMetalView)
TAKES_DROPS(UiOverlayMetalView)
