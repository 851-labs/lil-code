// Files on the clipboard, for `clipboard.blood`. All of it runs on the main thread.
#import <AppKit/AppKit.h>
#include <stdint.h>

static NSMutableArray<NSString *> *noted;

static NSString *text_of(const uint8_t *bytes, uint64_t len) {
    return len ? [[NSString alloc] initWithBytes:bytes length:len encoding:NSUTF8StringEncoding] : @"";
}
static NSPasteboard *board_called(const uint8_t *name, uint64_t len) {
    return len ? [NSPasteboard pasteboardWithName:text_of(name, len)] : NSPasteboard.generalPasteboard;
}

void outside_board_add(const uint8_t *path, uint64_t len) {
    NSString *text = text_of(path, len);
    if (!text.length) return;
    if (!noted) noted = [NSMutableArray array];
    [noted addObject:text];
}

void outside_board_put(const uint8_t *name, uint64_t len) {
    @autoreleasepool {
        NSMutableArray<NSPasteboardItem *> *items = [NSMutableArray array];
        for (NSString *path in noted) {
            NSPasteboardItem *item = [NSPasteboardItem new];
            // Not fileURLWithPath, which spells names with accents in another way than the disk.
            NSString *escaped = [path stringByAddingPercentEncodingWithAllowedCharacters:NSCharacterSet.URLPathAllowedCharacterSet];
            [item setString:[@"file://" stringByAppendingString:escaped] forType:NSPasteboardTypeFileURL];
            [item setString:path.lastPathComponent forType:NSPasteboardTypeString];
            [items addObject:item];
        }
        noted = nil;
        if (items.count == 0) return;
        NSPasteboard *board = board_called(name, len);
        [board clearContents];
        [board writeObjects:items];
    }
}

void outside_board_put_text(const uint8_t *name, uint64_t len, const uint8_t *words, uint64_t size) {
    @autoreleasepool {
        NSString *text = text_of(words, size);
        if (!text) return;
        NSPasteboard *board = board_called(name, len);
        [board clearContents];
        [board setString:text forType:NSPasteboardTypeString];
    }
}

uint64_t outside_board_has_files(const uint8_t *name, uint64_t len) {
    @autoreleasepool { return [board_called(name, len) availableTypeFromArray:@[ NSPasteboardTypeFileURL ]] != nil; }
}

uint64_t outside_board_files(const uint8_t *name, uint64_t len, uint8_t *out, uint64_t cap) {
    @autoreleasepool {
        NSArray<NSURL *> *files = [board_called(name, len) readObjectsForClasses:@[ NSURL.class ]
            options:@{ NSPasteboardURLReadingFileURLsOnlyKey: @YES }];
        NSMutableData *all = [NSMutableData data];
        for (NSURL *file in files) {
            // Some apps put a number on the board that stands for the file.
            NSString *path = (file.filePathURL ?: file).path;
            if (!path.length) continue;
            [all appendData:[path dataUsingEncoding:NSUTF8StringEncoding]];
            [all appendBytes:"\0" length:1];
        }
        if (out && cap >= all.length) memcpy(out, all.bytes, all.length);
        return all.length;
    }
}
