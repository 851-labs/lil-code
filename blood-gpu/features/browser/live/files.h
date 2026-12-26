// Shared by the parts of `files.blood`'s native side. Nothing here is global: everything belongs to a `MisoFiles`.
#pragma once
#include <Foundation/Foundation.h>
#include <stdint.h>
#include <sys/mount.h>
#include <sys/stat.h>

// What a piece of news is. The same numbers are in `news.blood`.
enum {
    NEWS_LISTED = 1,   // items; `extra` is 1 for the last piece, plus 2 when a whole folder is read once more
    NEWS_CHANGED = 2,  // items, and those that are gone, which have only a path
    NEWS_WENT = 3,     // the text is the new path
    NEWS_FAILED = 4,   // `extra` is the number of what went wrong
    NEWS_FOUND = 5,    // one item
    NEWS_DETAILS = 6,  // one item, other numbers and texts: `files_details`
    NEWS_MEASURED = 7, // size, size on the disk, items
    NEWS_VOLUMES = 8,  // an item for each volume, and as many numbers: what it is
    NEWS_ROOM = 9,     // free, total
    NEWS_COPIED = 10,  // bytes and items of a job so far
    NEWS_DONE = 11,    // opened or ejected
    NEWS_APPS = 12,    // path and title of each, with a 0 after both; `extra` is 1 if the first is the usual one
};
// How many numbers an item has: kind, flags, size, size on the disk, four dates, disk, file, stamp, and the lengths of
// path, title, type, words, tags and target.
enum { ITEM_NUMBERS = 17 };
enum { KIND_FOLDER, KIND_FILE, KIND_PACKAGE, KIND_VOLUME, KIND_LINK_FOLDER, KIND_LINK_FILE, KIND_LINK_NOTHING, KIND_ALIAS, KIND_GONE = 99 };
enum { FLAG_HIDDEN = 1, FLAG_LOCKED = 2, FLAG_READ_ONLY = 4, FLAG_SHORT = 8, FLAG_AWAY = 16 };
// Copies are made under such a name, and nobody is shown one.
#define PART_PREFIX ".miso-copy-"

@interface MisoNews : NSObject {
@public
    uint64_t kind, ticket, extra;
    NSMutableData *numbers, *text;
}
+ (MisoNews *)kind:(uint64_t)kind ticket:(uint64_t)ticket;
- (void)number:(uint64_t)n;
// Without a length: the texts of an item have theirs among its numbers.
- (void)chars:(const char *)text;
@end

@interface MisoFiles : NSObject {
@public
    NSCondition *rest;
    NSMutableArray<MisoNews *> *news;
    // By ticket: what is looked at, and what was told to stop.
    NSMutableDictionary<NSNumber *, id> *looks;
    NSMutableSet<NSNumber *> *stopped;
    // Of file types, by their ending.
    NSMutableDictionary<NSString *, NSArray *> *classes;
    dispatch_source_t volumes;
    // By ticket and then by path: what each original was when it was copied, for a move that deletes it afterwards.
    NSMutableDictionary<NSNumber *, NSMutableDictionary<NSString *, NSData *> *> *originals;
    // The folders to stay in, which `fence.m` knows how to read.
    NSMutableData *fence;
    bool over;
}
- (void)post:(MisoNews *)news;
// Ticket 0 is what has to be done in any case, like removing our own parts. It never stops.
- (bool)isStopped:(uint64_t)ticket;
@end
static inline MisoFiles *files_of(uint64_t handle) { return (__bridge MisoFiles *)(void *)(uintptr_t)handle; }
static inline NSString *text_of(const uint8_t *bytes, size_t length) {
    return [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding] ?: @"";
}

// Whether an open file or folder is inside.
bool fence_holds(MisoFiles *f, int file);
// The same for a path, where a link at the end is only that link: 0, EPERM for one outside, or ENOENT.
int fence_at(MisoFiles *f, const char *path);
// And for what a link at the end leads to.
int fence_through(MisoFiles *f, const char *path);
// Opens a folder inside to read it. 0, or why not.
int fence_open(MisoFiles *f, const char *path, int *folder);
NSArray<NSString *> *fence_folders(MisoFiles *f);
// From folders with a 0 after each. nil if one of them isn't there or can't be used.
NSMutableData *fence_make(NSString *folders);
void fence_free(NSMutableData *fence);

// Adds what is at `path` to the news. 0, or why not. `gone` puts one without anything but its path there instead.
int item_read(MisoFiles *f, MisoNews *into, const char *path, bool gone);
// Reads a folder and gives each piece to `piece`, which returns whether to go on. 0, or why not.
int items_read(MisoFiles *f, uint64_t ticket, const char *folder, bool (^piece)(MisoNews *));
// Free and all bytes of the volume around `path`.
void add_room(MisoNews *into, NSString *path);
// Whether what is there is one of ours, or nothing for a person.
bool item_is_ours(const char *name);

// From `pkg/disk`, which says what they do.
bool disk_makes_up(const struct statfs *volume);
uint64_t disk_number(uint64_t inode, bool is_empty, struct timespec born, bool made_up);
int disk_open(const char *path, const uint64_t *id, int *folder, struct stat *it);
static inline uint64_t number_of(const struct stat *it, bool made_up) {
    return disk_number(it->st_ino, S_ISREG(it->st_mode) && it->st_size == 0, it->st_birthtimespec, made_up);
}
